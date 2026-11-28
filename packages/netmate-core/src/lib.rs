//! NetMate 的跨平台核心库。
//!
//! 这里集中放置所有桌面端必须保持一致的能力：版本化 IPC 协议、持久化配置模型、
//! 系统凭据引用、门户认证、网络恢复状态机、SQLite 日志以及签名更新校验。
//! 平台适配层只负责读取系统网络状态和执行连接，业务判断全部留在本 crate。
//!
//! 边界设计：UI crate 只与 `netmate-agent` 交换 JSON DTO，不直接链接认证或
//! 存储代码。这样密码不会进入界面进程，协议也成为四端唯一需要同步的兼容点。
//! 修改命令、快照字段或字段语义时，必须同时检查所有客户端并评估是否需要
//! 提升协议版本。
//!
//! 模块导航：
//! - [`protocol`]：命令枚举以及请求/响应信封；
//! - [`model`]：可序列化的配置、网络快照和运行时状态；
//! - [`store`]：配置落盘、原子写入和系统钥匙串引用解析；
//! - [`auth`]：校园门户登录、注销和互联网连通性探测；
//! - [`recovery`]：选择 WiFi、安排认证轮次和处理冷却/重试；
//! - [`journal`]：有容量上限、已脱敏、游标分页的日志；
//! - [`update`]：验证签名更新元数据和下载产物；
//! - [`ipc`]：Unix socket / Windows 命名管道上的长度前缀 JSON 帧。

pub mod auth;
pub mod ipc;
pub mod journal;
pub mod model;
pub mod protocol;
pub mod recovery;
pub mod store;
pub mod update;
