//! 可序列化的配置模型与运行时状态。
//!
//! 同一个配置存在两种刻意的表示：
//! - 落盘的 [`Config`]：密码字段只保存 `keyring:<key>` 引用；
//! - 对 UI 暴露的 [`Config::public`]：密码字段被完全移除，只保留 `hasPassword`。
//!
//! [`Network::key`] 是网络身份，由 SSID、BSSID、安全类型和 IPv4 共同组成。
//! 只要其中一项变化，之前保存的认证状态和 PortalPool 就必须失效。不能只比较
//! SSID：同名 AP 可能属于不同网络，或者需要不同的门户会话。

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// 当前 Unix 毫秒时间戳。系统时间回拨或不可用时退回 0，避免 `unwrap` 崩溃。
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 一个校园门户账号。
///
/// `server_url` 只保存门户源地址（例如 `http://10.10.102.50:801`），不能是
/// 带用户名、密码、查询参数或 fragment 的完整登录 URL；这些限制由
/// [`Config::validate`] 统一检查。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    /// 稳定 ID，被 WiFi 规则和“当前账号”引用；修改 ID 会断开关联关系。
    pub id: String,
    /// 展示名称，可以为空；实际认证使用的是 `username`。
    pub name: String,
    /// 门户登录名。运营商后缀（如 `@cmcc`）在构造登录 URL 时才追加。
    pub username: String,
    pub password: String,
    /// 运营商：`campus`、`cmcc`、`cucc` 或 `ctcc`。
    pub isp: String,
    /// 门户源地址，例如 `http://10.10.102.50:801`。
    pub server_url: String,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            username: String::new(),
            password: String::new(),
            isp: "campus".into(),
            server_url: "http://10.10.102.50:801".into(),
        }
    }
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

/// 用户可调整的运行时策略。
///
/// 时间统一以秒或分钟存储，而不是 `Duration` 或平台时间类型，保证 JSON 在
/// 四端和旧客户端之间稳定兼容；真正需要绝对时间时再换算成 Unix 毫秒。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// 登录/开机时注册并启动后台代理。
    pub auto_launch: bool,
    /// 是否启用周期性互联网探测。关闭后仍可由系统网络事件、手动重试和
    /// WorkManager 兜底触发恢复，但不会按心跳定时检查。
    pub enable_heartbeat: bool,
    /// 心跳周期（秒），合法范围 5..=300。
    pub heartbeat_interval_seconds: u64,
    /// 连续多少次探测失败后才启动自动恢复，避免一次 DNS 抖动就切换 WiFi。
    pub heartbeat_failure_threshold: u32,
    /// 是否允许运行期间自动切换/重连 WiFi。
    pub auto_reconnect: bool,
    /// “注销并暂停认证”会置为 true；用户手动登录时清除。
    pub auto_auth_paused: bool,
    /// 一轮恢复中，每个候选 WiFi 的最大尝试次数。
    pub wifi_reconnect_retries: u32,
    /// 所有候选失败后，自动恢复进入冷却期的分钟数；实际最少 5 秒。
    pub wifi_reconnect_cooldown_minutes: u64,
    /// 启动时是否允许选择当前未连接的 WiFi。
    pub startup_auto_connect: bool,
    /// 启动时保留可用中的当前 WiFi，不为了更高优先级规则而主动切换。
    pub keep_current_connection: bool,
    /// 是否在后台定期检查签名更新索引。
    pub auto_update: bool,
    /// 按事件类型分别控制通知。
    pub notification_settings: NotificationSettings,
}

/// 按事件类型划分的通知开关；默认全部开启，避免用户错过断网和恢复失败。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationSettings {
    /// WiFi 关联断开时通知。
    pub wifi_disconnected: bool,
    /// 恢复轮次重新达到在线状态时通知。
    pub reconnect_success: bool,
    /// 所有候选都失败并进入冷却期时通知。
    pub reconnect_failed: bool,
    /// 之前认证过的网络重新恢复时通知。
    pub auth_recovered: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            wifi_disconnected: true,
            reconnect_success: true,
            reconnect_failed: true,
            auth_recovered: true,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_launch: false,
            enable_heartbeat: true,
            heartbeat_interval_seconds: 30,
            heartbeat_failure_threshold: 3,
            auto_reconnect: true,
            auto_auth_paused: false,
            wifi_reconnect_retries: 3,
            wifi_reconnect_cooldown_minutes: 5,
            startup_auto_connect: false,
            keep_current_connection: true,
            auto_update: true,
            notification_settings: NotificationSettings::default(),
        }
    }
}

/// 落盘的完整配置。
///
/// `revision` 实现乐观并发控制：每次编辑必须携带所基于的版本号，保存成功后
/// 版本号加一。若另一个窗口已经保存过，基于旧版本构造的编辑会被拒绝，
/// 而不是静默覆盖他人的修改。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub schema: u32,
    pub revision: u64,
    pub accounts: Vec<Account>,
    pub current_account_id: Option<String>,
    pub wifi_rules: Vec<WifiRule>,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema: 1,
            revision: 0,
            accounts: vec![],
            current_account_id: None,
            wifi_rules: vec![],
            settings: Settings::default(),
        }
    }
}

impl Config {
    /// 在写入磁盘前校验数量上限、字段长度和交叉引用。
    ///
    /// 这里故意比 `serde` 默认反序列化更严格：未知运营商、URL 内嵌凭据、
    /// 重复 ID、悬空的账号关联和非法心跳范围都会在这里被拒绝。把约束集中
    /// 在入口处，恢复状态机就不必在每条路径上重复做防御性判断。
    pub fn validate(&self) -> Result<()> {
        if self.schema != 1 || self.accounts.len() > 100 || self.wifi_rules.len() > 100 {
            bail!("配置版本或数量无效")
        }
        let mut ids = std::collections::HashSet::new();
        for a in &self.accounts {
            if a.id.is_empty()
                || a.id.len() > 128
                || !ids.insert(&a.id)
                || a.username.is_empty()
                || a.username.len() > 256
                || a.name.len() > 128
                || a.server_url.len() > 2048
                || a.password.len() > 2048
                || !["campus", "cmcc", "cucc", "ctcc"].contains(&a.isp.as_str())
            {
                bail!("账号配置无效")
            }
            let url = url::Url::parse(&a.server_url)?;
            if !["http", "https"].contains(&url.scheme())
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                bail!("认证服务器地址无效")
            }
        }
        if self
            .current_account_id
            .as_ref()
            .is_some_and(|id| !ids.contains(id))
        {
            bail!("当前账号不存在")
        }
        let mut wifi_ids = std::collections::HashSet::new();
        for w in &self.wifi_rules {
            if w.id.is_empty()
                || w.id.len() > 128
                || !wifi_ids.insert(&w.id)
                || w.ssid.is_empty()
                || w.ssid.len() > 32
                || w.priority == 0
                || w.priority > 99
                || w.password.len() > 256
                || w.linked_account_ids.iter().any(|id| !ids.contains(id))
            {
                bail!("WiFi 配置无效")
            }
        }
        let s = &self.settings;
        if !(5..=300).contains(&s.heartbeat_interval_seconds)
            || !(1..=10).contains(&s.wifi_reconnect_retries)
            || !(1..=10).contains(&s.heartbeat_failure_threshold)
            || s.wifi_reconnect_cooldown_minutes > 1440
        {
            bail!("检测与恢复参数无效")
        }
        Ok(())
    }

    /// 生成可以安全发送给 UI 的 JSON 视图。
    ///
    /// 密码字段被移除，替换为布尔值 `hasPassword`。界面因此可以显示
    /// “保留原密码”，但任何渲染层都拿不到真实密码。
    pub fn public(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).expect("config serializes");
        for field in ["accounts", "wifiRules"] {
            for item in value[field].as_array_mut().expect("array") {
                let has = !item["password"].as_str().unwrap_or("").is_empty();
                item.as_object_mut().unwrap().remove("password");
                item["hasPassword"] = has.into();
            }
        }
        value
    }

    /// 应用界面提交的编辑，并显式处理密码操作。
    ///
    /// `passwordEdit.action` 只能是 `keep`、`replace` 或 `clear`。为兼容旧
    /// 界面，缺少该字段时按 `keep` 处理；但未知动作必须报错，不能悄悄按空
    /// 密码处理，否则一次升级就可能清掉用户凭据。
    pub fn edit(&self, mut value: serde_json::Value) -> Result<Self> {
        for field in ["accounts", "wifiRules"] {
            let entries = value[field]
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("配置列表无效"))?;
            for entry in entries {
                let id = entry["id"].as_str().unwrap_or("");
                let previous = if field == "accounts" {
                    self.accounts
                        .iter()
                        .find(|a| a.id == id)
                        .map(|a| a.password.as_str())
                } else {
                    self.wifi_rules
                        .iter()
                        .find(|w| w.id == id)
                        .map(|w| w.password.as_str())
                };
                let password = match entry.get("passwordEdit") {
                    None => previous.unwrap_or("").to_string(),
                    Some(edit) => match edit["action"].as_str() {
                        Some("keep") => previous.unwrap_or("").to_string(),
                        Some("clear") => String::new(),
                        Some("replace") => edit["value"]
                            .as_str()
                            .ok_or_else(|| anyhow::anyhow!("密码值无效"))?
                            .to_string(),
                        _ => bail!("密码操作无效"),
                    },
                };
                entry["password"] = password.into();
            }
        }
        let mut next: Self = serde_json::from_value(value)?;
        if next.revision != self.revision {
            bail!("配置已变化，请刷新后重试")
        }
        next.revision += 1;
        next.validate()?;
        Ok(next)
    }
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
    /// WiFi 接口获得的 IPv4 地址；未完成 DHCP 时为空。
    pub ipv4: Option<String>,
    /// WiFi 接口的 IPv6 地址；平台未提供时为空。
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
    ///
    /// 用来区分“从未连上过”和“连上后又掉了”；两者对通知和重试策略不同。
    pub has_connected: bool,
    /// 当前网络是否按规则需要门户认证。
    pub requires_auth: bool,
    /// 当前网络身份是否已被视为可用：可能刚登录成功，也可能本来就已在线。
    pub authenticated: bool,
    /// 用户是否主动暂停了自动认证。
    pub paused: bool,
    /// 状态机阶段，取值包括 checking/offline/awaiting-address/connecting/
    /// authenticating/verifying/online/cooldown/failed/paused/suspended/
    /// cancelled/network-changed/exiting。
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
