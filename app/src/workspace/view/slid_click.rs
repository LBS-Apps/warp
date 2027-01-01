//! Tells a click on a row of the vertical tabs that slides from a drag of that row.
//!
//! The pointer is often on its way to the terminal before the button is up. That used to count as
//! pulling the tab out of the list, which put it into a window of its own.

use std::time::Duration;

use instant::Instant;
use warpui::{EntityId, ViewContext};

use super::Workspace;

/// How long a row has to be held outside the list before it leaves the window.
const HOLD_TO_LEAVE: Duration = Duration::from_secs(1);
/// The most that one move counts for. When the app is busy, moves reach it late, and the button may
/// have been released long ago.
const LONGEST_STEP: Duration = Duration::from_millis(100);

/// The row that is pressed and moved.
#[derive(Default)]
pub(super) struct PulledRow {
    tab: Option<EntityId>,
    /// The tab's place in the list when the pull began.
    started_at: usize,
    held_outside: Duration,
    last_outside: Option<Instant>,
}

impl PulledRow {
    /// Whether the row has been outside the list for long enough to mean it. Called on every move.
    pub(super) fn may_leave(&mut self, is_outside: bool, now: Instant) -> bool {
        if !is_outside {
            self.held_outside = Duration::ZERO;
            self.last_outside = None;
            return false;
        }
        if let Some(last) = self.last_outside.replace(now) {
            self.held_outside += now.saturating_duration_since(last).min(LONGEST_STEP);
        }
        self.held_outside >= HOLD_TO_LEAVE
    }
}

impl Workspace {
    pub(super) fn start_row_pull(&mut self) {
        let dragged = self.dragged_tab_index();
        self.pulled_row = PulledRow {
            tab: dragged.map(|index| self.tabs[index].pane_group.id()),
            started_at: dragged.unwrap_or_default(),
            ..Default::default()
        };
    }

    /// Opens the tab of a row that is still where it was pressed: that was a click. The row itself
    /// does not see it as one, since the pointer moved.
    pub(super) fn finish_row_pull(&mut self, ctx: &mut ViewContext<Self>) {
        let pulled = std::mem::take(&mut self.pulled_row);
        let is_in_place = self
            .tabs
            .get(pulled.started_at)
            .is_some_and(|tab| Some(tab.pane_group.id()) == pulled.tab);
        if is_in_place && super::uses_vertical_tabs(ctx) {
            self.activate_tab(pulled.started_at, ctx);
        }
    }
}

#[cfg(test)]
#[path = "slid_click_tests.rs"]
mod tests;
