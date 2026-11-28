//! Serializable configuration and runtime state.
//!
//! Two representations intentionally exist:
//! - persisted [`Config`], where credential fields contain keyring references;
//! - public JSON from [`Config::public`], where credential fields are removed.
//!
//! [`Network::key`] is the identity used to invalidate authentication when the
//! SSID, BSSID, security type or IPv4 address changes. Do not replace it with
//! SSID alone: two access points with the same name can belong to different
//! networks or require different portal sessions.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, with a zero fallback for a backwards clock.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// A portal account. `server_url` is the portal origin, not the full login URL.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    /// Stable identifier referenced by WiFi rules and the current account.
    pub id: String,
    /// Display label; may be empty.
    pub name: String,
    /// Portal username before the ISP suffix is appended.
    pub username: String,
    pub password: String,
    /// One of campus/cmcc/cucc/ctcc.
    pub isp: String,
    /// Portal origin, e.g. `http://10.10.102.50:801`.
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

/// A WiFi matching rule.
///
/// `priority` is user-facing (1 is best, 99 is worst). `security` and `bssid`
/// are optional refinements; when present they make the rule more specific than
/// a same-SSID rule and win during candidate selection.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WifiRule {
    /// Stable identifier used by manual connect and UI drafts.
    pub id: String,
    /// SSID; required.
    pub ssid: String,
    pub password: String,
    /// Optional normalized security requirement.
    pub security: Option<String>,
    /// Optional BSSID requirement.
    pub bssid: Option<String>,
    /// User-facing order, 1 (best) through 99 (worst).
    pub priority: u8,
    /// Whether recovery may select this rule automatically.
    pub auto_connect: bool,
    /// Whether a successful association also needs portal login.
    pub requires_auth: bool,
    /// Accounts tried in this exact order; empty means current account.
    pub linked_account_ids: Vec<String>,
}

/// User-controlled runtime policy. Durations are stored in seconds to keep the
/// JSON stable across platforms and older clients.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Register the background agent at login/boot.
    pub auto_launch: bool,
    /// Enables the periodic connectivity check; disabling it leaves recovery
    /// to platform events and manual actions.
    pub enable_heartbeat: bool,
    /// Heartbeat period in seconds (validated to 5..=300).
    pub heartbeat_interval_seconds: u64,
    /// Consecutive failed probes required before automatic recovery starts.
    pub heartbeat_failure_threshold: u32,
    /// Allows automatic WiFi switching/reconnection at runtime.
    pub auto_reconnect: bool,
    /// Set by “logout and pause”; manual login clears it.
    pub auto_auth_paused: bool,
    /// Attempts per candidate WiFi in one recovery round.
    pub wifi_reconnect_retries: u32,
    /// Delay before the next automatic round after all candidates fail.
    pub wifi_reconnect_cooldown_minutes: u64,
    /// Allows selecting a non-current WiFi during startup.
    pub startup_auto_connect: bool,
    /// Keeps a working current WiFi instead of switching to a higher-priority
    /// alternative at startup.
    pub keep_current_connection: bool,
    /// Checks the signed update index in the background.
    pub auto_update: bool,
    /// Per-event notification toggles.
    pub notification_settings: NotificationSettings,
}

/// Per-event notification switches; defaults are intentionally all enabled.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationSettings {
    /// WiFi association was lost.
    pub wifi_disconnected: bool,
    /// A recovery round reached the online state.
    pub reconnect_success: bool,
    /// All candidates failed and a cooldown began.
    pub reconnect_failed: bool,
    /// A previously authenticated network was recovered.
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

/// Persisted configuration.
///
/// `revision` implements optimistic concurrency: every edit must carry the
/// revision it was based on, and the store increments it. An edit built from a
/// stale revision is rejected rather than silently overwriting another window.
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
    /// Validates limits and cross-references before anything reaches disk.
    ///
    /// This is deliberately stricter than `serde` defaults: unknown ISP values,
    /// credentials embedded in URLs, duplicate IDs and dangling account links
    /// are all rejected here, which keeps the recovery engine free of defensive
    /// checks later.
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

    /// Returns a JSON view safe to send to a UI.
    ///
    /// Credential fields are removed and replaced by `hasPassword`, so a renderer
    /// can show “keep existing credential” without ever receiving the secret.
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

    /// Applies a UI edit using explicit credential operations.
    ///
    /// `passwordEdit.action` is `keep`, `replace` or `clear`. A missing action
    /// is treated as keep for compatibility, but an unknown action is rejected
    /// instead of falling back to an empty credential.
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

/// A point-in-time OS network snapshot.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Network {
    /// False when the OS radio or NetworkManager reports WiFi disabled.
    pub enabled: bool,
    /// Associated SSID; absent while disconnected or without permission.
    pub ssid: Option<String>,
    /// Access-point MAC, used to distinguish same-name networks.
    pub bssid: Option<String>,
    /// Raw OS security label, normalized by [`security`] before comparison.
    pub security: Option<String>,
    /// IPv4 address assigned to the WiFi interface.
    pub ipv4: Option<String>,
    /// IPv6 address, when the platform exposes one.
    pub ipv6: Option<String>,
    /// Signal strength in dBm.
    pub rssi: Option<i32>,
    /// Center frequency in MHz.
    pub frequency: Option<i32>,
    /// Channel number derived from the frequency.
    pub channel: Option<i32>,
    /// Current link speed in Mbps.
    pub link_speed: Option<i32>,
}

impl Network {
    /// Stable identity for one association. Used to cancel in-flight portal
    /// work when the device roams to another BSSID or receives a new address.
    pub fn key(&self) -> String {
        serde_json::to_string(&(&self.ssid, &self.bssid, &self.security, &self.ipv4)).unwrap()
    }

    /// WiFi is considered connected only when both SSID and IPv4 are available.
    pub fn connected(&self) -> bool {
        self.ssid.is_some() && self.ipv4.is_some()
    }

    /// Matches a rule against this snapshot. BSSID comparison is case-insensitive;
    /// security labels are normalized by [`security_matches`].
    pub fn matches(&self, w: &WifiRule) -> bool {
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

/// Normalizes OS-specific security strings to a small comparison vocabulary.
///
/// Examples: `WPA2-PSK`, `wpa2_psk` and `WPA2 Personal` all become `wpa2`.
/// WPA2/WPA3 transition networks become `wpa2wpa3`, which is treated as
/// compatible with either standalone mode.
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

/// Compares security labels after normalization, allowing a WPA2/WPA3
/// transition rule to match either pure mode.
pub fn security_matches(expected: &str, actual: &str) -> bool {
    let expected = security(expected);
    let actual = security(actual);
    expected == actual || (expected == "wpa2wpa3" && (actual == "wpa2" || actual == "wpa3"))
}

/// Complete state pushed to every subscribed UI.
///
/// `sequence` increases on every publish and lets a UI discard out-of-order
/// snapshots. `nextHeartbeatAt` and `nextRetryAt` are absolute Unix times so
/// countdowns can be rendered locally without a 1 Hz IPC stream.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Snapshot {
    /// Config revision this state was produced from.
    pub revision: u64,
    /// Last OS network snapshot used by the engine.
    pub network: Network,
    /// Result of the most recent internet probe.
    pub internet_reachable: bool,
    /// Set once any association succeeded in this process; used to distinguish
    /// “never connected” from “lost after working”.
    pub has_connected: bool,
    /// Whether the current network is governed by a rule that needs a portal.
    pub requires_auth: bool,
    /// Portal access is considered valid for this identity: either a login
    /// succeeded or the network was already reachable without a new login.
    pub authenticated: bool,
    /// Automatic authentication is paused by the user.
    pub paused: bool,
    /// One of checking/offline/awaiting-address/connecting/authenticating/
    /// verifying/online/cooldown/failed/paused/suspended/cancelled/
    /// network-changed/exiting.
    pub phase: String,
    /// WiFi rule currently being attempted, if any.
    pub target_id: Option<String>,
    /// Current attempt number within the candidate.
    pub attempt: u32,
    /// Total attempts configured for the current candidate.
    pub max_attempts: u32,
    /// Reasons collected when candidates fail in one round.
    pub failures: Vec<Failure>,
    /// Human-readable status; already redacted before publication.
    pub message: String,
    /// Absolute Unix ms for the next heartbeat, used by UI countdowns.
    pub next_heartbeat_at: Option<u64>,
    /// Absolute Unix ms for the next automatic retry.
    pub next_retry_at: Option<u64>,
    /// The platform event watcher failed or is unavailable.
    pub monitor_degraded: bool,
    /// Monotonic publish counter; lets clients discard stale snapshots.
    pub sequence: u64,
    /// Journal revision for incremental log refreshes.
    pub log_revision: u64,
    /// Latest notification, shown once by id.
    pub notification: Option<Notification>,
}

/// One failed candidate in the latest recovery round.
#[derive(Clone, Serialize, Deserialize)]
pub struct Failure {
    pub id: String,
    pub ssid: String,
    pub reason: String,
}

/// One notification emitted by the agent. The UI shows it once per `id`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: u64,
    pub title: String,
    pub message: String,
}
