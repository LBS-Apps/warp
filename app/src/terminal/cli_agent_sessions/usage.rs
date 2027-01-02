//! How much of each signed-in account's limits is used, for the button beside the microphone.
//!
//! The numbers come from a program on this machine, `claude_usage` in Warp's config folder. It
//! prints one JSON object, and every field that can be missing is marked below:
//!
//! ```json
//! {"accounts": [{
//!   "number": 1,
//!   "name": "me@example.com",
//!   "measured_at": "2027-01-01T16:38:05Z",
//!   "limits": [{"name": "Week", "used_percent": 80, "resets_at": "2027-01-06T21:00:00Z"}]
//! }]}
//! ```
//!
//! Accounts carry the numbers that [`super::account`] gives to sessions, and an account's first
//! limit is the one its ring shows. Without the program there is no button.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use instant::Instant;
use serde::Deserialize;
use warpui::{EntityId, ModelContext};

use super::CLIAgentSessionsModel;
use super::account_switch::SwitchAnswer;

const PROGRAM_NAME: &str = "claude_usage";
const POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Opening the numbers asks for new ones, unless the last request is more recent than this.
const MIN_INTERVAL: Duration = Duration::from_secs(60);
#[cfg(not(target_family = "wasm"))]
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AccountUsage {
    pub number: u8,
    pub name: String,
    /// Absent when there never was an answer for this account.
    pub measured_at: Option<DateTime<Utc>>,
    /// Empty when the account's numbers are not known.
    #[serde(default)]
    pub limits: Vec<UsageLimit>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UsageLimit {
    pub name: String,
    pub used_percent: f32,
    /// Absent for a limit that has not started counting.
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct Report {
    accounts: Vec<AccountUsage>,
}

#[derive(Default)]
pub(super) struct UsageFeed {
    program: Option<PathBuf>,
    accounts: Vec<AccountUsage>,
    last_run: Option<Instant>,
    is_running: bool,
}

/// What the button of one session shows.
#[derive(Clone, Copy)]
pub struct SessionUsage<'a> {
    pub accounts: &'a [AccountUsage],
    /// The number of the account this session uses, when it is known.
    pub own_account: Option<u8>,
    /// Whether the session can be moved to another of these accounts.
    pub can_switch: bool,
    pub switch_answer: Option<&'a SwitchAnswer>,
}

impl<'a> SessionUsage<'a> {
    pub fn own(&self) -> Option<&'a AccountUsage> {
        self.accounts
            .iter()
            .find(|account| Some(account.number) == self.own_account)
    }
}

fn find_program(config_dir: &Path) -> Option<PathBuf> {
    let program = config_dir.join(PROGRAM_NAME);
    warp_util::path::file_exists_and_is_executable(&program).then_some(program)
}

fn parse_report(json: &[u8]) -> Option<Vec<AccountUsage>> {
    serde_json::from_slice::<Report>(json)
        .ok()
        .map(|report| report.accounts)
}

/// The errors say nothing of what the program printed: it holds account names.
#[cfg(not(target_family = "wasm"))]
async fn run_program(program: PathBuf) -> anyhow::Result<Vec<AccountUsage>> {
    use anyhow::{Context as _, anyhow};
    use warpui::r#async::FutureExt as _;

    let mut command = command::r#async::Command::new(program);
    command.kill_on_drop(true);
    let output = command
        .output()
        .with_timeout(TIMEOUT)
        .await
        .map_err(|_| anyhow!("timed out"))?
        .context("failed to start")?;
    if !output.status.success() {
        return Err(anyhow!("{}", output.status));
    }
    parse_report(&output.stdout).ok_or_else(|| anyhow!("unexpected output"))
}

#[cfg(target_family = "wasm")]
async fn run_program(_program: PathBuf) -> anyhow::Result<Vec<AccountUsage>> {
    anyhow::bail!("not available here")
}

impl CLIAgentSessionsModel {
    /// Keeps the numbers up to date for as long as the app runs, if the program exists now.
    pub(super) fn follow_usage(&mut self, config_dir: &Path, ctx: &mut ModelContext<Self>) {
        self.usage.program = find_program(config_dir);
        if self.usage.program.is_some() {
            self.poll_usage(ctx);
        }
    }

    fn poll_usage(&mut self, ctx: &mut ModelContext<Self>) {
        self.request_usage(ctx);
        ctx.spawn(
            warpui::r#async::Timer::after(POLL_INTERVAL),
            |model, _, ctx| model.poll_usage(ctx),
        );
    }

    /// Asks for new numbers because someone is looking at them.
    pub fn refresh_usage(&mut self, ctx: &mut ModelContext<Self>) {
        let is_recent = self
            .usage
            .last_run
            .is_some_and(|last_run| last_run.elapsed() < MIN_INTERVAL);
        if !is_recent {
            self.request_usage(ctx);
        }
    }

    fn request_usage(&mut self, ctx: &mut ModelContext<Self>) {
        if self.usage.is_running {
            return;
        }
        let Some(program) = self.usage.program.clone() else {
            return;
        };
        self.usage.is_running = true;
        self.usage.last_run = Some(Instant::now());
        ctx.spawn(run_program(program), |model, result, ctx| {
            model.usage.is_running = false;
            match result {
                Ok(accounts) => model.set_usage(accounts, ctx),
                // The numbers from before stay: each account says when it was measured.
                Err(err) => log::warn!("Could not read the accounts' usage: {err:#}"),
            }
        });
    }

    pub(crate) fn set_usage(&mut self, accounts: Vec<AccountUsage>, ctx: &mut ModelContext<Self>) {
        if self.usage.accounts != accounts {
            self.usage.accounts = accounts;
            ctx.notify();
        }
    }

    /// The numbers to show for this terminal: local Claude Code sessions only.
    pub fn session_usage(&self, terminal_view_id: EntityId) -> Option<SessionUsage<'_>> {
        (self.is_local_claude_session(terminal_view_id) && !self.usage.accounts.is_empty()).then(
            || SessionUsage {
                accounts: &self.usage.accounts,
                own_account: self.session_account(terminal_view_id),
                can_switch: self.can_switch_account(terminal_view_id),
                switch_answer: self.switch_answer(terminal_view_id),
            },
        )
    }
}

#[cfg(all(test, unix))]
#[path = "usage_tests.rs"]
mod tests;
