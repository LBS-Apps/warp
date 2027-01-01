use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use pathfinder_geometry::vector::vec2f;
use settings::Setting;
use warp_core::features::FeatureFlag;
use warp_errors::report_if_error;
use warpui::r#async::Timer;
use warpui::presenter::Presenter;
use warpui::{App, EntityId, Event, SingletonEntity, ViewHandle, WindowId, WindowInvalidation};

use super::{AgentActivity, AgentWait, POINTER_REST_DELAY, with_working_mark};
use crate::launch_configs::launch_config::{
    ReopenedPlace, TabTemplate, make_mock_single_window_launch_config,
};
use crate::tab::tab_position_id;
use crate::terminal::TerminalView;
use crate::terminal::model::ansi::Handler;
use crate::workspace::Workspace;
use crate::workspace::tab_group::TabGroupId;
use crate::workspace::tab_settings::{NewTabPlacement, TabSettings};
use crate::workspace::view::OpenDialogSource;
use crate::workspace::view::tests::{initialize_app, mock_workspace};

const WORKING: &str = "\u{25D0} Fix the build";
const WORKING_NEXT_FRAME: &str = "\u{25D1} Fix the build";
const STOPPED: &str = "\u{2733} Fix the build";

/// A window with `count` tabs, and the tabs' ids from top to bottom.
pub(in crate::workspace::view) fn workspace_with_tabs(
    app: &mut App,
    count: usize,
) -> (ViewHandle<Workspace>, Vec<EntityId>) {
    initialize_app(app);
    app.update(|ctx| {
        TabSettings::handle(ctx).update(ctx, |settings, ctx| {
            report_if_error!(settings.use_vertical_tabs.set_value(true, ctx));
        });
    });
    let workspace = mock_workspace(app);
    workspace.update(app, |workspace, ctx| {
        while workspace.tab_count() < count {
            workspace.add_terminal_tab(false, ctx);
        }
    });
    let ids = order(&workspace, app);
    (workspace, ids)
}

pub(in crate::workspace::view) fn order(
    workspace: &ViewHandle<Workspace>,
    app: &App,
) -> Vec<EntityId> {
    workspace.read(app, |workspace, _| {
        workspace
            .tabs
            .iter()
            .map(|tab| tab.pane_group.id())
            .collect()
    })
}

fn terminal_view(
    workspace: &ViewHandle<Workspace>,
    app: &App,
    tab: EntityId,
) -> ViewHandle<TerminalView> {
    workspace.read(app, |workspace, ctx| {
        let tab = workspace
            .tabs
            .iter()
            .find(|candidate| candidate.pane_group.id() == tab)
            .expect("the tab exists");
        tab.pane_group.as_ref(ctx).terminal_views(ctx)[0].clone()
    })
}

/// Signals that the agent in the tab waits for the user, or no longer does.
fn set_waits(workspace: &ViewHandle<Workspace>, app: &mut App, tab: EntityId, waits: bool) {
    signal(workspace, app, tab, if waits { "1" } else { "0" });
}

fn signal(workspace: &ViewHandle<Workspace>, app: &mut App, tab: EntityId, body: &str) {
    terminal_view(workspace, app, tab).update(app, |view, ctx| {
        view.set_agent_wait(AgentWait::from_signal(body), ctx);
    });
}

/// Sets the title the way a program does, and reports it through the pane's own title.
fn set_title(workspace: &ViewHandle<Workspace>, app: &mut App, tab: EntityId, title: &str) {
    terminal_view(workspace, app, tab).update(app, |view, ctx| {
        view.model.lock().set_title(Some(title.to_owned()));
        let pane_configuration = view.pane_configuration().clone();
        pane_configuration.update(ctx, |config, ctx| config.set_title(title, ctx));
    });
}

pub(in crate::workspace::view) fn draw(
    app: &mut App,
    window_id: WindowId,
    presenter: &Rc<RefCell<Presenter>>,
) {
    app.update(|ctx| {
        let invalidation = WindowInvalidation {
            updated: ctx.view_ids_for_window(window_id).into_iter().collect(),
            ..Default::default()
        };
        let mut presenter = presenter.borrow_mut();
        presenter.invalidate(invalidation, ctx);
        presenter.build_scene(vec2f(1200., 800.), 1., None, ctx);
    });
}

/// Moves the pointer across the middle of the row at `index`. One move is not enough:
/// the row's content consumes the move that enters it, and the row sees the next one.
fn point_at_row(
    app: &mut App,
    window_id: WindowId,
    presenter: &Rc<RefCell<Presenter>>,
    index: usize,
) {
    draw(app, window_id, presenter);
    let center = presenter
        .borrow()
        .position_cache()
        .get_position(tab_position_id(index))
        .expect("the row is drawn")
        .center();
    for x_offset in [0., 1., 2.] {
        let presenter = presenter.clone();
        app.update(|ctx| {
            let event = Event::MouseMoved {
                position: center + vec2f(x_offset, 0.),
                cmd: false,
                shift: false,
                is_synthetic: false,
            };
            ctx.simulate_window_event(event, window_id, presenter);
        });
    }
}

/// Drags the row at `from` until it is at `to`, one row per move, and lets it go there.
/// Then the pointer leaves the list, which would otherwise hold still below it.
fn drag_row(
    workspace: &ViewHandle<Workspace>,
    app: &mut App,
    presenter: &Rc<RefCell<Presenter>>,
    from: usize,
    to: usize,
) {
    let window_id = workspace.read(app, |workspace, _| workspace.window_id);
    let tab = order(workspace, app)[from];
    let row_center = |app: &mut App, index: usize| {
        draw(app, window_id, presenter);
        presenter
            .borrow()
            .position_cache()
            .get_position(tab_position_id(index))
            .expect("the row is drawn")
            .center()
    };
    let send = |app: &mut App, event: Event| {
        let presenter = presenter.clone();
        app.update(|ctx| ctx.simulate_window_event(event, window_id, presenter));
    };
    let modifiers = Default::default();

    let start = row_center(app, from);
    let target = row_center(app, to);
    send(
        app,
        Event::LeftMouseDown {
            position: start,
            modifiers,
            click_count: 1,
            is_first_mouse: false,
        },
    );
    let past_target = target + (target - start).normalize() * 4.;
    for _ in 0..=from.abs_diff(to) + 1 {
        send(
            app,
            Event::LeftMouseDragged {
                position: past_target,
                modifiers,
            },
        );
        draw(app, window_id, presenter);
    }
    send(
        app,
        Event::LeftMouseUp {
            position: past_target,
            modifiers,
        },
    );
    draw(app, window_id, presenter);
    for x in [1000., 1001.] {
        send(
            app,
            Event::MouseMoved {
                position: vec2f(x, 400.),
                cmd: false,
                shift: false,
                is_synthetic: false,
            },
        );
    }
    assert_eq!(order(workspace, app)[to], tab, "the drag itself");
}

#[test]
fn activity_is_read_from_the_title_mark() {
    let activity = AgentActivity::from_terminal_title;
    assert_eq!(activity(WORKING), Some(AgentActivity::Working));
    assert_eq!(activity(WORKING_NEXT_FRAME), Some(AgentActivity::Working));
    assert_eq!(activity("\u{2810} Fix it"), Some(AgentActivity::Working));
    assert_eq!(activity(STOPPED), Some(AgentActivity::Stopped));
    assert_eq!(activity("~/warp"), None);
}

#[test]
fn a_tab_rises_when_its_agent_starts_and_when_it_stops() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let active = workspace.read(&app, |w, _| w.active_tab_pane_group().id());

        for id in [a, b, c] {
            set_title(&workspace, &mut app, id, STOPPED);
        }
        assert_eq!(
            order(&workspace, &app),
            [a, b, c],
            "an idle agent appearing"
        );

        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [c, a, b]);

        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [b, c, a]);

        set_title(&workspace, &mut app, c, WORKING_NEXT_FRAME);
        assert_eq!(
            order(&workspace, &app),
            [b, c, a],
            "only the animation moved"
        );

        set_title(&workspace, &mut app, b, STOPPED);
        assert_eq!(order(&workspace, &app), [c, b, a], "below the working one");

        set_title(&workspace, &mut app, c, STOPPED);
        assert_eq!(order(&workspace, &app), [c, b, a], "the latest to stop");

        set_title(&workspace, &mut app, b, WORKING);
        set_title(&workspace, &mut app, b, "~");
        assert_eq!(order(&workspace, &app), [b, c, a], "the agent exited");

        workspace.read(&app, |w, _| {
            assert_eq!(w.active_tab_pane_group().id(), active);
        });
    });
}

#[test]
fn a_working_tab_never_sinks_below_quiet_ones() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 4);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);

        // One agent works for an hour while the others come and go.
        set_title(&workspace, &mut app, d, WORKING);
        for id in [a, b, c] {
            set_title(&workspace, &mut app, id, WORKING);
            set_title(&workspace, &mut app, id, STOPPED);
        }
        assert_eq!(order(&workspace, &app), [d, c, b, a]);

        // A quiet tab put above it by hand goes back below at the next change.
        workspace.update(&mut app, |workspace, ctx| {
            workspace.hop_tab_to_index(3, 0, ctx);
        });
        assert_eq!(order(&workspace, &app), [a, d, c, b]);
        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [b, d, a, c]);
    });
}

#[test]
fn a_tab_that_waits_for_the_user_goes_above_the_working_ones() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 4);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        let activity = |app: &App, tab| {
            terminal_view(&workspace, app, tab)
                .read(app, |view, _| AgentActivity::of_terminal(view))
        };
        set_title(&workspace, &mut app, c, WORKING);
        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [b, c, a, d]);

        // The signal arrives while the title still says that the agent works.
        set_waits(&workspace, &mut app, c, true);
        assert_eq!(activity(&app, c), Some(AgentActivity::Working));
        assert_eq!(order(&workspace, &app), [b, c, a, d]);
        set_title(&workspace, &mut app, c, STOPPED);
        assert_eq!(activity(&app, c), Some(AgentActivity::Waiting));
        assert_eq!(order(&workspace, &app), [c, b, a, d]);

        // Or after it stopped, as for an idle agent of a reopened session.
        set_title(&workspace, &mut app, d, STOPPED);
        assert_eq!(order(&workspace, &app), [c, b, a, d]);
        set_waits(&workspace, &mut app, d, true);
        assert_eq!(order(&workspace, &app), [d, c, b, a], "the latest to wait");

        set_title(&workspace, &mut app, a, WORKING);
        assert_eq!(order(&workspace, &app), [d, c, a, b], "work starts below");

        // An answer puts the agent to work, whatever it signalled before.
        set_title(&workspace, &mut app, d, WORKING);
        assert_eq!(activity(&app, d), Some(AgentActivity::Working));
        assert_eq!(order(&workspace, &app), [c, d, a, b]);
        set_waits(&workspace, &mut app, d, false);
        set_title(&workspace, &mut app, d, STOPPED);
        assert_eq!(activity(&app, d), Some(AgentActivity::Stopped));
        assert_eq!(order(&workspace, &app), [c, a, b, d], "simply finished");

        // Dismissed without work, and an agent that exits.
        set_waits(&workspace, &mut app, c, false);
        assert_eq!(order(&workspace, &app), [a, b, c, d]);
        set_waits(&workspace, &mut app, c, true);
        set_title(&workspace, &mut app, c, "~");
        assert_eq!(activity(&app, c), None);
    });
}

#[test]
fn an_agent_that_waits_for_its_background_work_keeps_the_working_mark() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let title = |app: &App, tab| {
            terminal_view(&workspace, app, tab)
                .read(app, |view, _| view.terminal_title_from_shell())
        };
        set_title(&workspace, &mut app, b, WORKING);
        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [c, b, a]);

        signal(&workspace, &mut app, c, "2");
        set_title(&workspace, &mut app, c, STOPPED);
        assert_eq!(title(&app, c), WORKING);
        assert_eq!(
            order(&workspace, &app),
            [c, b, a],
            "still among the working"
        );

        // The work is done and wakes it, and then it has nothing left to wait for.
        set_title(&workspace, &mut app, c, WORKING_NEXT_FRAME);
        assert_eq!(title(&app, c), WORKING_NEXT_FRAME);
        signal(&workspace, &mut app, c, "0");
        set_title(&workspace, &mut app, c, STOPPED);
        assert_eq!(title(&app, c), STOPPED);
        assert_eq!(order(&workspace, &app), [b, c, a]);

        // The agent exits with the signal still on.
        signal(&workspace, &mut app, c, "2");
        set_title(&workspace, &mut app, c, "~");
        assert_eq!(title(&app, c), "~");
    });
}

#[test]
fn the_working_mark_replaces_only_a_stopped_agents_mark() {
    let marked = |title: &str| with_working_mark(title.to_owned());
    assert_eq!(marked(STOPPED), WORKING);
    assert_eq!(marked("\u{2733}\u{FE0E} Fix the build"), WORKING);
    assert_eq!(marked(WORKING_NEXT_FRAME), WORKING_NEXT_FRAME);
    assert_eq!(marked("~/warp"), "~/warp");
    assert_eq!(marked("\u{2733}no space"), "\u{2733}no space");
}

#[test]
fn a_waiting_tab_dragged_down_stays_there_until_the_user_is_back_in_it() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 4);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        workspace.update(&mut app, |workspace, _| {
            workspace.vertical_tabs_panel_open = true;
        });
        let window_id = workspace.read(&app, |workspace, _| workspace.window_id);
        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));
        for id in [b, a] {
            set_title(&workspace, &mut app, id, STOPPED);
            set_waits(&workspace, &mut app, id, true);
        }
        assert_eq!(order(&workspace, &app), [a, b, c, d]);

        drag_row(&workspace, &mut app, &presenter, 0, 3);
        assert_eq!(order(&workspace, &app), [b, c, d, a]);

        // Whatever happens in the other tabs.
        set_title(&workspace, &mut app, d, WORKING);
        assert_eq!(order(&workspace, &app), [b, d, c, a]);
        set_title(&workspace, &mut app, d, STOPPED);
        set_waits(&workspace, &mut app, d, true);
        assert_eq!(order(&workspace, &app), [d, b, c, a]);

        // Or when it says once more that it waits.
        set_waits(&workspace, &mut app, a, false);
        set_waits(&workspace, &mut app, a, true);
        assert_eq!(order(&workspace, &app), [d, b, c, a]);

        // Or when it works for a while on its own.
        set_title(&workspace, &mut app, a, WORKING);
        assert_eq!(order(&workspace, &app), [d, b, c, a]);
        set_title(&workspace, &mut app, a, STOPPED);
        assert_eq!(order(&workspace, &app), [d, b, c, a]);

        // An answer puts it back in order, and its next question goes to the top.
        workspace.update(&mut app, |workspace, ctx| {
            workspace.activate_tab_internal(3, ctx);
        });
        assert_eq!(order(&workspace, &app), [d, b, c, a], "only looked at");
        set_title(&workspace, &mut app, a, WORKING);
        assert_eq!(order(&workspace, &app), [d, b, a, c]);
        set_title(&workspace, &mut app, a, STOPPED);
        assert_eq!(order(&workspace, &app), [a, d, b, c]);
    });
}

#[test]
fn a_waiting_tab_dragged_back_up_is_in_order_again() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 4);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        workspace.update(&mut app, |workspace, _| {
            workspace.vertical_tabs_panel_open = true;
        });
        let window_id = workspace.read(&app, |workspace, _| workspace.window_id);
        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));
        for id in [b, a] {
            set_title(&workspace, &mut app, id, STOPPED);
            set_waits(&workspace, &mut app, id, true);
        }

        // Among the waiting tabs the order is his, and both stay above the rest.
        drag_row(&workspace, &mut app, &presenter, 0, 1);
        set_title(&workspace, &mut app, d, WORKING);
        assert_eq!(order(&workspace, &app), [b, a, d, c]);

        drag_row(&workspace, &mut app, &presenter, 0, 3);
        drag_row(&workspace, &mut app, &presenter, 3, 0);
        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [b, a, c, d]);
    });
}

/// Opens a launch config with one tab per place, as after a restart. Returns the tabs' ids.
fn reopen(
    workspace: &ViewHandle<Workspace>,
    app: &mut App,
    places: &[Option<ReopenedPlace>],
) -> Vec<EntityId> {
    let mut window = make_mock_single_window_launch_config().windows.remove(0);
    let tab = window.tabs.remove(0);
    window.tabs = places
        .iter()
        .map(|place| TabTemplate {
            place: *place,
            ..tab.clone()
        })
        .collect();
    workspace.update(app, |workspace, ctx| {
        workspace.replace_unused_tab_with_launch_config_window(window, ctx);
    });
    order(workspace, app)
}

#[test]
fn reopened_tabs_keep_their_order_while_their_agents_start() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, _) = workspace_with_tabs(&mut app, 1);
        let kept = Some(ReopenedPlace::Kept);
        let parked = Some(ReopenedPlace::Parked);
        let ids = reopen(&workspace, &mut app, &[kept, kept, kept, kept, parked]);
        let (a, b, c, d, e) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
        workspace.read(&app, |workspace, _| {
            assert_eq!(workspace.active_tab_index(), 0);
        });

        // They come up in any order: a and b wait, c goes on working, d is quiet, and e waits
        // where the user had dragged it.
        for id in [e, b, d, a, c] {
            set_title(&workspace, &mut app, id, STOPPED);
        }
        for id in [e, b, a] {
            set_waits(&workspace, &mut app, id, true);
            assert_eq!(order(&workspace, &app), [a, b, c, d, e]);
        }
        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [a, b, c, d, e]);

        // From here on c is like any other tab, and the rest stay in order around it.
        set_title(&workspace, &mut app, c, STOPPED);
        set_waits(&workspace, &mut app, c, true);
        assert_eq!(order(&workspace, &app), [c, a, b, d, e]);

        // A first task from the user raises a reopened tab as well.
        workspace.update(&mut app, |workspace, ctx| {
            workspace.activate_tab_internal(3, ctx);
        });
        set_title(&workspace, &mut app, d, WORKING);
        set_title(&workspace, &mut app, d, STOPPED);
        set_waits(&workspace, &mut app, d, true);
        assert_eq!(order(&workspace, &app), [d, c, a, b, e]);
    });
}

#[test]
fn the_recorded_places_follow_the_list() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        workspace.update(&mut app, |workspace, _| {
            workspace.vertical_tabs_panel_open = true;
        });
        let window_id = workspace.read(&app, |workspace, _| workspace.window_id);
        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));
        let places = |app: &App| workspace.read(app, |workspace, ctx| workspace.tab_places(ctx));
        let terminals = |app: &App| {
            places(app)
                .into_iter()
                .map(|place| place.terminals)
                .collect::<Vec<_>>()
        };
        let before = terminals(&app);
        assert!(
            before
                .iter()
                .all(|ids| ids.len() == 1 && ids[0].len() == 32)
        );

        set_title(&workspace, &mut app, ids[0], STOPPED);
        set_waits(&workspace, &mut app, ids[0], true);
        drag_row(&workspace, &mut app, &presenter, 0, 2);

        assert_eq!(
            terminals(&app),
            [before[1].clone(), before[2].clone(), before[0].clone()]
        );
        let parked = places(&app)
            .iter()
            .map(|place| place.parked)
            .collect::<Vec<_>>();
        assert_eq!(parked, [false, false, true]);
    });
}

#[test]
fn a_new_first_tab_that_waits_is_one_like_any_other() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        let new = open_first(&workspace, &mut app);
        set_title(&workspace, &mut app, new, STOPPED);
        set_waits(&workspace, &mut app, new, true);
        set_title(&workspace, &mut app, ids[1], STOPPED);
        set_waits(&workspace, &mut app, ids[1], true);
        assert_eq!(order(&workspace, &app), [ids[1], new, ids[0]]);
    });
}

/// Opens a tab above all others, and returns its id.
fn open_first(workspace: &ViewHandle<Workspace>, app: &mut App) -> EntityId {
    app.update(|ctx| {
        TabSettings::handle(ctx).update(ctx, |settings, ctx| {
            report_if_error!(
                settings
                    .new_tab_placement
                    .set_value(NewTabPlacement::BeforeAllTabs, ctx)
            );
        });
    });
    workspace.update(app, |workspace, ctx| workspace.add_terminal_tab(false, ctx));
    order(workspace, app)[0]
}

#[test]
fn a_new_first_tab_stays_first_until_its_first_task() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        let (a, b) = (ids[0], ids[1]);
        set_title(&workspace, &mut app, a, WORKING);
        let new = open_first(&workspace, &mut app);
        assert_eq!(order(&workspace, &app), [new, a, b]);

        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(
            order(&workspace, &app),
            [new, b, a],
            "its shell is starting"
        );
        set_title(&workspace, &mut app, new, STOPPED);
        set_title(&workspace, &mut app, a, STOPPED);
        assert_eq!(order(&workspace, &app), [new, b, a], "its agent is idle");

        workspace.update(&mut app, |workspace, ctx| workspace.activate_tab(2, ctx));
        set_title(&workspace, &mut app, a, WORKING);
        assert_eq!(
            order(&workspace, &app),
            [new, a, b],
            "looking at another tab"
        );

        set_title(&workspace, &mut app, new, WORKING);
        set_title(&workspace, &mut app, new, STOPPED);
        assert_eq!(
            order(&workspace, &app),
            [a, b, new],
            "one tab like any other"
        );
    });
}

#[test]
fn a_plain_terminal_opened_first_gives_way_once_left() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        let (a, b) = (ids[0], ids[1]);
        let new = open_first(&workspace, &mut app);

        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [new, b, a]);
        workspace.update(&mut app, |workspace, ctx| workspace.activate_tab(1, ctx));
        set_title(&workspace, &mut app, b, STOPPED);
        assert_eq!(order(&workspace, &app), [b, new, a]);
    });
}

#[test]
fn a_grouped_tab_is_ordered_inside_its_group() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);
    let _grouped_tabs_guard = FeatureFlag::GroupedTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 5);
        let (a, b, c, d, e) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
        workspace.update(&mut app, |workspace, _| {
            let group_id = TabGroupId::new();
            for tab in &mut workspace.tabs[1..4] {
                tab.group_id = Some(group_id);
            }
        });

        set_title(&workspace, &mut app, c, WORKING);
        set_title(&workspace, &mut app, d, WORKING);
        assert_eq!(order(&workspace, &app), [a, d, c, b, e]);
        set_title(&workspace, &mut app, d, STOPPED);
        assert_eq!(order(&workspace, &app), [a, c, d, b, e]);

        set_title(&workspace, &mut app, e, WORKING);
        assert_eq!(order(&workspace, &app), [e, a, c, d, b]);
        set_title(&workspace, &mut app, e, STOPPED);
        assert_eq!(
            order(&workspace, &app),
            [e, a, c, d, b],
            "the group's working tab does not count outside it"
        );
    });
}

#[test]
fn a_raised_tab_stays_below_pinned_tabs() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);
    let _pinned_tabs_guard = FeatureFlag::PinnedTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        workspace.update(&mut app, |workspace, ctx| {
            workspace.pin_tab(0, ctx);
            workspace.pin_tab(1, ctx);
        });

        set_title(&workspace, &mut app, c, WORKING);
        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [a, b, c]);

        workspace.update(&mut app, |workspace, ctx| workspace.unpin_tab(1, ctx));
        set_title(&workspace, &mut app, b, STOPPED);
        assert_eq!(order(&workspace, &app), [a, c, b]);
    });
}

#[test]
fn a_tab_being_renamed_keeps_the_list_still() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        let (a, b) = (ids[0], ids[1]);
        workspace.update(&mut app, |workspace, _| {
            workspace.current_workspace_state.set_tab_being_renamed(0);
        });

        set_title(&workspace, &mut app, b, WORKING);
        assert_eq!(order(&workspace, &app), [a, b]);

        workspace.update(&mut app, |workspace, ctx| {
            workspace.current_workspace_state.clear_tab_being_renamed();
            workspace.apply_pending_tab_raises(None, ctx);
        });
        assert_eq!(order(&workspace, &app), [b, a]);
    });
}

#[test]
fn confirming_a_close_after_a_reorder_finds_the_same_tab() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);

        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [c, a, b]);
        workspace.read(&app, |workspace, _| {
            assert_eq!(workspace.tab_indices_of(&[a]), [1]);
            assert_eq!(workspace.tab_indices_of(&[a, c]), [0, 1]);
        });

        workspace.update(&mut app, |workspace, ctx| {
            workspace.remove_tab(1, false, true, ctx);
        });
        workspace.read(&app, |workspace, _| {
            assert!(workspace.tab_indices_of(&[a]).is_empty());
        });
        assert_eq!(order(&workspace, &app), [c, b]);
    });
}

#[test]
fn an_open_close_confirmation_keeps_the_list_still() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        workspace.update(&mut app, |workspace, ctx| {
            workspace.show_close_session_confirmation_dialog(
                OpenDialogSource::CloseTab { tab_index: 0 },
                ctx,
            );
        });

        set_title(&workspace, &mut app, ids[1], WORKING);
        assert_eq!(order(&workspace, &app), ids);

        workspace.update(&mut app, |workspace, ctx| {
            workspace
                .current_workspace_state
                .is_close_session_confirmation_dialog_open = false;
            workspace.apply_pending_tab_raises(None, ctx);
        });
        assert_eq!(order(&workspace, &app), [ids[1], ids[0]]);
    });
}

#[test]
fn a_row_does_not_move_while_the_pointer_is_choosing() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let window_id = workspace.read(&app, |workspace, _| workspace.window_id);
        workspace.update(&mut app, |workspace, _| {
            workspace.vertical_tabs_panel_open = true;
        });
        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));

        let hovered = |app: &App| {
            workspace.read(app, |workspace, _| {
                workspace
                    .vertical_tabs_panel
                    .hovered_pane_group(&workspace.tabs)
            })
        };

        point_at_row(&mut app, window_id, &presenter, 0);
        assert_eq!(hovered(&app), Some(a));
        set_title(&workspace, &mut app, c, WORKING);
        assert_eq!(order(&workspace, &app), [a, b, c]);

        point_at_row(&mut app, window_id, &presenter, 1);
        assert_eq!(hovered(&app), Some(b));
        Timer::after(POINTER_REST_DELAY + Duration::from_millis(300)).await;
        assert_eq!(order(&workspace, &app), [a, b, c], "went on to another row");

        Timer::after(POINTER_REST_DELAY).await;
        assert_eq!(order(&workspace, &app), [c, a, b], "rested on one row");
    });
}

#[test]
fn the_setting_turns_it_off() {
    let _vertical_tabs_guard = FeatureFlag::VerticalTabs.override_enabled(true);

    App::test((), |mut app| async move {
        let (workspace, ids) = workspace_with_tabs(&mut app, 2);
        let set_enabled = |app: &mut App, enabled| {
            app.update(|ctx| {
                TabSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(
                        settings
                            .vertical_tabs_raise_active_agents
                            .set_value(enabled, ctx)
                    );
                });
            });
        };

        set_enabled(&mut app, false);
        set_title(&workspace, &mut app, ids[1], WORKING);
        assert_eq!(order(&workspace, &app), ids);

        set_enabled(&mut app, true);
        set_title(&workspace, &mut app, ids[1], STOPPED);
        assert_eq!(order(&workspace, &app), [ids[1], ids[0]]);
    });
}
