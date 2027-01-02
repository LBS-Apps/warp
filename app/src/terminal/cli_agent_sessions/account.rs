//! Which signed-in account a Claude Code session uses, for people who run several side by side.
//!
//! Accounts are plain numbers (1, 2, 3, …). A session has an account of its own when it was started
//! through a command whose program lives in a folder named `account<N>`, usually behind an alias:
//! `alias claude2='/path/to/account2/claude'`. Every other session uses the login they all share,
//! and which number that is comes from a one-line file, `claude_account` in Warp's config folder.
//! Whatever switches the shared login keeps that file up to date. Without the file, and without
//! such a command, no session has a number and nothing is drawn.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smol_str::SmolStr;
use warpui::{EntityId, ModelContext};

use super::{CLIAgentSessionsModel, CLIAgentSessionsModelEvent};
use crate::terminal::CLIAgent;

const SHARED_ACCOUNT_FILE_NAME: &str = "claude_account";
const SHARED_ACCOUNT_POLL_INTERVAL: Duration = Duration::from_secs(3);

/// The account of each session that has one of its own, and the account the rest share.
#[derive(Default)]
pub(super) struct SessionAccounts {
    own: HashMap<EntityId, u8>,
    shared: Option<u8>,
}

/// The account a command starts its session on, or `None` when it uses the shared login.
pub(crate) fn account_from_command(
    command: &str,
    aliases: Option<&HashMap<SmolStr, String>>,
) -> Option<u8> {
    let first_word = command.split_whitespace().next()?;
    let program = aliases
        .and_then(|aliases| aliases.get(first_word))
        .and_then(|value| value.split_whitespace().next())
        .unwrap_or(first_word)
        .trim_matches(['\'', '"']);
    let folder = Path::new(program).parent()?.file_name()?.to_str()?;
    parse_account(folder.strip_prefix("account")?)
}

pub(super) fn parse_account(text: &str) -> Option<u8> {
    text.trim().parse().ok().filter(|account| *account > 0)
}

fn shared_account_file() -> PathBuf {
    warp_core::paths::data_dir().join(SHARED_ACCOUNT_FILE_NAME)
}

fn read_shared_account(file: &Path) -> Option<u8> {
    parse_account(&std::fs::read_to_string(file).ok()?)
}

impl CLIAgentSessionsModel {
    /// A model that follows the shared login's account, and the usage of all accounts, for as long
    /// as the app runs.
    pub fn new_following_shared_account(ctx: &mut ModelContext<Self>) -> Self {
        let mut model = Self::new();
        model.accounts.shared = read_shared_account(&shared_account_file());
        Self::poll_shared_account(ctx);
        model.follow_usage(&warp_core::paths::data_dir(), ctx);
        model.find_switch_program(&warp_core::paths::data_dir());
        model
    }

    fn poll_shared_account(ctx: &mut ModelContext<Self>) {
        ctx.spawn(
            async move {
                warpui::r#async::Timer::after(SHARED_ACCOUNT_POLL_INTERVAL).await;
                read_shared_account(&shared_account_file())
            },
            |model, shared, ctx| {
                model.set_shared_account(shared, ctx);
                Self::poll_shared_account(ctx);
            },
        );
    }

    pub(super) fn set_shared_account(&mut self, shared: Option<u8>, ctx: &mut ModelContext<Self>) {
        if self.accounts.shared == shared {
            return;
        }
        self.accounts.shared = shared;
        for (terminal_view_id, session) in &self.sessions {
            ctx.emit(CLIAgentSessionsModelEvent::SessionUpdated {
                terminal_view_id: *terminal_view_id,
                agent: session.agent,
            });
        }
    }

    /// Records the account a new session was started on. Call it before `set_session`, which
    /// redraws. A session asked to use the account that is the shared login right now simply uses
    /// the shared login (two live copies of one login would sign each other out), so it follows it.
    pub fn set_session_account(&mut self, terminal_view_id: EntityId, account: Option<u8>) {
        match account.filter(|account| self.accounts.shared != Some(*account)) {
            Some(account) => self.accounts.own.insert(terminal_view_id, account),
            None => self.accounts.own.remove(&terminal_view_id),
        };
    }

    pub(super) fn forget_session_account(&mut self, terminal_view_id: EntityId) {
        self.accounts.own.remove(&terminal_view_id);
    }

    /// Whether the accounts of this machine have anything to do with this terminal.
    pub(super) fn is_local_claude_session(&self, terminal_view_id: EntityId) -> bool {
        self.session(terminal_view_id)
            .is_some_and(|session| session.agent == CLIAgent::Claude && !session.is_remote())
    }

    /// The account number to show for this terminal: local Claude Code sessions only.
    pub fn session_account(&self, terminal_view_id: EntityId) -> Option<u8> {
        if !self.is_local_claude_session(terminal_view_id) {
            return None;
        }
        self.accounts
            .own
            .get(&terminal_view_id)
            .copied()
            .or(self.accounts.shared)
    }
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
