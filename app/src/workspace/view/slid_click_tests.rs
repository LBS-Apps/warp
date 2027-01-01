use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use instant::Instant;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warp_core::features::FeatureFlag;
use warpui::r#async::Timer;
use warpui::presenter::Presenter;
use warpui::{App, Event, ViewHandle};

use super::PulledRow;
use crate::tab::tab_position_id;
use crate::workspace::Workspace;
use crate::workspace::view::tab_activity::tests::{draw, order, workspace_with_tabs};

/// Well inside the terminal, to the right of the list.
const TERMINAL_X: f32 = 900.;

/// Moves every `step` until `end`, and says whether the row may leave at the last one.
fn hold_outside(row: &mut PulledRow, start: Instant, step: u64, end: u64) -> bool {
    (0..=end / step)
        .map(|i| row.may_leave(true, start + Duration::from_millis(i * step)))
        .last()
        .unwrap()
}

#[test]
fn only_a_row_that_is_held_outside_leaves() {
    let start = Instant::now();
    assert!(!hold_outside(&mut PulledRow::default(), start, 10, 300));
    assert!(!hold_outside(&mut PulledRow::default(), start, 10, 990));
    assert!(hold_outside(&mut PulledRow::default(), start, 10, 1000));

    // Back in the list, it starts over.
    let mut row = PulledRow::default();
    assert!(!hold_outside(&mut row, start, 10, 900));
    let later = start + Duration::from_millis(1000);
    assert!(!row.may_leave(false, later));
    assert!(!hold_outside(&mut row, later, 10, 900));
}

#[test]
fn a_busy_app_does_not_take_late_moves_for_a_long_hold() {
    let start = Instant::now();
    assert!(!hold_outside(&mut PulledRow::default(), start, 3000, 3000));
}

struct Mouse {
    window_id: warpui::WindowId,
    presenter: Rc<RefCell<Presenter>>,
}

impl Mouse {
    fn new(workspace: &ViewHandle<Workspace>, app: &App) -> Self {
        let window_id = workspace.read(app, |workspace, _| workspace.window_id);
        Self {
            window_id,
            presenter: Rc::new(RefCell::new(Presenter::new(window_id))),
        }
    }

    fn row_center(&self, app: &mut App, index: usize) -> Vector2F {
        draw(app, self.window_id, &self.presenter);
        self.presenter
            .borrow()
            .position_cache()
            .get_position(tab_position_id(index))
            .expect("the row is drawn")
            .center()
    }

    fn send(&self, app: &mut App, event: Event) {
        let presenter = self.presenter.clone();
        app.update(|ctx| ctx.simulate_window_event(event, self.window_id, presenter));
        draw(app, self.window_id, &self.presenter);
    }

    fn press(&self, app: &mut App, position: Vector2F) {
        let event = Event::LeftMouseDown {
            position,
            modifiers: Default::default(),
            click_count: 1,
            is_first_mouse: false,
        };
        self.send(app, event);
    }

    fn slide(&self, app: &mut App, position: Vector2F) {
        let modifiers = Default::default();
        self.send(
            app,
            Event::LeftMouseDragged {
                position,
                modifiers,
            },
        );
    }

    fn release(&self, app: &mut App, position: Vector2F) {
        let modifiers = Default::default();
        self.send(
            app,
            Event::LeftMouseUp {
                position,
                modifiers,
            },
        );
    }
}

#[test]
fn a_click_that_slides_opens_the_tab_in_its_own_window() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);
    let _drag_guard = FeatureFlag::DragTabsToWindows.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 4);
        let mouse = Mouse::new(&workspace, &app);
        let active = |app: &App| workspace.read(app, |w, _| w.active_tab_pane_group().id());
        // A test window has no place on the screen, so the tab is only marked as leaving.
        let is_leaving =
            |app: &App| workspace.read(app, |w, _| w.tabs.iter().any(|tab| tab.detached));

        // Far to the right and a little down, or just a few points.
        for (index, slide) in [(1, TERMINAL_X), (2, 8.), (0, TERMINAL_X)] {
            let start = mouse.row_center(&mut app, index);
            assert_ne!(active(&app), ids[index]);
            mouse.press(&mut app, start);
            let mut end = start;
            for part in [0.02, 0.5, 0.8, 1.] {
                end = start + vec2f(slide * part, 6. * part);
                mouse.slide(&mut app, end);
            }
            assert!(!is_leaving(&app), "row {index}");
            mouse.release(&mut app, end);
            assert_eq!(order(&workspace, &app), ids);
            assert_eq!(active(&app), ids[index], "row {index} was clicked");
        }

        // Held outside the list, the tab still gets a window of its own.
        let start = mouse.row_center(&mut app, 2);
        mouse.press(&mut app, start);
        for i in 0..40 {
            if is_leaving(&app) {
                break;
            }
            mouse.slide(&mut app, vec2f(TERMINAL_X + (i % 3) as f32, start.y()));
            Timer::after(Duration::from_millis(50)).await;
        }
        assert!(is_leaving(&app));
    });
}
