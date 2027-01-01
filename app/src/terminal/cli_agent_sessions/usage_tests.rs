use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use warpui::{App, EntityId};

use super::*;
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{
    CLIAgentInputState, CLIAgentSession, CLIAgentSessionContext, CLIAgentSessionStatus,
};

const REPORT: &str = r#"{"accounts": [
    {"number": 1, "name": "one@example.com", "measured_at": "2027-01-01T16:38:05Z", "limits": [
        {"name": "Week", "used_percent": 80, "resets_at": "2027-01-06T21:00:00+00:00"},
        {"name": "Session", "used_percent": 0.0, "resets_at": null}
    ]},
    {"number": 2, "name": "two@example.com", "measured_at": null}
]}"#;

fn install(config_dir: &Path, script: &str, mode: u32) -> PathBuf {
    let program = config_dir.join(PROGRAM_NAME);
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(mode)).unwrap();
    program
}

fn run(script: &str) -> anyhow::Result<Vec<AccountUsage>> {
    let dir = tempfile::tempdir().unwrap();
    warpui::r#async::block_on(run_program(install(dir.path(), script, 0o755)))
}

fn session(agent: CLIAgent, remote_host: Option<&str>) -> CLIAgentSession {
    CLIAgentSession {
        agent,
        status: CLIAgentSessionStatus::InProgress,
        session_context: CLIAgentSessionContext::default(),
        input_state: CLIAgentInputState::Closed,
        should_auto_toggle_input: false,
        listener: None,
        plugin_version: None,
        remote_host: remote_host.map(str::to_owned),
        draft_text: None,
        custom_command_prefix: None,
        received_rich_notification: false,
    }
}

#[test]
fn finds_only_an_executable_program() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(find_program(dir.path()), None);
    install(dir.path(), "", 0o644);
    assert_eq!(find_program(dir.path()), None);
    let program = install(dir.path(), "", 0o755);
    assert_eq!(find_program(dir.path()), Some(program));
}

#[test]
fn reads_what_the_program_prints() {
    let accounts = run(&format!("cat <<'END'\n{REPORT}\nEND")).unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].limits[0].used_percent, 80.);
    assert!(accounts[0].limits[0].resets_at.is_some());
    assert_eq!(accounts[0].limits[1].resets_at, None);
    assert_eq!(accounts[1].measured_at, None);
    assert!(accounts[1].limits.is_empty());
}

#[test]
fn errors_do_not_repeat_what_the_program_printed() {
    for script in [
        "echo me@example.com; echo me@example.com >&2; exit 3",
        "echo '{\"accounts\": \"me@example.com\"}'",
        "echo me@example.com",
    ] {
        let error = format!("{:#}", run(script).unwrap_err());
        assert!(!error.contains("example"), "{error}");
    }
}

#[test]
fn only_local_claude_sessions_have_numbers() {
    App::test((), |mut app| async move {
        let model = app.add_singleton_model(|_| CLIAgentSessionsModel::new());
        let [shared, own, remote, codex, no_agent] = [(); 5].map(|()| EntityId::new());
        model.update(&mut app, |m, ctx| {
            m.set_shared_account(Some(1), ctx);
            m.set_session_account(own, Some(2));
            for (id, session) in [
                (shared, session(CLIAgent::Claude, None)),
                (own, session(CLIAgent::Claude, None)),
                (remote, session(CLIAgent::Claude, Some("me@host"))),
                (codex, session(CLIAgent::Codex, None)),
            ] {
                m.set_session(id, session, ctx);
            }
            assert!(m.session_usage(shared).is_none(), "nothing is known yet");
            m.set_usage(parse_report(REPORT.as_bytes()).unwrap(), ctx);
        });
        model.read(&app, |m, _| {
            let own_name = |id| {
                let usage = m.session_usage(id)?;
                assert_eq!(usage.accounts.len(), 2);
                usage.own().map(|account| account.name.as_str())
            };
            assert_eq!(own_name(shared), Some("one@example.com"));
            assert_eq!(own_name(own), Some("two@example.com"));
            for id in [remote, codex, no_agent] {
                assert!(m.session_usage(id).is_none());
            }
        });
    });
}

#[test]
fn a_look_right_after_the_last_request_asks_nothing() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "exit 1", 0o755);
        let model = app.add_singleton_model(|_| CLIAgentSessionsModel::new());
        model.update(&mut app, |m, ctx| {
            m.refresh_usage(ctx);
            assert!(m.usage.last_run.is_none(), "no program, no request");

            m.usage.program = find_program(dir.path());
            m.refresh_usage(ctx);
            let first = m.usage.last_run;
            assert!(first.is_some());

            m.usage.is_running = false;
            m.refresh_usage(ctx);
            assert_eq!(m.usage.last_run, first);

            m.usage.last_run = first.and_then(|at| at.checked_sub(MIN_INTERVAL));
            m.refresh_usage(ctx);
            assert!(m.usage.last_run > first);
        });
    });
}
