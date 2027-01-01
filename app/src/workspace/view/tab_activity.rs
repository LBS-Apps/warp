//! Keeps the vertical tab list in order of agent activity: the tabs whose agent waits for
//! the user come first, then those with a working agent, each with the latest on top. A tab
//! whose agent simply finished goes right below them. Only a tab opened before all others
//! stays above them, until it gets its first task. A waiting tab that the user drags down
//! stays down until they are back in it and its agent works. Work that it starts by itself,
//! with the question still open, does not bring it up. Tabs that are reopened after a restart
//! come back in the order they had, and keep it while their agents start.

use std::time::Duration;

use pathfinder_geometry::rect::RectF;
use warpui::r#async::Timer;
use warpui::{AppContext, EntityId, SingletonEntity, ViewContext, ViewHandle};

use super::vertical_tabs::{any_workspace_pane_being_dragged, leading_status_mark};
use super::{Workspace, group_member_index_range};
use crate::pane_group::PaneGroup;
use crate::tab::{TabData, uses_vertical_tabs};
use crate::terminal::TerminalView;
use crate::workspace::cross_window_tab_drag::CrossWindowTabDrag;
use crate::workspace::tab_group::TabGroupId;
use crate::workspace::tab_order_file::TabPlace;
use crate::workspace::tab_settings::TabSettings;

impl Workspace {
    /// The tabs from top to bottom, as another program needs them to reopen them in this order.
    pub(crate) fn tab_places(&self, ctx: &AppContext) -> Vec<TabPlace> {
        if self.is_tab_drag_preview {
            return Vec::new();
        }
        self.tabs
            .iter()
            .map(|tab| TabPlace {
                terminals: tab.pane_group.as_ref(ctx).terminal_session_ids().collect(),
                parked: tab.is_parked,
            })
            .collect()
    }
}

/// How long the pointer has to rest on one row before the list may reorder under it.
const POINTER_REST_DELAY: Duration = Duration::from_secs(1);

/// The mark that stands in for that of an agent whose own work goes on in the background.
const WORKING_MARK: char = '\u{25D0}';

/// What an agent that stops waits for, as it last signalled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AgentWait {
    #[default]
    Nothing,
    User,
    /// Work it left running, which wakes it when something happens.
    Background,
}

impl AgentWait {
    pub(crate) fn from_signal(body: &str) -> Self {
        match body.trim() {
            "1" => Self::User,
            "2" => Self::Background,
            _ => Self::Nothing,
        }
    }
}

/// The title as it reads while the agent works. One without a stopped agent's mark is left
/// alone.
pub(crate) fn with_working_mark(title: String) -> String {
    if AgentActivity::from_terminal_title(&title) != Some(AgentActivity::Stopped) {
        return title;
    }
    let mut rest = title.trim_start().chars();
    rest.next();
    let rest = rest.as_str().trim_start_matches(['\u{FE0E}', '\u{FE0F}']);
    format!("{WORKING_MARK}{rest}")
}

/// What an agent CLI last said about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentActivity {
    /// Also while only its background work goes on.
    Working,
    /// Stopped with something for the user to answer or to do.
    Waiting,
    /// Finished. Also an agent that waits but does not signal it: the title looks the same.
    Stopped,
}

impl AgentActivity {
    pub(super) fn of_terminal(terminal_view: &TerminalView) -> Option<Self> {
        let activity = Self::from_terminal_title(&terminal_view.terminal_title_from_shell())?;
        // The signal comes a moment before the title changes, and stays until the next one.
        if activity == Self::Stopped && terminal_view.agent_wait() == AgentWait::User {
            return Some(Self::Waiting);
        }
        Some(activity)
    }

    fn from_terminal_title(title: &str) -> Option<Self> {
        match leading_status_mark(title)? {
            '\u{25CB}'..='\u{25D7}' | '\u{2800}'..='\u{28FF}' => Some(Self::Working),
            _ => Some(Self::Stopped),
        }
    }
}

impl TabData {
    fn has_agent(&self, activity: AgentActivity) -> bool {
        self.agent_activity.values().any(|seen| *seen == activity)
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

    /// Stores the current activity of every agent in the tab. Returns whether one of them
    /// changed it, or ended the tab's stay where the user parked it; an idle agent that merely
    /// appears does not count.
    pub(super) fn record_agent_activity(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        ctx: &AppContext,
    ) -> bool {
        let is_active = self
            .tabs
            .get(self.active_tab_index)
            .is_some_and(|tab| tab.pane_group.id() == pane_group.id());
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.pane_group.id() == pane_group.id())
        else {
            return false;
        };
        let mut has_changed = false;
        for terminal_view in pane_group.as_ref(ctx).terminal_views(ctx) {
            let id = terminal_view.id();
            let Some(activity) = AgentActivity::of_terminal(terminal_view.as_ref(ctx)) else {
                tab.agent_activity.remove(&id);
                continue;
            };
            let previous = tab.agent_activity.insert(id, activity);
            has_changed |= previous.unwrap_or(AgentActivity::Stopped) != activity;
        }
        if is_active && tab.has_agent(AgentActivity::Working) {
            has_changed |= std::mem::take(&mut tab.is_parked);
        }
        if tab.has_agent(AgentActivity::Working) || tab.has_agent(AgentActivity::Waiting) {
            tab.awaits_first_task = false;
        }
        if tab.is_reopened {
            // Its agent says again what it said before the restart, and may go on by itself with
            // what it was doing. Only an answer from the user is news.
            let is_working = tab.has_agent(AgentActivity::Working);
            tab.is_reopened = !is_working;
            has_changed &= is_working && is_active;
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

    /// Moves the dragged tab along. Once the user has moved it, its place is their choice.
    pub(super) fn drag_tab(
        &mut self,
        tab_index: usize,
        position: RectF,
        ctx: &mut ViewContext<Self>,
    ) {
        let index_before = self.dragged_tab_index();
        self.on_tab_drag(tab_index, position, ctx);
        if let Some(index) = self.dragged_tab_index()
            && index_before != Some(index)
        {
            self.park_if_waiting_below_others(index);
        }
    }

    pub(super) fn dragged_tab_index(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.draggable_state.is_dragging())
    }

    /// Parks the tab if its agent waits and a tab above it is one that it would otherwise
    /// go above. Among the waiting tabs at the top it is in order, and not parked.
    pub(super) fn park_if_waiting_below_others(&mut self, index: usize) {
        let group_id = self.tabs[index].group_id;
        let (first, _) = self.ordered_range(group_id);
        let active_id = self
            .tabs
            .get(self.active_tab_index)
            .map(|tab| tab.pane_group.id());
        let belongs_above = |tab: &TabData| {
            tab.group_id == group_id
                && (tab.keeps_first_place(Some(tab.pane_group.id()) == active_id)
                    || tab.has_agent(AgentActivity::Waiting) && !tab.is_parked)
        };
        let is_parked = self.tabs[index].has_agent(AgentActivity::Waiting)
            && self
                .tabs
                .iter()
                .take(index)
                .skip(first)
                .any(|tab| !belongs_above(tab));
        self.tabs[index].is_parked = is_parked;
    }

    /// The first and the last slot among which a tab of the group, or an ungrouped one, is
    /// ordered.
    fn ordered_range(&self, group_id: Option<TabGroupId>) -> (usize, usize) {
        group_id
            .and_then(|group_id| group_member_index_range(&self.tabs, group_id))
            .unwrap_or_else(|| (self.pinned_boundary_index(&self.tabs), self.tabs.len() - 1))
    }

    /// Puts the tab first among those of its kind: waiting for the user, then working, then
    /// quiet, with tabs that await their first task above all. The other waiting and working
    /// tabs move above every quiet one too, so an agent that works for an hour does not sink
    /// below those that came and went meanwhile.
    ///
    /// A grouped tab is ordered inside its group. Pinned tabs stay where they are, and a
    /// parked one lets the others pass, so at the bottom of the list it stays there.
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
        let (first, last) = self.ordered_range(group_id);

        let active_id = self.tabs[self.active_tab_index].pane_group.id();
        let rank = |tab: &TabData| {
            let id = tab.pane_group.id();
            if tab.keeps_first_place(id == active_id) {
                return 0;
            }
            if tab.is_parked {
                return 6;
            }
            let is_other = u8::from(id != pane_group_id);
            if tab.has_agent(AgentActivity::Waiting) {
                1 + is_other
            } else if tab.has_agent(AgentActivity::Working) {
                3 + is_other
            } else {
                5 + is_other
            }
        };
        let mut slot = first;
        let mut has_moved = false;
        // The other quiet tabs and the parked ones, rank 6, are left where they end up.
        for wanted in 0..=5 {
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
pub(super) mod tests;
