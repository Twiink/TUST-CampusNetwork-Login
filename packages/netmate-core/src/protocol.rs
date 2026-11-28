//! Versioned wire protocol shared by every desktop UI and the background agent.
//!
//! `VERSION` covers both the frame envelope and the meaning of the command
//! payloads. Bump it whenever an old UI could misinterpret a new response.
//! Commands intentionally use a tagged JSON object (`{"op": "...", "args": ...}`)
//! so all four clients can construct requests without generated bindings.

use crate::journal::LogQuery;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current protocol revision. A mismatch is rejected before any command runs.
pub const VERSION: u32 = 1;

/// Hard limit for one frame; protects both sides from unbounded allocation.
pub const MAX_FRAME: usize = 2 * 1024 * 1024;

/// Commands accepted by the agent event loop.
///
/// Read-only commands (`Snapshot`, `Config`, `Logs`) must not start recovery.
/// Commands that change configuration or authentication state are serialized
/// by the loop, while long-running work (scan, logs, update) is moved to a
/// bounded worker so the UI stays responsive.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "args", rename_all = "snake_case")]
pub enum Command {
    /// Read the current snapshot without changing state.
    Snapshot,
    /// Tell the agent the UI process is ready; used by performance tests.
    UiReady { pid: u32 },
    /// Keep the connection open and push snapshots as they change.
    Subscribe,
    /// Read the redacted public configuration.
    Config,
    /// Apply a UI edit; the agent validates the revision and credentials.
    SaveConfig(Value),
    /// Scan nearby WiFi networks.
    Scan,
    /// Associate with one configured WiFi rule.
    Connect { id: String },
    /// Manually authenticate on the current network.
    Login,
    /// Log out and pause automatic authentication.
    Logout,
    /// Restart recovery immediately.
    Retry,
    /// Cancel the current recovery job without quitting the agent.
    StopRecovery,
    /// Read a cursor-paginated log page.
    Logs(LogQuery),
    /// Clear the journal and invalidate existing cursors.
    ClearLogs,
    /// Stream logs matching a query to a private file.
    ExportLogs { query: LogQuery, format: String },
    /// Fetch and verify the signed update index.
    UpdateCheck,
    /// Read download progress and the last error.
    UpdateStatus,
    /// Start downloading the selected release.
    UpdateDownload,
    /// Cancel an in-flight download.
    UpdateCancel,
    /// Verify and hand the downloaded artifact to the installer.
    UpdateInstall,
    /// Focus the window or start the UI process if it is not running.
    OpenUi,
    /// OS network change hint; the agent re-reads the real snapshot.
    NetworkChanged,
    /// Suspend/resume hint from the platform integration.
    SystemSuspend(bool),
    /// The OS watcher is degraded; increase fallback polling while UI is open.
    MonitorDegraded,
    /// Exit the agent after replying to the caller.
    Quit,
}

/// One request frame. `id` is echoed by the agent so clients can correlate a
/// reply, including on a subscription connection carrying many responses.
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    pub id: u64,
    pub command: Command,
}

impl Request {
    pub fn new(command: Command) -> Self {
        Self {
            version: VERSION,
            id: 1,
            command,
        }
    }
}

/// One response frame. Only one of `result` and `error` is present; errors are
/// already redacted by the agent and are safe to display directly.
#[derive(Serialize, Deserialize)]
pub struct Response {
    pub version: u32,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
impl Response {
    pub fn from_result(id: u64, r: anyhow::Result<Value>) -> Self {
        match r {
            Ok(v) => Self {
                version: VERSION,
                id,
                result: Some(v),
                error: None,
            },
            Err(e) => Self {
                version: VERSION,
                id,
                result: None,
                error: Some(crate::journal::redact(&e.to_string())),
            },
        }
    }
}
