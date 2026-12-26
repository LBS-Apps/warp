use settings::Setting;
use warp_errors::report_if_error;
use warpui::{App, SingletonEntity, ViewHandle};

use crate::launch_configs::launch_config::{LaunchConfig, make_mock_single_window_launch_config};
use crate::root_view::open_launch_config_in_unused_window;
use crate::settings::{AISettings, DefaultSessionMode};
use crate::terminal::TerminalView;
use crate::terminal::model::ansi::{BootstrappedValue, Handler, InitShellValue};
use crate::workspace::Workspace;
use crate::workspace::tab_settings::{NewTabPlacement, TabSettings};
use crate::workspace::view::tests::{initialize_app, mock_workspace};

fn terminal(workspace: &ViewHandle<Workspace>, app: &App) -> ViewHandle<TerminalView> {
    workspace.read(app, |workspace, ctx| {
        workspace.tabs[0].pane_group.as_ref(ctx).terminal_views(ctx)[0].clone()
    })
}

/// A new window whose shell has finished starting, as it has by the time a link arrives.
fn started_window(app: &mut App) -> ViewHandle<Workspace> {
    let workspace = mock_workspace(app);
    terminal(&workspace, app).update(app, |view, _| {
        let mut model = view.model.lock();
        model.init_shell(InitShellValue {
            session_id: 0.into(),
            shell: "zsh".to_owned(),
            ..Default::default()
        });
        model.process_bytes("a line printed by .zshrc\r\n");
        model.bootstrapped(BootstrappedValue {
            shell: "zsh".to_owned(),
            ..Default::default()
        });
        model.finish_block();
        let stage = model.block_list().active_block().bootstrap_stage();
        assert!(stage.is_done(), "still starting: {stage:?}");
    });
    workspace
}

fn titles(workspace: &ViewHandle<Workspace>, app: &App) -> Vec<String> {
    workspace.read(app, |workspace, ctx| {
        workspace
            .tabs
            .iter()
            .map(|tab| tab.pane_group.as_ref(ctx).display_title(ctx))
            .collect()
    })
}

fn open(app: &mut App, config: &LaunchConfig) -> bool {
    app.update(|ctx| open_launch_config_in_unused_window(config, ctx))
}

#[test]
fn a_launch_config_takes_over_the_empty_window() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let workspace = started_window(&mut app);
        let windows = app.window_ids().len();

        assert!(open(&mut app, &make_mock_single_window_launch_config()));

        assert_eq!(app.window_ids().len(), windows);
        assert_eq!(titles(&workspace, &app), ["First Tab", "Second Tab"]);
        workspace.read(&app, |workspace, _| {
            assert_eq!(workspace.active_tab_index(), 0);
        });
    });
}

/// New tabs that start a program and open on top must not change the window the app starts with.
#[test]
fn a_default_tab_config_leaves_the_first_window_unused() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        app.update(|ctx| {
            AISettings::handle(ctx).update(ctx, |settings, ctx| {
                report_if_error!(
                    settings
                        .default_session_mode_internal
                        .set_value(DefaultSessionMode::TabConfig, ctx)
                );
            });
            TabSettings::handle(ctx).update(ctx, |settings, ctx| {
                report_if_error!(
                    settings
                        .new_tab_placement
                        .set_value(NewTabPlacement::BeforeAllTabs, ctx)
                );
            });
        });
        let workspace = started_window(&mut app);

        assert!(open(&mut app, &make_mock_single_window_launch_config()));
        assert_eq!(titles(&workspace, &app), ["First Tab", "Second Tab"]);
    });
}

#[test]
fn a_window_in_use_is_left_alone() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let config = make_mock_single_window_launch_config();

        // A command ran.
        let ran = started_window(&mut app);
        terminal(&ran, &app).update(&mut app, |view, _| {
            view.model.lock().simulate_block("ls", "file");
        });
        assert!(!open(&mut app, &config));

        // A command is still running.
        let running = started_window(&mut app);
        terminal(&running, &app).update(&mut app, |view, _| {
            view.model.lock().simulate_long_running_block("top", "");
        });
        assert!(!open(&mut app, &config));

        // Something is typed.
        let typed = started_window(&mut app);
        terminal(&typed, &app).update(&mut app, |view, ctx| {
            view.input().clone().update(ctx, |input, ctx| {
                input.replace_buffer_content("git status", ctx);
            });
        });
        assert!(!open(&mut app, &config));

        // There is a second tab.
        let two_tabs = started_window(&mut app);
        two_tabs.update(&mut app, |workspace, ctx| {
            workspace.add_terminal_tab(false, ctx);
        });
        assert!(!open(&mut app, &config));

        for workspace in [&ran, &running, &typed] {
            workspace.read(&app, |workspace, _| assert_eq!(workspace.tab_count(), 1));
        }

        // An empty window beside them is the one that is used.
        let empty = started_window(&mut app);
        assert!(open(&mut app, &config));
        assert_eq!(titles(&empty, &app), ["First Tab", "Second Tab"]);
    });
}

#[test]
fn only_a_config_with_one_window_takes_over() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let workspace = started_window(&mut app);
        let mut config = make_mock_single_window_launch_config();

        config.windows.push(config.windows[0].clone());
        assert!(!open(&mut app, &config));
        config.windows.clear();
        assert!(!open(&mut app, &config));

        workspace.read(&app, |workspace, _| assert_eq!(workspace.tab_count(), 1));
    });
}
