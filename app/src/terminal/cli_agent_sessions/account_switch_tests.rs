use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use warpui::App;
use warpui::r#async::Timer;

use super::*;
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{
    CLIAgentInputState, CLIAgentSession, CLIAgentSessionContext, CLIAgentSessionStatus,
};

fn install(config_dir: &Path, script: &str) -> PathBuf {
    let program = config_dir.join(PROGRAM_NAME);
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    program
}

fn claude() -> CLIAgentSession {
    CLIAgentSession {
        agent: CLIAgent::Claude,
        status: CLIAgentSessionStatus::InProgress,
        session_context: CLIAgentSessionContext::default(),
        input_state: CLIAgentInputState::Closed,
        should_auto_toggle_input: false,
        listener: None,
        plugin_version: None,
        remote_host: None,
        draft_text: None,
        custom_command_prefix: None,
        received_rich_notification: false,
    }
}

fn answer(text: &str, is_pending: bool) -> SwitchAnswer {
    SwitchAnswer {
        account: 2,
        text: text.to_owned(),
        is_pending,
    }
}

#[test]
fn the_program_gets_the_account_and_the_terminal_and_answers_in_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let run = |script: &str| {
        let program = install(dir.path(), script);
        warpui::r#async::block_on(run_program(program, 2, "abc123".to_owned()))
    };
    assert_eq!(run("echo \"$1 $2\"").unwrap(), answer("2 abc123", true));
    assert_eq!(
        run("echo later; echo more; exit 3").unwrap(),
        answer("later", true)
    );
    assert_eq!(run("echo no; exit 1").unwrap(), answer("no", false));
    let error = format!("{:#}", run("echo me@example.com >&2; exit 1").unwrap_err());
    assert!(!error.contains("example"), "{error}");
}

#[test]
fn a_session_moves_alone_and_its_answer_goes_when_it_has_moved() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "echo \"to $1 in $2\"; exit 3");
        let model = app.add_singleton_model(|_| CLIAgentSessionsModel::new());
        let [moves, stays] = [(); 2].map(|()| EntityId::new());
        model.update(&mut app, |m, ctx| {
            m.set_shared_account(Some(1), ctx);
            for id in [moves, stays] {
                m.set_session(id, claude(), ctx);
            }
            m.set_terminal_id(moves, "abc".to_owned());
            assert!(!m.can_switch_account(moves), "no program");
            m.find_switch_program(dir.path());
            assert!(m.can_switch_account(moves));
            assert!(!m.can_switch_account(stays), "no id");
            m.switch_session_account(moves, 2, ctx);
        });
        for _ in 0..50 {
            if model.read(&app, |m, _| m.switch_answer(moves).is_some()) {
                break;
            }
            Timer::after(Duration::from_millis(100)).await;
        }
        model.update(&mut app, |m, ctx| {
            assert_eq!(m.switch_answer(moves), Some(&answer("to 2 in abc", true)));
            m.dismiss_switch_answer(moves, ctx);
            assert!(m.switch_answer(moves).is_some(), "it still moves");

            m.on_agent_account_signal(moves, "2", ctx);
            assert_eq!(m.session_account(moves), Some(2));
            assert_eq!(m.session_account(stays), Some(1));
            assert_eq!(m.switch_answer(moves), None);
            m.set_switch_answer(moves, answer("late", true), ctx);
            assert_eq!(m.switch_answer(moves), None, "it is there already");

            m.on_agent_account_signal(moves, "0", ctx);
            assert_eq!(m.session_account(moves), Some(1), "the shared login again");

            m.set_switch_answer(moves, answer("no", false), ctx);
            m.dismiss_switch_answer(moves, ctx);
            assert_eq!(m.switch_answer(moves), None);
        });
    });
}
