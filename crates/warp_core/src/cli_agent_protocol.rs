use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;

/// Sentinel title that identifies structured CLI-agent events sent via OSC 777.
pub const CLI_AGENT_NOTIFICATION_SENTINEL: &str = "warp://cli-agent";

/// Sentinel title of the OSC 777 signal that says what an agent that stops waits for: the
/// body is `1` for its user, `2` for work it left running that will wake it, and `0` for
/// nothing.
pub const AGENT_WAITING_SENTINEL: &str = "warp://agent-waiting";

/// Environment variable set to `1` in terminals that understand [`AGENT_WAITING_SENTINEL`].
/// Anywhere else the signal would show up as a notification.
pub const WARP_AGENT_WAITING_ENV: &str = "WARP_AGENT_WAITING";

/// Sentinel title of the OSC 777 signal that says which of the user's accounts the agent in this
/// terminal goes on with: the body is the account's number, `0` for the login that sessions share.
pub const AGENT_ACCOUNT_SENTINEL: &str = "warp://agent-account";

/// Environment variable set to `1` in terminals that understand [`AGENT_ACCOUNT_SENTINEL`].
pub const WARP_AGENT_ACCOUNT_ENV: &str = "WARP_AGENT_ACCOUNT";

/// Schema version emitted by the current CLI-agent notification protocol.
pub const CLI_AGENT_PROTOCOL_VERSION: u32 = 1;

/// Environment variable that advertises the host's CLI-agent protocol version.
pub const WARP_CLI_AGENT_PROTOCOL_VERSION_ENV: &str = "WARP_CLI_AGENT_PROTOCOL_VERSION";

/// Environment variable that identifies the hosting Warp client version.
pub const WARP_CLIENT_VERSION_ENV: &str = "WARP_CLIENT_VERSION";

/// Wire representation of a structured CLI-agent notification.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CLIAgentNotification {
    pub v: Option<u32>,
    pub agent: Option<String>,
    pub event: String,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub query: Option<String>,
    pub response: Option<String>,
    pub transcript_path: Option<String>,
    pub summary: Option<String>,
    pub tool_name: Option<String>,
    pub tool_input: Option<serde_json::Value>,
    pub plugin_version: Option<String>,
    pub error_type: Option<String>,
    /// Background tasks (shell, subagent, monitor, ...) still running when the agent stopped.
    pub background_task_count: Option<u32>,
    /// Session-scoped scheduled wakeups (cron, loop) pending when the agent stopped.
    pub session_cron_count: Option<u32>,
}

impl CLIAgentNotification {
    pub fn new(agent: impl Into<String>, event: impl Into<String>) -> Self {
        Self {
            v: Some(CLI_AGENT_PROTOCOL_VERSION),
            agent: Some(agent.into()),
            event: event.into(),
            session_id: None,
            cwd: None,
            project: None,
            query: None,
            response: None,
            transcript_path: None,
            summary: None,
            tool_name: None,
            tool_input: None,
            plugin_version: None,
            error_type: None,
            background_task_count: None,
            session_cron_count: None,
        }
    }
}
