//! NetMate 的跨平台核心库。
//!
//! 这里集中放置所有桌面端必须保持一致的能力：持久化配置模型、系统凭据引用、
//! 门户认证、网络恢复状态机、SQLite 日志以及签名更新校验。
//! 平台适配层只负责读取系统网络状态和执行连接，业务判断全部留在本 crate。
//!
//! 边界设计：轻量化 IPC 协议、共享 DTO 与传输层已独立至 [`netmate_ipc`]，
//! UI crate 仅依赖 `netmate-ipc` 与 `netmate-agent` 交换 JSON 帧，从编译期
//! 彻底隔离认证、存储、SQLite、TLS 与凭据代码。本 crate 透出 `ipc` 和
//! `protocol` 以保持后台调用路径简洁。

pub mod auth;
pub mod journal;
pub mod model;
pub mod recovery;
pub mod store;
pub mod update;

pub use netmate_ipc::{ipc, protocol};
