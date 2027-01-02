use std::cell::RefCell;
use std::rc::Rc;

use warp_core::settings::Setting as _;
use warp_terminal::model::escape_sequences::{BRACKETED_PASTE_END, BRACKETED_PASTE_START};
use warpui::{App, AppContext, SingletonEntity, ViewContext};

use super::super::{AIBlockMetadata, RichContentMetadata, RichContentType};
use super::*;
use crate::ai::agent::conversation::AIConversationId;
use crate::ai::agent::task::TaskId;
use crate::ai::agent::{AIAgentInput, ServerOutputId, UserQueryMode};
use crate::ai::blocklist::agent_view::AgentViewEntryOrigin;
use crate::ai::blocklist::block::cli_controller::UserTakeOverReason;
use crate::ai::blocklist::model::{
    AIBlockModel, AIBlockOutputStatus, AIRequestType, OutputStatusUpdateCallback,
};
use crate::ai::blocklist::{AIBlock, ClientIdentifiers};
use crate::ai::llms::LLMId;
use crate::features::FeatureFlag;
use crate::settings::AISettings;
use crate::terminal::cli_agent_sessions::{
    CLIAgentInputState, CLIAgentSession, CLIAgentSessionContext, CLIAgentSessionStatus,
    CLIAgentSessionsModel,
};
use crate::terminal::model::ansi::{BootstrappedValue, Handler as _, InitShellValue};
use crate::terminal::shared_session::SharedSessionSource;
use crate::terminal::{CLIAgent, Event};
use crate::test_util::add_window_with_terminal;
use crate::test_util::terminal::initialize_app_for_terminal_view;

struct PendingAIBlockModel {
    conversation_id: AIConversationId,
    input: Vec<AIAgentInput>,
    model_id: LLMId,
}

impl PendingAIBlockModel {
    fn new(conversation_id: AIConversationId, input: Vec<AIAgentInput>) -> Self {
        Self {
            conversation_id,
            input,
            model_id: LLMId::from("fake-llm"),
        }
    }
}

impl AIBlockModel for PendingAIBlockModel {
    type View = AIBlock;

    fn status(&self, _app: &AppContext) -> AIBlockOutputStatus {
        AIBlockOutputStatus::Pending
    }

    fn server_output_id(&self, _app: &AppContext) -> Option<ServerOutputId> {
        None
    }

    fn model_id(&self, _app: &AppContext) -> Option<LLMId> {
        None
    }

    fn base_model<'a>(&'a self, _app: &'a AppContext) -> Option<&'a LLMId> {
        Some(&self.model_id)
    }

    fn inputs_to_render<'a>(&'a self, _app: &'a AppContext) -> &'a [AIAgentInput] {
        &self.input
    }

    fn conversation_id(&self, _app: &AppContext) -> Option<AIConversationId> {
        Some(self.conversation_id)
    }

    fn on_updated_output(
        &self,
        _callback: OutputStatusUpdateCallback<AIBlock>,
        _ctx: &mut ViewContext<AIBlock>,
    ) {
    }

    fn request_type(&self, _app: &AppContext) -> AIRequestType {
        AIRequestType::Active
    }
}

fn simulate_user_started_long_running_command(view: &mut TerminalView) {
    {
        let mut model = view.model.lock();
        model.init_shell(InitShellValue {
            session_id: 0.into(),
            shell: "zsh".to_owned(),
            ..Default::default()
        });
        model.bootstrapped(BootstrappedValue {
            shell: "zsh".to_owned(),
            ..Default::default()
        });
        model.simulate_long_running_block("ssh localhost", "Password:");
    }
}

fn transition_to_user_handoff_state(
    view: &mut TerminalView,
    reason: UserTakeOverReason,
    ctx: &mut ViewContext<TerminalView>,
) -> AIConversationId {
    let conversation_id = view.agent_view_controller().update(ctx, |controller, ctx| {
        controller
            .try_enter_inline_agent_view(None, AgentViewEntryOrigin::LongRunningCommand, ctx)
            .expect("inline agent view should create a conversation")
    });
    view.model
        .lock()
        .block_list_mut()
        .active_block_mut()
        .set_is_agent_tagged_in(true);

    let task_id = TaskId::new("test-task".to_owned());
    view.model
        .lock()
        .block_list_mut()
        .active_block_mut()
        .set_agent_interaction_mode_for_agent_monitored_command(&task_id, conversation_id)
        .expect("tagged-in command should transition to agent-monitored");

    view.cli_subagent_controller.update(ctx, |controller, ctx| {
        controller.switch_control_to_user(reason, ctx);
    });

    conversation_id
}

fn insert_pending_ai_block(
    view: &mut TerminalView,
    conversation_id: AIConversationId,
    ctx: &mut ViewContext<TerminalView>,
) {
    let ai_block_model = Rc::new(PendingAIBlockModel::new(
        conversation_id,
        vec![AIAgentInput::UserQuery {
            query: "help with this running command".to_owned(),
            context: vec![].into(),
            static_query_type: None,
            referenced_attachments: Default::default(),
            user_query_mode: UserQueryMode::default(),
            running_command: None,
            intended_agent: None,
            base: None,
        }],
    ));
    let ai_block = ctx.add_typed_action_view(|ctx| {
        AIBlock::new(
            ai_block_model.clone(),
            view.model.clone(),
            ClientIdentifiers {
                client_exchange_id: Default::default(),
                conversation_id,
                response_stream_id: None,
            },
            view.ai_controller.clone(),
            view.get_relevant_files_controller.clone(),
            None,
            None,
            view.ai_action_model.clone(),
            view.ai_context_model.clone(),
            view.find_model.clone(),
            view.active_session.clone(),
            &view.cli_subagent_controller,
            &view.model_events_handle,
            view.agent_view_controller.clone(),
            view.ambient_agent_view_model.clone(),
            view.view_handle.clone(),
            view.id(),
            ctx,
        )
    });

    view.insert_rich_content(
        Some(RichContentType::AIBlock),
        ai_block.clone(),
        Some(RichContentMetadata::AIBlock(AIBlockMetadata {
            exchange_id: Default::default(),
            conversation_id,
            ai_block_handle: ai_block,
        })),
        RichContentInsertionPosition::Append {
            insert_below_long_running_block: false,
        },
        ctx,
    );
}

#[test]
fn use_agent_footer_renders_for_manual_handoff_even_when_user_command_footer_setting_disabled() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        FeatureFlag::AgentView.set_enabled(true);
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            let _ = settings
                .should_render_use_agent_footer_for_user_commands
                .set_value(false, ctx);
        });

        let terminal = add_window_with_terminal(&mut app, None);

        terminal.update(&mut app, |view, ctx| {
            simulate_user_started_long_running_command(view);

            view.maybe_show_use_agent_footer_in_blocklist(ctx);
            {
                let model = view.model.lock();
                assert!(!view.should_render_use_agent_footer(&model, ctx));
                let active_block_index = model.block_list().active_block_index();
                assert!(
                    model
                        .block_list()
                        .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                        .is_none()
                );
            }

            transition_to_user_handoff_state(view, UserTakeOverReason::Manual, ctx);

            view.maybe_show_use_agent_footer_in_blocklist(ctx);
            let model = view.model.lock();
            assert!(view.should_render_use_agent_footer(&model, ctx));
            let active_block_index = model.block_list().active_block_index();
            let rendered_footer_view_id = model
                .block_list()
                .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                .map(|(_, item)| item.view_id);
            assert_eq!(rendered_footer_view_id, Some(view.use_agent_footer.id()));
        });
    })
}

#[test]
fn use_agent_footer_renders_for_manual_handoff_when_unfinished_ai_block_remains() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        FeatureFlag::AgentView.set_enabled(true);

        let terminal = add_window_with_terminal(&mut app, None);

        terminal.update(&mut app, |view, ctx| {
            simulate_user_started_long_running_command(view);

            let conversation_id = view.agent_view_controller().update(ctx, |controller, ctx| {
                controller
                    .try_enter_inline_agent_view(
                        None,
                        AgentViewEntryOrigin::LongRunningCommand,
                        ctx,
                    )
                    .expect("inline agent view should create a conversation")
            });
            view.model
                .lock()
                .block_list_mut()
                .active_block_mut()
                .set_is_agent_tagged_in(true);
            let task_id = TaskId::new("test-task".to_owned());
            view.model
                .lock()
                .block_list_mut()
                .active_block_mut()
                .set_agent_interaction_mode_for_agent_monitored_command(&task_id, conversation_id)
                .expect("tagged-in command should transition to agent-monitored");

            insert_pending_ai_block(view, conversation_id, ctx);
            assert!(view.active_ai_block(ctx).is_some());

            view.cli_subagent_controller.update(ctx, |controller, ctx| {
                controller.switch_control_to_user(UserTakeOverReason::Manual, ctx);
            });
        });

        terminal.read(&app, |view, ctx| {
            let model = view.model.lock();
            assert!(view.should_render_use_agent_footer(&model, ctx));
            let active_block_index = model.block_list().active_block_index();
            let rendered_footer_view_id = model
                .block_list()
                .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                .map(|(_, item)| item.view_id);
            assert_eq!(rendered_footer_view_id, Some(view.use_agent_footer.id()));
        });
    })
}

/// During the setup phase of a cloud agent (ambient) shared session — LRCs
/// running before any CLI agent has started — the use-agent footer must stay
/// hidden.
#[test]
fn use_agent_footer_hidden_during_cloud_agent_setup_lrc() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);

        let terminal = add_window_with_terminal(&mut app, None);

        terminal.update(&mut app, |view, ctx| {
            simulate_user_started_long_running_command(view);

            // Cloud agent setup phase: ambient source type set, LRC running,
            // NO CLIAgentSession registered yet.
            view.model
                .lock()
                .set_shared_session_source(SharedSessionSource::ambient_agent(None));
            assert!(view.model.lock().is_shared_ambient_agent_session());
            assert!(
                CLIAgentSessionsModel::as_ref(ctx)
                    .session(view.id())
                    .is_none(),
                "precondition: no CLI agent session yet",
            );

            view.maybe_show_use_agent_footer_in_blocklist(ctx);

            let model = view.model.lock();
            assert!(
                !view.should_render_use_agent_footer(&model, ctx),
                "footer should be hidden during cloud agent setup LRCs",
            );
            let active_block_index = model.block_list().active_block_index();
            assert!(
                model
                    .block_list()
                    .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                    .is_none(),
                "footer rich content should not be in the blocklist during cloud setup",
            );
        });
    })
}

/// When viewing a shared cloud-agent (ambient agent) session whose sharer is
/// running a CLI agent, the CLI agent footer should still render.
#[test]
fn cli_agent_footer_renders_for_viewer_of_shared_cloud_agent_session() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);

        let terminal = add_window_with_terminal(&mut app, None);

        terminal.update(&mut app, |view, ctx| {
            simulate_user_started_long_running_command(view);

            // Mark the model as a shared ambient (cloud) agent session, mirroring
            // what the viewer's terminal manager does on `JoinedSuccessfully`.
            view.model
                .lock()
                .set_shared_session_source(SharedSessionSource::ambient_agent(None));
            assert!(view.model.lock().is_shared_ambient_agent_session());

            // Inject a CLI agent session as `apply_cli_agent_state_update` would on
            // the viewer when the sharer reports an active CLI agent.
            let view_id = view.id();
            CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                sessions.set_session(
                    view_id,
                    CLIAgentSession {
                        agent: CLIAgent::Claude,
                        status: CLIAgentSessionStatus::InProgress,
                        session_context: CLIAgentSessionContext::default(),
                        input_state: CLIAgentInputState::Closed,
                        listener: None,
                        plugin_version: None,
                        remote_host: None,
                        draft_text: None,
                        custom_command_prefix: None,
                        received_rich_notification: false,
                        should_auto_toggle_input: false,
                    },
                    ctx,
                );
            });

            view.maybe_show_use_agent_footer_in_blocklist(ctx);

            let model = view.model.lock();
            assert!(
                view.should_render_use_agent_footer(&model, ctx),
                "footer should render for viewer of shared cloud agent session with CLI agent",
            );
            let active_block_index = model.block_list().active_block_index();
            let rendered_footer_view_id = model
                .block_list()
                .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                .map(|(_, item)| item.view_id);
            assert_eq!(rendered_footer_view_id, Some(view.use_agent_footer.id()));
        });
    })
}

#[test]
fn cli_agent_footer_does_not_render_for_warp_tui_session() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);

        let terminal = add_window_with_terminal(&mut app, None);

        terminal.update(&mut app, |view, ctx| {
            simulate_user_started_long_running_command(view);

            CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                sessions.set_session(
                    view.id(),
                    CLIAgentSession {
                        agent: CLIAgent::WarpTui,
                        status: CLIAgentSessionStatus::InProgress,
                        session_context: CLIAgentSessionContext::default(),
                        input_state: CLIAgentInputState::Closed,
                        listener: None,
                        plugin_version: None,
                        remote_host: None,
                        draft_text: None,
                        custom_command_prefix: None,
                        received_rich_notification: false,
                        should_auto_toggle_input: false,
                    },
                    ctx,
                );
            });

            view.maybe_show_use_agent_footer_in_blocklist(ctx);

            let model = view.model.lock();
            assert!(!view.should_render_use_agent_footer(&model, ctx));
            let active_block_index = model.block_list().active_block_index();
            assert!(
                model
                    .block_list()
                    .last_non_hidden_rich_content_block_after_block(Some(active_block_index))
                    .is_none()
            );
        });
    })
}
#[test]
fn test_rich_input_submit_strategy_for_muse_uses_bracketed_paste() {
    assert_eq!(
        rich_input_submit_strategy(CLIAgent::Muse),
        RichInputSubmitStrategy::BracketedPaste
    );
}

#[test]
fn test_rich_input_submit_strategy_for_oh_my_pi() {
    assert_eq!(
        rich_input_submit_strategy(CLIAgent::OhMyPi),
        RichInputSubmitStrategy::BracketedPaste
    );
}

#[test]
fn test_rich_input_submit_strategy_for_antigravity() {
    assert_eq!(
        rich_input_submit_strategy(CLIAgent::Antigravity),
        RichInputSubmitStrategy::DelayedEnter
    );
}

/// Hermes interprets embedded newlines as submit actions when text is written
/// directly. Bracketed paste preserves them as part of one input payload.
#[test]
fn test_rich_input_submit_strategy_for_hermes_uses_bracketed_paste() {
    assert_eq!(
        rich_input_submit_strategy(CLIAgent::Hermes),
        RichInputSubmitStrategy::BracketedPaste
    );
}

#[test]
fn insert_cli_agent_voice_text_hermes_multiline_uses_bracketed_paste_without_submitting() {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);

        let terminal = add_window_with_terminal(&mut app, None);
        let pty_writes = Rc::new(RefCell::new(Vec::new()));
        let writes = pty_writes.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&terminal, move |_, event, _| {
                if let Event::WriteBytesToPty { bytes } = event {
                    writes.borrow_mut().push(bytes.to_vec());
                }
            });
        });

        terminal.update(&mut app, |view, ctx| {
            CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                sessions.set_session(
                    view.view_id,
                    CLIAgentSession {
                        agent: CLIAgent::Hermes,
                        status: CLIAgentSessionStatus::InProgress,
                        session_context: CLIAgentSessionContext::default(),
                        input_state: CLIAgentInputState::Closed,
                        should_auto_toggle_input: false,
                        listener: None,
                        remote_host: None,
                        plugin_version: None,
                        draft_text: None,
                        custom_command_prefix: None,
                        received_rich_notification: false,
                    },
                    ctx,
                );
            });

            view.handle_use_agent_footer_event(
                &UseAgentToolbarEvent::InsertIntoCLIPty("line1\nline2".to_owned()),
                ctx,
            );
        });

        let writes = pty_writes.borrow();
        assert_eq!(
            writes.len(),
            1,
            "voice transcription should be inserted without a separate submit"
        );

        let mut expected_paste =
            Vec::with_capacity(BRACKETED_PASTE_START.len() + 11 + BRACKETED_PASTE_END.len());
        expected_paste.extend_from_slice(BRACKETED_PASTE_START);
        expected_paste.extend_from_slice(b"line1\nline2");
        expected_paste.extend_from_slice(BRACKETED_PASTE_END);
        assert_eq!(writes[0], expected_paste);
    })
}

#[cfg(feature = "voice_input")]
#[test]
fn lone_microphone_shares_the_bottom_line_of_a_full_screen_agent() {
    use crate::ai::blocklist::agent_view::agent_input_footer::toolbar_item::AgentToolbarItemKind;
    use crate::terminal::session_settings::{CLIAgentToolbarChipSelection, SessionSettings};

    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let terminal = add_window_with_terminal(&mut app, None);

        let set_toolbar = |app: &mut App, left: Vec<AgentToolbarItemKind>| {
            SessionSettings::handle(app).update(app, |settings, ctx| {
                settings
                    .cli_agent_footer_chip_selection
                    .set_value(
                        CLIAgentToolbarChipSelection::Custom {
                            left,
                            right: vec![AgentToolbarItemKind::VoiceInput],
                        },
                        ctx,
                    )
                    .unwrap();
            });
        };
        let is_inline = |app: &mut App| {
            terminal.read(app, |view, ctx| {
                // Rendering holds the model lock, which every check on this path has to respect.
                view.render(ctx);
                view.use_agent_footer.as_ref(ctx).render(ctx);
                view.use_agent_footer
                    .as_ref(ctx)
                    .is_voice_button_inline(&view.model.lock(), ctx)
            })
        };

        set_toolbar(&mut app, vec![]);
        terminal.update(&mut app, |view, ctx| {
            CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                sessions.set_session(
                    view.view_id,
                    CLIAgentSession {
                        agent: CLIAgent::Claude,
                        status: CLIAgentSessionStatus::InProgress,
                        session_context: CLIAgentSessionContext::default(),
                        input_state: CLIAgentInputState::Closed,
                        should_auto_toggle_input: false,
                        listener: None,
                        remote_host: None,
                        plugin_version: None,
                        draft_text: None,
                        custom_command_prefix: None,
                        received_rich_notification: false,
                    },
                    ctx,
                );
            });
        });
        assert!(!is_inline(&mut app), "outside the full-screen view");

        terminal.update(&mut app, |view, _| {
            view.model.lock().enter_alt_screen(true);
        });
        assert!(is_inline(&mut app));

        set_toolbar(&mut app, vec![AgentToolbarItemKind::Settings]);
        assert!(!is_inline(&mut app), "other items need the strip");
    });
}

#[cfg(feature = "voice_input")]
#[test]
fn account_usage_opens_on_hover_and_stays_open_after_a_click() {
    use std::time::Duration;

    use pathfinder_geometry::rect::RectF;
    use pathfinder_geometry::vector::{Vector2F, vec2f};
    use warpui::Event;
    use warpui::r#async::Timer;

    use crate::ai::blocklist::agent_view::agent_input_footer::account_usage::{
        account_position_id, button_position_id, popup_position_id,
    };
    use crate::ai::blocklist::agent_view::agent_input_footer::toolbar_item::AgentToolbarItemKind;
    use crate::terminal::cli_agent_sessions::usage::{AccountUsage, UsageLimit};
    use crate::terminal::session_settings::{CLIAgentToolbarChipSelection, SessionSettings};

    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let terminal = add_window_with_terminal(&mut app, None);
        let window_id = app.read(|ctx| terminal.window_id(ctx));
        let view_id = terminal.id();
        SessionSettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .cli_agent_footer_chip_selection
                .set_value(
                    CLIAgentToolbarChipSelection::Custom {
                        left: vec![],
                        right: vec![AgentToolbarItemKind::VoiceInput],
                    },
                    ctx,
                )
                .unwrap();
        });
        // The app's own drawing: it draws again only the views that ask for it, and then repeats the
        // pointer's position to them.
        let presenter = app
            .read(|ctx| ctx.presenter(window_id))
            .expect("the window is drawn");
        let window = app
            .read(|ctx| Some(ctx.windows().platform_window(window_id)?.size()))
            .expect("the window has a size");
        let position =
            |id: String| -> Option<RectF> { presenter.borrow().position_cache().get_position(id) };
        let send = |app: &mut App, event: Event| {
            let presenter = presenter.clone();
            app.update(|ctx| ctx.simulate_window_event(event, window_id, presenter));
        };
        let point_at = |app: &mut App, at: Vector2F| {
            for x_offset in [0., 1., 2.] {
                send(
                    app,
                    Event::MouseMoved {
                        position: at + vec2f(x_offset, 0.),
                        cmd: false,
                        shift: false,
                        is_synthetic: false,
                    },
                );
            }
        };
        let click = |app: &mut App, at: Vector2F| {
            let modifiers = Default::default();
            send(
                app,
                Event::LeftMouseDown {
                    position: at,
                    modifiers,
                    click_count: 1,
                    is_first_mouse: false,
                },
            );
            send(
                app,
                Event::LeftMouseUp {
                    position: at,
                    modifiers,
                },
            );
        };
        let is_open = |app: &App| {
            terminal.read(app, |view, ctx| {
                view.use_agent_footer
                    .as_ref(ctx)
                    .agent_input_footer
                    .as_ref(ctx)
                    .account_usage_button()
                    .as_ref(ctx)
                    .is_open()
            })
        };
        let rest_at = async |app: &mut App, at: Vector2F| {
            point_at(app, at);
            Timer::after(Duration::from_millis(700)).await;
        };

        let account = |number| AccountUsage {
            number,
            name: format!("account{number}@example.com"),
            measured_at: Some(chrono::Utc::now()),
            limits: vec![UsageLimit {
                name: "Week".to_owned(),
                used_percent: 80.,
                resets_at: Some(chrono::Utc::now() + chrono::TimeDelta::hours(5)),
            }],
        };
        let set_usage = |app: &mut App, accounts: Vec<AccountUsage>| {
            CLIAgentSessionsModel::handle(app).update(app, |sessions, ctx| {
                sessions.set_usage(accounts, ctx);
            });
        };

        // The button is there whichever comes last, the session or the numbers.
        set_usage(&mut app, vec![account(1), account(2)]);
        terminal.update(&mut app, |view, ctx| {
            CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                sessions.set_session_account(view.view_id, Some(1));
                sessions.set_session(
                    view.view_id,
                    CLIAgentSession {
                        agent: CLIAgent::Claude,
                        status: CLIAgentSessionStatus::InProgress,
                        session_context: CLIAgentSessionContext::default(),
                        input_state: CLIAgentInputState::Closed,
                        should_auto_toggle_input: false,
                        listener: None,
                        remote_host: None,
                        plugin_version: None,
                        draft_text: None,
                        custom_command_prefix: None,
                        received_rich_notification: false,
                    },
                    ctx,
                );
            });
            view.model.lock().enter_alt_screen(true);
            ctx.notify();
        });
        // The terminal takes its size from the first time it is drawn.
        Timer::after(Duration::from_millis(200)).await;
        let first = position(button_position_id(view_id)).expect("the button is drawn");
        set_usage(&mut app, vec![]);
        assert_eq!(position(button_position_id(view_id)), None, "no numbers");
        set_usage(&mut app, vec![account(1), account(2)]);
        let button = position(button_position_id(view_id)).expect("the button is drawn");
        assert_eq!(button, first);
        assert!(button.min_y() > window.y() * 0.9, "{button:?}");
        assert!(!is_open(&app));
        let far_away = vec2f(20., 20.);

        // Crossing the button quickly opens nothing; staying on it does.
        point_at(&mut app, button.center());
        rest_at(&mut app, far_away).await;
        assert!(!is_open(&app));
        rest_at(&mut app, button.center()).await;
        assert!(is_open(&app));
        let popup = position(popup_position_id(view_id)).expect("the popup is drawn");
        assert!(popup.max_y() < button.min_y(), "{popup:?} {button:?}");
        assert!(
            popup.min_y() > 0. && popup.max_x() <= window.x(),
            "{popup:?}"
        );

        // It stays while the pointer is on the numbers, pressed or not, and goes when it leaves.
        rest_at(&mut app, popup.center()).await;
        assert!(is_open(&app));
        click(&mut app, popup.center());
        assert!(is_open(&app));
        rest_at(&mut app, far_away).await;
        assert!(!is_open(&app));

        // A click keeps it open without the pointer, and the next one closes it for good.
        rest_at(&mut app, button.center()).await;
        click(&mut app, button.center());
        rest_at(&mut app, far_away).await;
        assert!(is_open(&app));
        rest_at(&mut app, button.center()).await;
        click(&mut app, button.center());
        assert!(!is_open(&app));
        rest_at(&mut app, button.center()).await;
        assert!(!is_open(&app), "the pointer never left the button");
        rest_at(&mut app, far_away).await;

        // So does a click anywhere else.
        rest_at(&mut app, button.center()).await;
        click(&mut app, button.center());
        rest_at(&mut app, far_away).await;
        assert!(is_open(&app));
        click(&mut app, far_away);
        assert!(!is_open(&app));

        // Without a program that moves sessions, the accounts are only shown.
        rest_at(&mut app, button.center()).await;
        assert_eq!(position(account_position_id(view_id, 2)), None);
        rest_at(&mut app, far_away).await;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("claude_switch");
            let asked = dir.path().join("asked");
            let script = format!(
                "#!/bin/sh\necho \"$1 $2\" >> '{}'\necho later\nexit 3\n",
                asked.display()
            );
            std::fs::write(&program, script).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            CLIAgentSessionsModel::handle(&app).update(&mut app, |sessions, ctx| {
                sessions.find_switch_program(dir.path());
                sessions.set_terminal_id(view_id, "abc".to_owned());
                ctx.notify();
            });
            rest_at(&mut app, button.center()).await;
            assert_eq!(
                position(account_position_id(view_id, 1)),
                None,
                "its own account is not a choice"
            );
            let other = position(account_position_id(view_id, 2)).expect("a choice");
            let popup = position(popup_position_id(view_id)).expect("the popup is drawn");
            assert!(popup.contains_rect(other), "{popup:?} {other:?}");

            rest_at(&mut app, other.center()).await;
            click(&mut app, other.center());
            for _ in 0..50 {
                if position(account_position_id(view_id, 1)).is_some() {
                    break;
                }
                Timer::after(Duration::from_millis(100)).await;
            }
            assert_eq!(std::fs::read_to_string(&asked).unwrap(), "2 abc\n");
            assert!(is_open(&app), "the answer can be read");
            assert!(
                position(account_position_id(view_id, 1)).is_some(),
                "it can still stay"
            );

            // The agent is there: the popup shows the new account as this session's own.
            CLIAgentSessionsModel::handle(&app).update(&mut app, |sessions, ctx| {
                sessions.on_agent_account_signal(view_id, "2", ctx);
            });
            assert!(position(account_position_id(view_id, 1)).is_some());
            assert_eq!(position(account_position_id(view_id, 2)), None);
        }
    });
}
