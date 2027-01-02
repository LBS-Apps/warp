//! Moves one session to another signed-in account, for the button beside the microphone.
//!
//! A running agent cannot change its account, so a program on this machine does the work:
//! `claude_switch` in Warp's config folder. It is called with the account's number, as in
//! [`super::usage`], and the terminal's id, which its programs find in
//! `WARP_TERMINAL_SESSION_UUID`. It prints one line for the user and ends with
//!
//! - 0 when the session moves now,
//! - 3 when it moves later, for example once the agent is done,
//! - anything else when it stays where it is.
//!
//! Whatever starts the agent again in the same terminal then sends the new number with the
//! [`warp_core::cli_agent_protocol::AGENT_ACCOUNT_SENTINEL`] signal. Without the program, accounts
//! cannot be chosen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

use warpui::{EntityId, ModelContext};

use super::account::parse_account;
use super::{CLIAgentSessionsModel, CLIAgentSessionsModelEvent};

const PROGRAM_NAME: &str = "claude_switch";
#[cfg(not(target_family = "wasm"))]
const TIMEOUT: Duration = Duration::from_secs(20);
const EXIT_CODE_LATER: i32 = 3;
const FAILED_TEXT: &str = "That did not work";

/// What became of the last request to move a session.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchAnswer {
    pub account: u8,
    pub text: String,
    /// The session will still move, so the answer stays until it does.
    pub is_pending: bool,
}

#[derive(Default)]
pub(super) struct AccountSwitch {
    program: Option<PathBuf>,
    terminal_ids: HashMap<EntityId, String>,
    answers: HashMap<EntityId, SwitchAnswer>,
}

/// The errors say nothing of what the program printed: it can hold account names.
#[cfg(not(target_family = "wasm"))]
async fn run_program(
    program: PathBuf,
    account: u8,
    terminal_id: String,
) -> anyhow::Result<SwitchAnswer> {
    use anyhow::{Context as _, anyhow};
    use warpui::r#async::FutureExt as _;

    let mut command = command::r#async::Command::new(program);
    command
        .arg(account.to_string())
        .arg(terminal_id)
        .kill_on_drop(true);
    let output = command
        .output()
        .with_timeout(TIMEOUT)
        .await
        .map_err(|_| anyhow!("timed out"))?
        .context("failed to start")?;
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.lines().next().unwrap_or_default().trim();
    if text.is_empty() {
        return Err(anyhow!("no answer, {}", output.status));
    }
    Ok(SwitchAnswer {
        account,
        text: text.to_owned(),
        is_pending: matches!(output.status.code(), Some(0 | EXIT_CODE_LATER)),
    })
}

#[cfg(target_family = "wasm")]
async fn run_program(
    _program: PathBuf,
    _account: u8,
    _terminal_id: String,
) -> anyhow::Result<SwitchAnswer> {
    anyhow::bail!("not available here")
}

impl CLIAgentSessionsModel {
    pub(crate) fn find_switch_program(&mut self, config_dir: &Path) {
        let program = config_dir.join(PROGRAM_NAME);
        self.switch.program =
            warp_util::path::file_exists_and_is_executable(&program).then_some(program);
    }

    /// Records the id that the programs in a terminal know it by.
    pub(crate) fn set_terminal_id(&mut self, terminal_view_id: EntityId, terminal_id: String) {
        self.switch
            .terminal_ids
            .insert(terminal_view_id, terminal_id);
    }

    pub(super) fn can_switch_account(&self, terminal_view_id: EntityId) -> bool {
        self.switch.program.is_some() && self.switch.terminal_ids.contains_key(&terminal_view_id)
    }

    pub(super) fn switch_answer(&self, terminal_view_id: EntityId) -> Option<&SwitchAnswer> {
        self.switch.answers.get(&terminal_view_id)
    }

    pub(super) fn forget_switch_answer(&mut self, terminal_view_id: EntityId) {
        self.switch.answers.remove(&terminal_view_id);
    }

    /// Asks for this terminal's session to go on with another account. Other sessions stay.
    pub fn switch_session_account(
        &mut self,
        terminal_view_id: EntityId,
        account: u8,
        ctx: &mut ModelContext<Self>,
    ) {
        let (Some(program), Some(terminal_id)) = (
            self.switch.program.clone(),
            self.switch.terminal_ids.get(&terminal_view_id).cloned(),
        ) else {
            return;
        };
        ctx.spawn(
            run_program(program, account, terminal_id),
            move |model, result, ctx| {
                let answer = result.unwrap_or_else(|err| {
                    log::warn!("Could not move a session to another account: {err:#}");
                    SwitchAnswer {
                        account,
                        text: FAILED_TEXT.to_owned(),
                        is_pending: false,
                    }
                });
                model.set_switch_answer(terminal_view_id, answer, ctx);
            },
        );
    }

    pub(crate) fn set_switch_answer(
        &mut self,
        terminal_view_id: EntityId,
        answer: SwitchAnswer,
        ctx: &mut ModelContext<Self>,
    ) {
        // The session can be there before the program's own end is noticed.
        if self.session_account(terminal_view_id) == Some(answer.account) && answer.is_pending {
            return;
        }
        self.switch.answers.insert(terminal_view_id, answer);
        ctx.notify();
    }

    /// An answer that promises nothing is over once it was read.
    pub fn dismiss_switch_answer(
        &mut self,
        terminal_view_id: EntityId,
        ctx: &mut ModelContext<Self>,
    ) {
        if self
            .switch_answer(terminal_view_id)
            .is_some_and(|answer| !answer.is_pending)
        {
            self.forget_switch_answer(terminal_view_id);
            ctx.notify();
        }
    }

    /// The agent in this terminal goes on with another account: `signal` is its number, or 0 for
    /// the login that sessions share.
    pub fn on_agent_account_signal(
        &mut self,
        terminal_view_id: EntityId,
        signal: &str,
        ctx: &mut ModelContext<Self>,
    ) {
        self.set_session_account(terminal_view_id, parse_account(signal));
        self.forget_switch_answer(terminal_view_id);
        if let Some(session) = self.session(terminal_view_id) {
            let agent = session.agent;
            ctx.emit(CLIAgentSessionsModelEvent::SessionUpdated {
                terminal_view_id,
                agent,
            });
        }
        ctx.notify();
    }
}

#[cfg(all(test, unix))]
#[path = "account_switch_tests.rs"]
mod tests;
