//! Lets a launch config take over a window nobody has used yet, such as the empty one the app starts
//! with, so that its tabs do not open in a second window beside it.

use warpui::{AppContext, ViewContext};

use super::Workspace;
use crate::launch_configs::launch_config::WindowTemplate;
use crate::terminal::TerminalView;
use crate::terminal::model::block::TranscriptScope;

impl Workspace {
    /// Whether this window is as it was opened: one tab with a single terminal in which nothing ran
    /// and nothing is typed.
    pub(crate) fn is_unused(&self, ctx: &AppContext) -> bool {
        let [tab] = self.tabs.as_slice() else {
            return false;
        };
        let pane_group = tab.pane_group.as_ref(ctx);
        let terminal_views = pane_group.terminal_views(ctx);
        let [terminal_view] = terminal_views.as_slice() else {
            return false;
        };
        let terminal_view = terminal_view.as_ref(ctx);
        pane_group.pane_count() == 1
            && !ran_a_command(terminal_view)
            && terminal_view
                .input()
                .as_ref(ctx)
                .buffer_text(ctx)
                .is_empty()
    }

    /// Opens a launch config window in place of the only tab of an unused window.
    pub(crate) fn replace_unused_tab_with_launch_config_window(
        &mut self,
        window: WindowTemplate,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(unused) = self.tabs.first().map(|tab| tab.pane_group.clone()) else {
            return;
        };
        self.open_launch_config_window(window, ctx);
        // Removing the only tab would close the window.
        if self.tabs.len() == 1 {
            return;
        }
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.pane_group.id() == unused.id());
        if let Some(index) = index {
            self.remove_tab(index, false, true, ctx);
            unused.update(ctx, |pane_group, ctx| pane_group.clean_up_panes(ctx));
        }
    }
}

/// Leaves out what the app runs by itself: the shell's startup and the hidden helper commands.
fn ran_a_command(terminal_view: &TerminalView) -> bool {
    let model = terminal_view.model.lock();
    model.block_list().blocks().iter().any(|block| {
        block.bootstrap_stage().is_done()
            && block.started()
            && !block.is_background()
            && !block.should_hide_block(&TranscriptScope::Unfiltered)
    })
}

#[cfg(test)]
#[path = "unused_window_tests.rs"]
mod tests;
