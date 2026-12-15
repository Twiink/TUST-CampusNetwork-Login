//! 桌面 UI 与后台代理共享的可序列化 DTO 与纯辅助函数。

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// 当前 Unix 毫秒时间戳。系统时间回拨或不可用时退回 0，避免 `unwrap` 崩溃。
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 一条 WiFi 匹配规则。
///
/// `priority` 是用户可见的顺序：1 最优，99 最差。`security` 和 `bssid` 是
/// 可选的精确条件；填写后会比只有 SSID 的规则更具体，并在同一 SSID 的候选
/// 规则中优先命中。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WifiRule {
    /// 稳定 ID，用于手动连接、编辑引用和界面草稿。
    pub id: String,
    /// WiFi 名称，必填，最长 32 字节。
    pub ssid: String,
    pub password: String,
    /// 可选的安全类型条件；比较前会先做规范化。
    pub security: Option<String>,
    /// 可选的 AP MAC 条件；同名 WiFi 分布在多个 AP 时用它区分。
    pub bssid: Option<String>,
    /// 用户可见的优先级：1 最优，99 最差，0 非法。
    pub priority: u8,
    /// 是否允许恢复流程自动选择这条规则。
    pub auto_connect: bool,
    /// 关联成功后是否还需要登录校园门户。
    pub requires_auth: bool,
    /// 按用户排列顺序尝试的关联账号；为空时回退到当前账号。
    pub linked_account_ids: Vec<String>,
}

/// 某一时刻从操作系统读取到的网络状态。
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Network {
    /// 系统无线开关或 NetworkManager 报告 WiFi 已关闭时为 false。
    pub enabled: bool,
    /// 当前关联的 SSID；未连接或权限不足时为空。
    pub ssid: Option<String>,
    /// 接入点 MAC，用来区分同名但不同 AP 的网络。
    pub bssid: Option<String>,
    /// 操作系统返回的原始安全类型，比较前由 [`security`] 归一化。
    pub security: Option<String>,
    /// WiFi 或有线接口获得的 IPv4 地址；未完成 DHCP 时为空。
    pub ipv4: Option<String>,
    /// WiFi 或有线接口的 IPv6 地址；平台未提供时为空。
    pub ipv6: Option<String>,
    /// 信号强度，单位 dBm。
    pub rssi: Option<i32>,
    /// 中心频率，单位 MHz。
    pub frequency: Option<i32>,
    /// 由频率换算出的信道号。
    pub channel: Option<i32>,
    /// 当前协商速率，单位 Mbps。
    pub link_speed: Option<i32>,
}

impl Network {
    /// 一次关联的稳定身份。
    ///
    /// 设备漫游到另一个 BSSID、切换安全类型或重新获取 IPv4 后，该 key 会变化；
    /// 恢复流程据此取消旧门户请求，避免把旧网络的结果写到新网络上。
    pub fn key(&self) -> String {
        serde_json::to_string(&(&self.ssid, &self.bssid, &self.security, &self.ipv4)).unwrap()
    }

    /// 已获得可用 IPv4 地址即认为已连接（同时涵盖 WiFi 与有线网络）；
    /// WiFi 仅关联但尚未完成 DHCP 时 `ipv4` 为 `None`，仍判定为未就绪。
    pub fn connected(&self) -> bool {
        self.ipv4.is_some()
    }

    /// 是否为无 SSID 的有线（或定位未授权降级后的路由）IPv4 连接。
    pub fn is_wired(&self) -> bool {
        self.ssid.is_none() && self.ipv4.is_some()
    }

    /// 判断当前快照是否匹配一条规则。
    ///
    /// SSID 必须完全相同；BSSID 比较忽略大小写；安全类型先由
    /// [`security_matches`] 归一化，因此 `WPA2-PSK` 和 `wpa2` 可以匹配。
    /// 空 SSID 规则仅用于匹配无 SSID 的有线连接。
    pub fn matches(&self, w: &WifiRule) -> bool {
        if w.ssid.is_empty() {
            return self.is_wired();
        }
        self.ssid.as_ref() == Some(&w.ssid)
            && w.bssid.as_ref().is_none_or(|b| {
                self.bssid
                    .as_ref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(b))
            })
            && w.security.as_ref().is_none_or(|s| {
                self.security
                    .as_ref()
                    .is_some_and(|n| security_matches(s, n))
            })
    }
}

/// 把各平台五花八门的安全类型字符串归一化成少量可比较值。
///
/// 例如 `WPA2-PSK`、`wpa2_psk` 和 `WPA2 Personal` 都会变成 `wpa2`；
/// WPA2/WPA3 过渡网络会变成 `wpa2wpa3`，既能匹配纯 WPA2，也能匹配纯 WPA3。
/// 未知或截断的企业级套件不会被降级成 WPA2，避免错误关联到不兼容的网络。
pub fn security(s: &str) -> String {
    let s = s.to_ascii_lowercase().replace(['-', '_', ' '], "");
    if s.contains("eap") || s.contains("enterprise") {
        "enterprise".into()
    } else if s.contains("sae") || s.contains("wpa3") {
        if s.contains("wpa2") || s.contains("psk") {
            "wpa2wpa3".into()
        } else {
            "wpa3".into()
        }
    } else if s.contains("wpa2") || s.contains("psk") {
        "wpa2".into()
    } else if s.contains("wpa") {
        "wpa".into()
    } else if s.contains("wep") {
        "wep".into()
    } else {
        "open".into()
    }
}

/// 归一化后比较安全类型；WPA2/WPA3 过渡规则可以匹配任一纯模式。
pub fn security_matches(expected: &str, actual: &str) -> bool {
    let expected = security(expected);
    let actual = security(actual);
    expected == actual || (expected == "wpa2wpa3" && (actual == "wpa2" || actual == "wpa3"))
}

/// 稳定的游标分页查询。
///
/// `level`/`source`/`keyword` 为空表示不筛选；`limit` 由日志库限制在
/// 1..=200，传 0 时使用默认的 200 条。
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct LogQuery {
    pub cursor: Option<String>,
    pub limit: u32,
    pub level: String,
    pub source: String,
    pub keyword: String,
    pub start_time: Option<u64>,
    pub end_time: Option<u64>,
}

/// 推送给所有订阅界面的完整运行时快照。
///
/// `sequence` 每次发布递增，界面可据此丢弃乱序或过期的快照。
/// `nextHeartbeatAt`/`nextRetryAt` 使用绝对 Unix 毫秒，界面本地计算倒计时，
/// 不需要后台每秒通过 IPC 推送一次。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Snapshot {
    /// 生成该状态时使用的配置版本。
    pub revision: u64,
    /// 状态机最近一次读取到的系统网络快照。
    pub network: Network,
    /// 最近一次互联网探测结果；认证成功但探测失败时仍为 false。
    pub internet_reachable: bool,
    /// 当前进程内是否成功关联过任一 WiFi。
    pub has_connected: bool,
    /// 当前网络是否按规则需要门户认证。
    pub requires_auth: bool,
    /// 当前网络身份是否已被视为可用：可能刚登录成功，也可能本来就已在线。
    pub authenticated: bool,
    /// 用户是否主动暂停了自动认证。
    pub paused: bool,
    /// 状态机阶段。
    pub phase: String,
    /// 当前正在尝试的 WiFi 规则 ID；没有目标时为空。
    pub target_id: Option<String>,
    /// 当前候选 WiFi 的第几次尝试，从 1 开始。
    pub attempt: u32,
    /// 当前候选 WiFi 配置的最大尝试次数。
    pub max_attempts: u32,
    /// 本轮失败候选及失败原因，供界面展示失败清单。
    pub failures: Vec<Failure>,
    /// 可直接展示给用户的状态文本；发布前已经过脱敏。
    pub message: String,
    /// 下一次心跳的绝对 Unix 毫秒时间，供界面本地倒计时。
    pub next_heartbeat_at: Option<u64>,
    /// 下一次自动重试的绝对 Unix 毫秒时间；无冷却时为空。
    pub next_retry_at: Option<u64>,
    /// 平台事件监听失败或不可用；界面可见时会提高兜底轮询频率。
    pub monitor_degraded: bool,
    /// 单调递增的发布序号，客户端用它丢弃迟到或乱序的旧快照。
    pub sequence: u64,
    /// 日志 generation/revision；变化时界面才重新拉取日志。
    pub log_revision: u64,
    /// 最新一条通知；界面按 `id` 保证只展示一次。
    pub notification: Option<Notification>,
}

/// 最近一轮恢复中失败的一个候选网络。
#[derive(Clone, Serialize, Deserialize)]
pub struct Failure {
    pub id: String,
    pub ssid: String,
    pub reason: String,
}

/// 后台产生的一条通知；界面依据 `id` 去重，避免重复弹窗。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: u64,
    pub title: String,
    pub message: String,
}
