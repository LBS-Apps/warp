//! Keeps the vertical tab list in order of agent activity: the tabs with a working
//! agent come first, the latest to start on top. A tab whose agent stops, to report
//! back or to ask something, goes right below them. Only a tab opened before all others
//! stays above them, until it gets its first task.

use std::time::Duration;

use warpui::r#async::Timer;
use warpui::{AppContext, EntityId, SingletonEntity, ViewContext, ViewHandle};

use super::vertical_tabs::{any_workspace_pane_being_dragged, leading_status_mark};
use super::{Workspace, group_member_index_range};
use crate::pane_group::PaneGroup;
use crate::tab::{TabData, uses_vertical_tabs};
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

impl TabData {
    fn has_working_agent(&self) -> bool {
        self.agent_activity
            .values()
            .any(|activity| *activity == AgentActivity::Working)
    }

    /// A plain terminal gives the place up once the user moves on to another tab.
    fn keeps_first_place(&self, is_active: bool) -> bool {
        self.awaits_first_task && (is_active || !self.agent_activity.is_empty())
    }
}

/// Tabs waiting for their new place in the list, oldest activity first.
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
        if tab.has_working_agent() {
            tab.awaits_first_task = false;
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

    /// Puts the tab in its place: first if its agent works, else right below the tabs
    /// that do, with tabs that await their first task above both. The other working tabs move above every quiet one too, so an agent that
    /// works for an hour does not sink below those that came and went meanwhile.
    ///
    /// A grouped tab is ordered inside its group. Pinned tabs stay where they are.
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
        let group_id = tab.group_id;
        let (first, last) = group_id
            .and_then(|group_id| group_member_index_range(&self.tabs, group_id))
            .unwrap_or_else(|| (self.pinned_boundary_index(&self.tabs), self.tabs.len() - 1));

        let active_id = self.tabs[self.active_tab_index].pane_group.id();
        let rank = |tab: &TabData| match (tab.has_working_agent(), tab.pane_group.id()) {
            (_, id) if tab.keeps_first_place(id == active_id) => 0,
            (true, id) if id == pane_group_id => 1,
            (true, _) => 2,
            (false, id) if id == pane_group_id => 3,
            (false, _) => 4,
        };
        let mut slot = first;
        let mut has_moved = false;
        for wanted in 0..=3 {
            for index in slot..=last {
                let tab = &self.tabs[index];
                if tab.group_id != group_id || rank(tab) != wanted {
                    continue;
                }
                if index != slot {
                    self.hop_tab_to_index(index, slot, ctx);
                    has_moved = true;
                }
                slot += 1;
            }
        }
        if has_moved && active_id == pane_group_id {
            self.vertical_tabs_panel
                .scroll_to_tab(self.active_tab_index);
        }
        has_moved
    }
}

#[cfg(test)]
#[path = "tab_activity_tests.rs"]
mod tests;
