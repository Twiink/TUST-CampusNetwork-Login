//! NetMate 桌面界面与后台代理共享的轻量化 IPC 契约层。
//!
//! 本 crate 故意不包含认证、网络请求、SQLite、系统凭据或平台 WiFi 探测依赖，
//! 使 `netmate-ui` 仅通过版本化 JSON 帧与 `netmate-agent` 交互，在编译期强制
//! 落地 UI 与核心业务/凭据之间的安全隔离边界。

pub mod dto;
pub mod ipc;
pub mod paths;
pub mod protocol;
pub mod redact;

pub use dto::{
    Failure, LogQuery, Network, Notification, Snapshot, WifiRule, now, security, security_matches,
};
pub use paths::{atomic_write, data_dir, private_dir};
pub use protocol::{Command, MAX_FRAME, Request, Response, VERSION};
pub use redact::redact;
