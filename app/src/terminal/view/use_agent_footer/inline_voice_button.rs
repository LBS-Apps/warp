//! Places the microphone on the bottom line of a full-screen CLI agent.
//!
//! When voice input is the only item left in the CLI agent toolbar, a strip of its own costs more
//! than a row of the terminal for one button. The agent's bottom line (Claude Code's permission
//! mode) is mostly empty, so the button goes there instead, together with the button for the
//! accounts' usage when there is one.

use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_terminal::model::grid::Dimensions as _;
use warpui::elements::{
    ChildAnchor, ChildView, Container, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Stack,
};
use warpui::{AppContext, Element, SingletonEntity as _};

use super::super::TerminalView;
use crate::ai::blocklist::agent_view::agent_input_footer::account_usage::BUTTON_GAP;
use crate::terminal::TerminalModel;
use crate::terminal::cli_agent_sessions::CLIAgentSessionsModel;
use crate::view_components::action_button::ButtonSize;

/// Matches the two columns by which Claude Code indents the text on this line.
const COLUMNS_BESIDE_BUTTON: usize = 2;

/// The button is taller than a terminal row; this keeps it clear of the window's edge.
const PADDING_BELOW_AGENT: f32 = 4.;

impl TerminalView {
    pub(in crate::terminal::view) fn render_inline_voice_button(
        &self,
        alt_screen: Box<dyn Element>,
        model: &TerminalModel,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let grid = model.alt_screen().grid_handler();
        let cell_width = self.size_info.cell_width_px().as_f32();
        let cell_height = self.size_info.cell_height_px().as_f32();

        let bottom_row = grid.total_rows().saturating_sub(1);
        let occupied = grid.row(bottom_row).map_or_else(Vec::new, |row| {
            (0..grid.columns())
                .map(|col| row[col].is_visible())
                .collect()
        });
        let button_width = ButtonSize::AgentInputButton.button_height(appearance, app);
        let has_usage_button = CLIAgentSessionsModel::as_ref(app)
            .session_usage(self.view_id)
            .is_some();
        let width = if has_usage_button {
            2. * button_width + BUTTON_GAP
        } else {
            button_width
        };
        let button_columns = (width / cell_width).ceil() as usize;
        let right_column = button_right_column(&occupied, button_columns);

        Stack::new()
            .with_child(
                Container::new(alt_screen)
                    .with_padding_bottom(PADDING_BELOW_AGENT)
                    .finish(),
            )
            .with_positioned_child(
                ChildView::new(&self.use_agent_footer).finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(
                        self.size_info.padding_x_px().as_f32() + right_column as f32 * cell_width,
                        self.size_info.padding_y_px().as_f32()
                            + (grid.visible_rows() as f32 - 0.5) * cell_height,
                    ),
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::MiddleRight,
                ),
            )
            .finish()
    }
}

/// The column where the button ends: the rightmost place on the line where it covers no text, or
/// the end of the line when the text leaves no room for it.
fn button_right_column(occupied: &[bool], button_columns: usize) -> usize {
    let needed = button_columns.saturating_add(2 * COLUMNS_BESIDE_BUTTON);
    let end_of_free_run = occupied
        .windows(needed)
        .rposition(|columns| columns.iter().all(|is_occupied| !is_occupied))
        .map_or(occupied.len(), |start| start + needed);
    end_of_free_run.saturating_sub(COLUMNS_BESIDE_BUTTON)
}

#[cfg(test)]
#[path = "inline_voice_button_tests.rs"]
mod tests;
