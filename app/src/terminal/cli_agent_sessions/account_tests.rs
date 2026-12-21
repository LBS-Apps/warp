use std::collections::HashMap;

use smol_str::SmolStr;
use warpui::{App, EntityId};

use super::{account_from_command, parse_account, read_shared_account};
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{
    CLIAgentInputState, CLIAgentSession, CLIAgentSessionContext, CLIAgentSessionStatus,
    CLIAgentSessionsModel,
};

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
fn the_command_names_the_account_through_its_folder() {
    let aliases = HashMap::from([
        (
            SmolStr::new("claude2"),
            "/opt/bin/account2/claude --some-flag".to_owned(),
        ),
        (SmolStr::new("claude"), "/opt/bin/trust/claude".to_owned()),
    ]);
    for (command, expected) in [
        ("claude2", Some(2)),
        ("  claude2 --resume abc", Some(2)),
        ("/opt/bin/account13/claude", Some(13)),
        ("claude", None),
        ("claude3", None),
        ("/opt/bin/account/claude", None),
        ("/opt/bin/account0/claude", None),
        ("/opt/bin/accounts2/claude", None),
        ("", None),
    ] {
        assert_eq!(
            account_from_command(command, Some(&aliases)),
            expected,
            "{command:?}"
        );
    }
    assert_eq!(account_from_command("claude2", None), None);
}

#[test]
fn the_shared_account_file_holds_one_number() {
    for (text, expected) in [("1\n", Some(1)), ("\n", None), ("0", None), ("two", None)] {
        assert_eq!(parse_account(text), expected, "{text:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("claude_account");
    assert_eq!(read_shared_account(&file), None);
    std::fs::write(&file, "2\n").unwrap();
    assert_eq!(read_shared_account(&file), Some(2));
}

#[test]
fn a_session_shows_its_own_account_and_the_rest_follow_the_shared_login() {
    App::test((), |mut app| async move {
        let model = app.add_singleton_model(|_| CLIAgentSessionsModel::new());
        let [plain, own, asked_for_shared, remote, codex] = [(); 5].map(|()| EntityId::new());
        model.update(&mut app, |m, ctx| {
            m.set_shared_account(Some(1), ctx);
            for (id, account, session) in [
                (plain, None, session(CLIAgent::Claude, None)),
                (own, Some(2), session(CLIAgent::Claude, None)),
                (asked_for_shared, Some(1), session(CLIAgent::Claude, None)),
                (remote, None, session(CLIAgent::Claude, Some("me@host"))),
                (codex, None, session(CLIAgent::Codex, None)),
            ] {
                m.set_session_account(id, account);
                m.set_session(id, session, ctx);
            }
        });
        let shown = |app: &App| {
            model.read(app, |m, _| {
                [plain, own, asked_for_shared, remote, codex].map(|id| m.session_account(id))
            })
        };
        assert_eq!(shown(&app), [Some(1), Some(2), Some(1), None, None]);

        // The shared login moves to another account: only sessions of their own stay put.
        model.update(&mut app, |m, ctx| m.set_shared_account(Some(3), ctx));
        assert_eq!(shown(&app), [Some(3), Some(2), Some(3), None, None]);

        // The next command in the same terminal starts afresh.
        model.update(&mut app, |m, ctx| {
            m.remove_session(own, ctx);
            assert_eq!(m.session_account(own), None);
            m.set_session(own, session(CLIAgent::Claude, None), ctx);
        });
        assert_eq!(shown(&app)[1], Some(3));
    });
}
