//! Keeps the vertical tab list in order of latest agent activity: a tab moves to
//! the top when an agent in it starts working, and again when it stops to report
//! back or to ask something.

use std::time::Duration;

use warpui::r#async::Timer;
use warpui::{AppContext, EntityId, SingletonEntity, ViewContext, ViewHandle};

use super::vertical_tabs::{any_workspace_pane_being_dragged, leading_status_mark};
use super::{Workspace, group_member_index_range};
use crate::pane_group::PaneGroup;
use crate::tab::uses_vertical_tabs;
use crate::workspace::cross_window_tab_drag::CrossWindowTabDrag;
use crate::workspace::tab_settings::TabSettings;

/// How long the pointer has to rest on one row before the list may reorder under it.
const POINTER_REST_DELAY: Duration = Duration::from_secs(1);

/// What an agent CLI last said about itself in its terminal title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentActivity {
    Working,
    /// Finished, or waiting for an answer: the title does not tell them apart.
    Stopped,
}

impl AgentActivity {
    pub(super) fn from_terminal_title(title: &str) -> Option<Self> {
        match leading_status_mark(title)? {
            '\u{25CB}'..='\u{25D7}' | '\u{2800}'..='\u{28FF}' => Some(Self::Working),
            _ => Some(Self::Stopped),
        }
    }
}

/// Tabs waiting to move to the top of the list, oldest activity first.
#[derive(Default)]
pub(super) struct PendingTabRaises {
    pane_group_ids: Vec<EntityId>,
    is_retry_scheduled: bool,
}

impl Workspace {
    pub(super) fn raise_tab_on_agent_activity(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.record_agent_activity(pane_group, ctx)
            || !uses_vertical_tabs(ctx)
            || !*TabSettings::as_ref(ctx).vertical_tabs_raise_active_agents
        {
            return;
        }
        let pending = &mut self.pending_tab_raises.pane_group_ids;
        pending.retain(|id| *id != pane_group.id());
        pending.push(pane_group.id());
        if !self.pending_tab_raises.is_retry_scheduled {
            self.apply_pending_tab_raises(None, ctx);
        }
    }

    /// Stores the current activity of every agent in the tab. Returns whether one of
    /// them started or stopped working; an idle agent that merely appears does not count.
    pub(super) fn record_agent_activity(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        ctx: &AppContext,
    ) -> bool {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.pane_group.id() == pane_group.id())
        else {
            return false;
        };
        let mut has_changed = false;
        for terminal_view in pane_group.as_ref(ctx).terminal_views(ctx) {
            let title = terminal_view.as_ref(ctx).terminal_title_from_shell();
            let id = terminal_view.id();
            let Some(activity) = AgentActivity::from_terminal_title(&title) else {
                tab.agent_activity.remove(&id);
                continue;
            };
            has_changed |= match tab.agent_activity.insert(id, activity) {
                Some(previous) => previous != activity,
                None => activity == AgentActivity::Working,
            };
        }
        has_changed
    }

    /// `rested_on` is the row the pointer was on one delay ago.
    fn apply_pending_tab_raises(
        &mut self,
        rested_on: Option<EntityId>,
        ctx: &mut ViewContext<Self>,
    ) {
        let hovered = self.vertical_tabs_panel.hovered_pane_group(&self.tabs);
        let is_aiming = hovered.is_some() && hovered != rested_on;
        if is_aiming || self.is_tab_order_in_use(ctx) {
            self.pending_tab_raises.is_retry_scheduled = true;
            ctx.spawn(Timer::after(POINTER_REST_DELAY), move |me, _, ctx| {
                me.pending_tab_raises.is_retry_scheduled = false;
                me.apply_pending_tab_raises(hovered, ctx);
            });
            return;
        }

        let mut has_moved = false;
        for pane_group_id in std::mem::take(&mut self.pending_tab_raises.pane_group_ids) {
            has_moved |= self.raise_tab(pane_group_id, ctx);
        }
        if has_moved {
            ctx.dispatch_global_action("workspace:save_app", ());
        }
    }

    /// A drag, a rename, an open tab menu and the dialog that confirms closing a shared
    /// session all remember the tab by its position.
    fn is_tab_order_in_use(&self, ctx: &AppContext) -> bool {
        self.current_workspace_state.is_tab_being_renamed()
            || self
                .current_workspace_state
                .is_close_session_confirmation_dialog_open
            || self.show_tab_right_click_menu.is_some()
            || self.show_tab_selection_right_click_menu.is_some()
            || self
                .tabs
                .iter()
                .any(|tab| tab.draggable_state.is_dragging())
            || CrossWindowTabDrag::as_ref(ctx).is_active()
            || any_workspace_pane_being_dragged(self, ctx)
    }

    /// Moves the tab to the first slot it may take: below the pinned tabs, or first in
    /// its own group. Pinned tabs stay where they are.
    fn raise_tab(&mut self, pane_group_id: EntityId, ctx: &mut ViewContext<Self>) -> bool {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.pane_group.id() == pane_group_id)
        else {
            return false;
        };
        let tab = &self.tabs[index];
        if self.is_tab_effectively_pinned(tab) {
            return false;
        }
        let target = tab
            .group_id
            .and_then(|group_id| group_member_index_range(&self.tabs, group_id))
            .map_or_else(
                || self.pinned_boundary_index(&self.tabs),
                |(first, _)| first,
            );
        if index == target {
            return false;
        }
        self.hop_tab_to_index(index, target, ctx);
        if self.active_tab_index == target {
            self.vertical_tabs_panel.scroll_to_tab(target);
        }
        true
    }
}

#[cfg(test)]
#[path = "tab_activity_tests.rs"]
mod tests;
