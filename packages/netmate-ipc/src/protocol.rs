//! 桌面 UI 与后台代理共用的版本化通信协议。
//!
//! `VERSION` 同时约束帧信封和命令参数语义。只要旧版 UI 可能误解新版响应，
//! 就必须提升版本，而不能依赖字段缺失或 `null` 做隐式兼容。
//!
//! 命令使用带标签的 JSON 对象（`{"op": "...", "args": ...}`），四端客户端
//! 无需生成代码即可构造请求；代价是字段名和枚举值一旦发布就属于协议的一部分。

use crate::{dto::LogQuery, redact::redact};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 当前协议版本。请求版本不一致时，后台会在执行命令前直接拒绝。
pub const VERSION: u32 = 1;

/// 单帧硬上限（2 MiB）。读取长度后、分配缓冲区前就会检查，防止恶意帧撑爆内存。
pub const MAX_FRAME: usize = 2 * 1024 * 1024;

/// 自动认证已暂停，但没有收到门户注销成功的确认。
pub const LOGOUT_INCOMPLETE: &str = "LOGOUT_INCOMPLETE";

/// 带有可供客户端处理的错误码，显示给用户的消息仍沿用 IPC 脱敏流程。
#[derive(Debug)]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandError {}

/// 后台代理支持的命令。
///
/// 只读命令（`Snapshot`、`Config`、`Logs`）不得触发恢复轮次；修改配置或认证
/// 状态的命令由主循环串行处理，扫描、日志和更新等耗时操作则移到有并发上限的
/// 工作线程，避免阻塞 UI 请求。
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "args", rename_all = "snake_case")]
pub enum Command {
    /// 读取当前快照，不改变任何状态。
    Snapshot,
    /// 通知后台“界面已经就绪”；性能脚本用它记录首帧时间。
    UiReady { pid: u32 },
    /// 保持长连接，状态变化时由后台持续推送快照。
    Subscribe,
    /// 读取已移除密码字段的公开配置。
    Config,
    /// 应用界面提交的配置草稿；后台负责校验版本、密码操作和字段合法性。
    SaveConfig(Value),
    /// 扫描附近 WiFi；同一时间只允许一个扫描任务。
    Scan,
    /// 按指定规则关联 WiFi，不一定会立即触发门户认证。
    Connect { id: String },
    /// 在当前网络立即执行一次手动认证，并解除“暂停认证”状态。
    Login,
    /// 注销当前门户会话，并暂停后续自动认证。
    Logout,
    /// 立即重新开始一轮恢复，不受冷却时间限制。
    Retry,
    /// 停止正在执行的恢复任务，但保留后台进程和托盘。
    StopRecovery,
    /// 按游标读取一页日志。
    Logs(LogQuery),
    /// 清空日志并递增 generation，使旧游标立即失效。
    ClearLogs,
    /// 按查询条件逐页导出日志到私有文件，避免一次性载入全部历史。
    ExportLogs { query: LogQuery, format: String },
    /// 拉取更新索引并用编译期公钥验证签名。
    UpdateCheck,
    /// 读取下载进度、状态和最近一次错误。
    UpdateStatus,
    /// 开始下载已验证的更新产物。
    UpdateDownload,
    /// 取消下载并删除 `.partial` 临时文件。
    UpdateCancel,
    /// 再次校验文件长度/摘要后交给平台安装器。
    UpdateInstall,
    /// 聚焦已有窗口；界面未运行时拉起新的 UI 进程。
    OpenUi,
    /// 平台网络变化提示；后台收到后必须重新读取系统真实快照。
    NetworkChanged,
    /// 系统休眠/唤醒提示；休眠时取消当前恢复任务。
    SystemSuspend(bool),
    /// 系统事件监听不可用；界面可见时提高兜底轮询频率。
    MonitorDegraded,
    /// 回复调用方后完整退出后台。
    Quit,
}

/// 一次请求的完整信封。
///
/// `id` 会原样出现在响应中，用于把异步回复和请求配对；订阅连接会连续收到
/// 多个响应，因此不能只依赖“下一条消息就是上一条的回复”。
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

/// 一次响应的完整信封。
///
/// `result` 和 `error` 最多出现一个。错误文本在后台生成时已经脱敏，
/// UI 可以安全地直接展示给用户，但不应把它当作可编程的错误码使用。
#[derive(Serialize, Deserialize)]
pub struct Response {
    pub version: u32,
    pub id: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_result",
        skip_serializing_if = "Option::is_none"
    )]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

fn deserialize_result<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // 结果缺失由 default 处理。显式 null 表示命令成功，但没有可返回的值。
    Value::deserialize(deserializer).map(Some)
}

impl Response {
    pub fn from_result(id: u64, r: anyhow::Result<Value>) -> Self {
        match r {
            Ok(v) => Self {
                version: VERSION,
                id,
                result: Some(v),
                error: None,
                error_code: None,
            },
            Err(e) => Self {
                version: VERSION,
                id,
                result: None,
                error: Some(redact(&e.to_string())),
                error_code: e.downcast_ref::<CommandError>().map(|e| e.code.clone()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn response_distinguishes_a_null_result_from_a_missing_result() {
        let serialized = serde_json::to_value(Response::from_result(1, Ok(Value::Null))).unwrap();
        assert_eq!(
            serialized,
            json!({"version": VERSION, "id": 1, "result": null})
        );
        let response: Response = serde_json::from_value(serialized).unwrap();
        assert_eq!(response.result, Some(Value::Null));

        let legacy: Response = serde_json::from_value(json!({
            "version": VERSION, "id": 1, "error": "后台操作失败"
        }))
        .unwrap();
        assert!(legacy.result.is_none());
        assert!(legacy.error_code.is_none());
    }
}
