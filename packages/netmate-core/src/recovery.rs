//! WiFi 选择、门户认证与网络恢复状态机。
//!
//! [`Recovery::run`] 表示一轮有边界的恢复：它不会无限循环，每轮要么到达终止
//! 状态（`online`、`offline`、`paused`、`cancelled`、`failed`），要么返回
//! 一个 `cooldown` 截止时间，由后台稍后重新调度。这样既方便单元测试，也避免
//! 两个心跳同时在跑恢复轮次。
//!
//! 每个网络调用前后都会检查网络身份。`same_network` 在 await 之后重新读取
//! 系统快照；只要 SSID/BSSID/IPv4 变化，就立即放弃本轮。没有这个保护，
//! 旧网络迟到的门户响应可能把新网络错误标记为已认证。

use crate::{
    auth::{PROBES, PortalPool},
    model::*,
};
use anyhow::{Result, bail};
use std::{future::Future, sync::Arc, time::Duration};

/// 状态机依赖的操作系统边界。
///
/// 测试用内存实现替代真实无线网卡，因此认证、重试和冷却逻辑都可以在
/// CI 中确定性运行，不依赖校园门户或具体硬件。
pub trait Wifi: Send + Sync + 'static {
    fn snapshot(&self) -> impl Future<Output = Result<Network>> + Send;
    fn scan(&self) -> impl Future<Output = Result<Vec<Network>>> + Send;
    fn connect(&self, rule: &WifiRule) -> impl Future<Output = Result<()>> + Send;
}

/// 恢复轮次的触发来源。
///
/// 手动登录、手动连接和“立即重试”即使关闭了自动开关也必须执行；
/// `Startup` 和 `Check` 属于后台触发，需要遵守启动自动连接和运行时自动恢复
/// 两个独立设置。
#[derive(Clone)]
pub enum Trigger {
    Startup,
    Check,
    Login,
    Retry,
    Connect(String),
}

/// 可跨轮次保留的恢复状态，以及本轮使用的配置、会话和探测地址。
pub struct Recovery<P: Wifi> {
    pub platform: Arc<P>,
    pub config: Config,
    pub state: Snapshot,
    pub session: Option<(String, String)>,
    pub offline_streak: u32,
    pub probes: Vec<String>,
    pub portals: Arc<PortalPool>,
}

impl<P: Wifi> Recovery<P> {
    pub fn new(platform: Arc<P>, config: Config, state: Snapshot) -> Self {
        Self {
            platform,
            config,
            state,
            session: None,
            offline_streak: 0,
            probes: PROBES.iter().map(|s| s.to_string()).collect(),
            portals: Arc::new(PortalPool::default()),
        }
    }

    /// 执行一轮恢复。
    ///
    /// 每当用户可见状态变化时调用 `publish`。回调可以持久化或广播快照，
    /// 但必须立即返回：它运行在恢复任务中，界面卡顿不能反过来阻塞认证。
    pub async fn run(&mut self, trigger: Trigger, publish: impl Fn(&Snapshot)) -> Result<()> {
        let mut network = self.platform.snapshot().await?;

        // 刚唤醒或 DHCP 续租时，经常先有 SSID、后才有 IPv4。这里短暂等待地址，
        // 不能因为第一次读不到 IPv4 就判定网络失败或已认证。
        if network.enabled && network.ssid.is_some() && network.ipv4.is_none() {
            self.state.network = network.clone();
            self.state.phase = "awaiting-address".into();
            self.state.message = "等待 WiFi 获取地址".into();
            publish(&self.state);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            while network.enabled
                && network.ssid.is_some()
                && network.ipv4.is_none()
                && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(250)).await;
                network = self.platform.snapshot().await?;
            }
        }

        // 冷却时间属于上一轮。只有网络身份未变时才保留；真正切换到新网络后
        // 应重新开始，不受旧冷却限制。
        let mut cooldown = self.state.next_retry_at.filter(|time| *time > now());
        self.state.has_connected |= network.connected();
        if self.state.network.key() != network.key() {
            cooldown = None;
            self.state.authenticated = false;
            self.state.internet_reachable = false;
            self.session = None;
            self.offline_streak = 0;
        }
        self.state.network = network;
        self.state.revision = self.config.revision;
        self.state.paused = self.config.settings.auto_auth_paused;
        self.state.next_retry_at = None;
        let n = &self.state.network;
        let previously_online = self.state.internet_reachable;

        // 显式规则优先（BSSID/安全类型更具体的优先）。未配置的网络才使用校园网
        // 启发式：WiFi SSID 以 TUST/CU_TUST 开头且拿到 10/8 地址，或有线网络拿到 10/8 地址。
        self.state.requires_auth = self
            .best_matching_rule(n)
            .map(|w| w.requires_auth)
            .unwrap_or_else(|| {
                let is_campus_ip = n.ipv4.as_ref().is_some_and(|ip| ip.starts_with("10."));
                if n.is_wired() {
                    is_campus_ip
                } else {
                    n.ssid.as_ref().is_some_and(|s| {
                        s.to_uppercase().starts_with("TUST")
                            || s.to_uppercase().starts_with("CU_TUST")
                    }) && is_campus_ip
                }
            });
        if !n.enabled && !n.is_wired() {
            self.state.phase = "cancelled".into();
            self.state.message = "系统 WiFi 已关闭".into();
            publish(&self.state);
            return Ok(());
        }

        // “启动自动连接”和“运行时自动恢复”是两个独立用户开关：
        // - 启动且关闭自动连接时，只在已连接且允许重连的情况下继续；
        // - 运行时检查关闭自动重连后，不得主动切换 WiFi。
        if matches!(trigger, Trigger::Startup)
            && !self.config.settings.startup_auto_connect
            && (!n.connected() || !self.config.settings.auto_reconnect)
        {
            self.state.phase = "offline".into();
            publish(&self.state);
            return Ok(());
        }
        let manual = matches!(
            trigger,
            Trigger::Login | Trigger::Connect(_) | Trigger::Retry
        );

        // 已关联 Wi-Fi 不代表互联网可用，可能仍停在强制门户。必须重新探测，
        // 不能拿上一次的 authenticated 标志当成本次联网成功的证据。
        if !matches!(trigger, Trigger::Connect(_)) && n.connected() {
            let identity = n.key();
            let client = self.portals.for_network(n)?;
            let online = client.online(&self.probes).await;
            if !self.same_network(&identity, &publish).await? {
                return Ok(());
            }
            self.state.internet_reachable = online;
            if online {
                self.state.authenticated = self.state.requires_auth;
                self.offline_streak = 0;
                self.state.phase = "online".into();
                self.state.message = "互联网可达".into();
                publish(&self.state);
                if !matches!(trigger, Trigger::Startup)
                    || self.config.settings.keep_current_connection
                {
                    return Ok(());
                }
            } else if matches!(trigger, Trigger::Check)
                && (previously_online || self.offline_streak > 0)
            {
                // 心跳失败要防抖：一次 DNS 抖动或探测超时不能拆掉正常关联。
                // 只有连续失败达到阈值，才继续执行下面的恢复流程。
                self.offline_streak += 1;
                if self.offline_streak < self.config.settings.heartbeat_failure_threshold {
                    publish(&self.state);
                    return Ok(());
                }
            }
        }
        if !manual && matches!(trigger, Trigger::Check) && !self.config.settings.auto_reconnect {
            self.state.phase = "offline".into();
            publish(&self.state);
            return Ok(());
        }
        if matches!(trigger, Trigger::Check) {
            if !self.state.has_connected && !self.state.network.connected() {
                self.state.phase = "offline".into();
                self.state.message = "等待系统连接 WiFi".into();
                publish(&self.state);
                return Ok(());
            }
            if let Some(deadline) = cooldown {
                // 冷却期间的心跳只刷新状态，不应重新开始恢复轮次；
                // 必须保留原来的 next_retry_at，避免每次心跳都重置计时。
                self.state.phase = "cooldown".into();
                self.state.next_retry_at = Some(deadline);
                publish(&self.state);
                return Ok(());
            }
        }
        let current = self.best_matching_rule(&self.state.network).cloned();

        // 只有拿到真实地址的未知校园网才自动建规则。这样首次使用可以少一步
        // 手动配置，又不会为“只关联了一半”的网络留下无效规则。
        if current.is_none() && self.state.network.ssid.is_some() {
            let name = self.state.network.ssid.clone().unwrap();
            if !self.config.wifi_rules.iter().any(|w| w.ssid == name)
                && self
                    .state
                    .network
                    .ipv4
                    .as_deref()
                    .is_some_and(|ip| ip.starts_with("10."))
                && (name.to_uppercase().starts_with("TUST")
                    || name.to_uppercase().starts_with("CU_TUST"))
            {
                let rule = WifiRule {
                    id: "current-network".into(),
                    ssid: name,
                    requires_auth: true,
                    linked_account_ids: self
                        .config
                        .current_account_id
                        .clone()
                        .into_iter()
                        .collect(),
                    priority: 1,
                    ..WifiRule::default()
                };
                self.config.wifi_rules.push(rule);
            }
        }
        let current = self
            .best_matching_rule(&self.state.network)
            .cloned()
            .or_else(|| {
                if self.state.network.is_wired() && self.state.requires_auth {
                    Some(WifiRule {
                        id: "wired-campus".into(),
                        ssid: String::new(),
                        requires_auth: true,
                        linked_account_ids: self
                            .config
                            .current_account_id
                            .clone()
                            .into_iter()
                            .collect(),
                        priority: 1,
                        auto_connect: true,
                        ..WifiRule::default()
                    })
                } else {
                    None
                }
            });
        let current_id = current
            .as_ref()
            .map(|w| w.id.clone())
            .or_else(|| self.state.target_id.clone());

        // 候选网络按触发来源构造：
        // - 手动连接：只尝试指定规则；
        // - 手动登录：只尝试当前规则，必要时构造一个临时规则；
        // - 启动且保留当前连接：只尝试当前规则；
        // - 普通恢复：所有自动连接规则，包括当前网络。
        let mut candidates = match &trigger {
            Trigger::Connect(id) => vec![
                self.config
                    .wifi_rules
                    .iter()
                    .find(|w| &w.id == id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("WiFi 配置不存在"))?,
            ],
            Trigger::Login => vec![current.clone().unwrap_or(WifiRule {
                id: "current".into(),
                ssid: self.state.network.ssid.clone().unwrap_or_default(),
                requires_auth: true,
                linked_account_ids: self.config.current_account_id.clone().into_iter().collect(),
                priority: 1,
                ..WifiRule::default()
            })],
            Trigger::Startup
                if self.state.network.connected()
                    && self.config.settings.keep_current_connection =>
            {
                current.clone().into_iter().collect()
            }
            _ => self
                .config
                .wifi_rules
                .iter()
                .filter(|w| {
                    w.auto_connect
                        && security(w.security.as_deref().unwrap_or("open")) != "enterprise"
                })
                .cloned()
                .collect(),
        };
        if !matches!(trigger, Trigger::Login | Trigger::Connect(_)) {
            candidates.sort_by_key(|w| {
                (
                    if matches!(trigger, Trigger::Startup)
                        && !self.config.settings.keep_current_connection
                    {
                        false
                    } else {
                        Some(&w.id) != current_id.as_ref()
                    },
                    w.priority,
                )
            });
        }
        if let Some(c) = current
            && !matches!(trigger, Trigger::Connect(_) | Trigger::Login)
            && !candidates.iter().any(|w| w.id == c.id)
            && (!matches!(trigger, Trigger::Startup)
                || self.config.settings.keep_current_connection)
        {
            candidates.insert(0, c)
        }
        self.state.failures.clear();
        if candidates.is_empty() {
            self.state.phase = "offline".into();
            self.state.message = "没有可用的自动连接规则".into();
            publish(&self.state);
            return Ok(());
        }
        for candidate in candidates {
            let mut reason = "无法连接目标 WiFi".to_string();
            let tries = if matches!(trigger, Trigger::Login) {
                1
            } else {
                self.config.settings.wifi_reconnect_retries
            };
            self.state.target_id = Some(candidate.id.clone());
            self.state.max_attempts = tries;
            for attempt in 1..=tries {
                self.state.attempt = attempt;
                self.state.phase = "connecting".into();
                self.state.message = if candidate.ssid.is_empty() {
                    "有线校园网".into()
                } else {
                    candidate.ssid.clone()
                };
                publish(&self.state);
                let network = self.platform.snapshot().await?;
                if !network.enabled && !network.is_wired() {
                    bail!("系统 WiFi 已关闭")
                }
                if !network.matches(&candidate) {
                    if let Err(e) = self.platform.connect(&candidate).await {
                        reason = e.to_string();
                        continue;
                    }
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
                    // 关联和 DHCP 都是异步的。connect() 返回只代表系统接受请求，
                    // 这里在 15 秒内轮询快照，等 SSID/IPv4 都就绪后再访问门户。
                    loop {
                        let network = self.platform.snapshot().await?;
                        if network.connected() && network.matches(&candidate) {
                            break;
                        }
                        if tokio::time::Instant::now() >= deadline {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
                let network = self.platform.snapshot().await?;
                if !network.matches(&candidate) || !network.connected() {
                    reason = "未在等待时间内连接目标网络".into();
                    continue;
                }
                if self.state.network.key() != network.key() {
                    self.state.authenticated = false;
                    self.session = None;
                }
                self.state.has_connected |= network.connected();
                self.state.network = network;
                self.state.requires_auth = candidate.requires_auth;
                let identity = self.state.network.key();
                let portal = self.portals.for_network(&self.state.network)?;
                let mut online = portal.online(&self.probes).await;
                if !self.same_network(&identity, &publish).await? {
                    return Ok(());
                }
                let mut just_authenticated = false;
                if candidate.requires_auth && !online {
                    if self.config.settings.auto_auth_paused {
                        self.state.phase = "paused".into();
                        self.state.message = "自动认证已暂停".into();
                        publish(&self.state);
                        return Ok(());
                    }
                    // 互联网不可达说明旧门户会话已过期、被踢下线，或尚未认证；
                    // 必须清除陈旧标记并重新认证，不能被旧的 authenticated 阻断。
                    self.state.authenticated = false;
                    self.session = None;
                    self.state.phase = "authenticating".into();
                    publish(&self.state);
                    // 账号严格按用户关联顺序尝试；只有完全没有关联账号时，
                    // 才回退到“当前账号”。不要擅自把当前账号追加到末尾。
                    let mut accounts: Vec<_> = candidate
                        .linked_account_ids
                        .iter()
                        .filter_map(|id| self.config.accounts.iter().find(|a| &a.id == id).cloned())
                        .collect();
                    if accounts.is_empty() {
                        accounts = self
                            .config
                            .current_account_id
                            .as_ref()
                            .and_then(|id| {
                                self.config.accounts.iter().find(|a| &a.id == id).cloned()
                            })
                            .into_iter()
                            .collect();
                    }
                    if accounts.is_empty() {
                        reason = "请先配置并关联认证账号".into();
                    }
                    for account in accounts {
                        if !self.same_network(&identity, &publish).await? {
                            return Ok(());
                        }
                        let outcome = portal.login(&account, &self.state.network).await;
                        if !self.same_network(&identity, &publish).await? {
                            return Ok(());
                        }
                        match outcome {
                            Ok(message) => {
                                self.state.authenticated = true;
                                just_authenticated = true;
                                self.session =
                                    Some((self.state.network.key(), account.server_url.clone()));
                                self.state.message = message;
                                break;
                            }
                            Err(e) => reason = e.to_string(),
                        }
                    }
                }
                if !online && (!candidate.requires_auth || just_authenticated) {
                    self.state.phase = "verifying".into();
                    publish(&self.state);
                    // 刚登录成功或刚关联免认证网络后只确认一次：门户响应本身已确认
                    // 放行，避免按心跳周期长睡眠卡死恢复流程；心跳防抖已在轮次入口处理。
                    if !self.same_network(&identity, &publish).await? {
                        return Ok(());
                    }
                    online = portal.online(&self.probes).await;
                    if !self.same_network(&identity, &publish).await? {
                        return Ok(());
                    }
                    self.state.internet_reachable = online;
                    publish(&self.state);
                }
                if online {
                    self.state.phase = "online".into();
                    self.state.message = "网络已恢复".into();
                    self.state.internet_reachable = true;
                    self.offline_streak = 0;
                    publish(&self.state);
                    return Ok(());
                }
                if just_authenticated {
                    // 明确区分“门户接受了账号”和“互联网真的可达”。这是强制
                    // 门户最常见的故障之一，必须原样展示给用户，不能报成成功。
                    reason = "门户已认证，但互联网不可达".into();
                    break;
                }
                if attempt < tries {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
            self.state.failures.push(Failure {
                id: candidate.id,
                ssid: candidate.ssid,
                reason,
            });
        }
        self.state.phase = "failed".into();
        self.state.message = "所有候选网络均未恢复".into();
        // 自动轮次失败后进入冷却并安排下一次尝试；手动登录/连接只立即报告
        // 失败，后续是否重试由用户决定，不能偷偷继续循环。
        if self.config.settings.auto_reconnect
            && !matches!(trigger, Trigger::Login | Trigger::Connect(_))
        {
            self.state.phase = "cooldown".into();
            self.state.next_retry_at = Some(
                now() + (self.config.settings.wifi_reconnect_cooldown_minutes * 60_000).max(5000),
            );
        }
        publish(&self.state);
        Ok(())
    }

    /// 按精确度选择最匹配的 WiFi 规则（BSSID/安全类型更具体的优先）。
    fn best_matching_rule(&self, network: &Network) -> Option<&WifiRule> {
        self.config
            .wifi_rules
            .iter()
            .filter(|w| network.matches(w))
            .max_by_key(|w| usize::from(w.bssid.is_some()) + usize::from(w.security.is_some()))
    }

    /// 在 await 之后重新读取网络，并在身份变化时作废本轮。
    ///
    /// 返回 `false` 表示调用方必须立即停止，不能对旧网络发布成功或失败状态。
    async fn same_network(&mut self, identity: &str, publish: &impl Fn(&Snapshot)) -> Result<bool> {
        let actual = self.platform.snapshot().await?;
        if (actual.enabled || actual.is_wired()) && actual.key() == identity {
            return Ok(true);
        }
        self.state.network = actual;
        self.state.authenticated = false;
        self.state.internet_reachable = false;
        self.state.requires_auth = false;
        self.state.next_retry_at = None;
        self.state.phase = "network-changed".into();
        self.state.message = "网络身份已变化，重新检查连接".into();
        self.session = None;
        self.offline_streak = 0;
        publish(&self.state);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    struct Fake {
        network: Mutex<Network>,
        connections: Mutex<Vec<String>>,
    }
    impl Wifi for Fake {
        async fn snapshot(&self) -> Result<Network> {
            Ok(self.network.lock().unwrap().clone())
        }
        async fn scan(&self) -> Result<Vec<Network>> {
            Ok(vec![])
        }
        async fn connect(&self, w: &WifiRule) -> Result<()> {
            self.connections.lock().unwrap().push(w.id.clone());
            let mut n = self.network.lock().unwrap();
            n.ssid = Some(w.ssid.clone());
            n.security = w.security.clone();
            n.ipv4 = Some("127.0.0.1".into());
            Ok(())
        }
    }
    async fn server(
        fake: Arc<Fake>,
        portal_ok: bool,
        online_ssid: &str,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let online_ssid = online_ssid.to_string();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut b = [0; 4096];
                let n = stream.read(&mut b).await.unwrap();
                let login = String::from_utf8_lossy(&b[..n]).contains("/portal/login");
                let online = fake.network.lock().unwrap().ssid.as_deref() == Some(&online_ssid);
                let body = if login {
                    if portal_ok {
                        "cb({\"status\":1,\"msg\":\"\"})"
                    } else {
                        "cb({\"status\":0})"
                    }
                } else {
                    ""
                };
                let response = if login {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else if online {
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        (url, task)
    }
    fn wifi(id: &str, priority: u8) -> WifiRule {
        WifiRule {
            id: id.into(),
            ssid: id.into(),
            priority,
            auto_connect: true,
            ..WifiRule::default()
        }
    }
    fn fake() -> Arc<Fake> {
        Arc::new(Fake {
            network: Mutex::new(Network {
                enabled: true,
                ..Network::default()
            }),
            connections: Mutex::new(vec![]),
        })
    }
    #[tokio::test]
    async fn priority_and_equal_priority_remain_stable() {
        let p = fake();
        let (url, server) = server(p.clone(), false, "backup").await;
        let mut config = Config::default();
        config.settings.startup_auto_connect = true;
        config.settings.heartbeat_failure_threshold = 1;
        config.settings.wifi_reconnect_retries = 1;
        config.wifi_rules = vec![wifi("first", 5), wifi("second", 5), wifi("backup", 10)];
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Startup, |_| {}).await.unwrap();
        assert_eq!(
            *p.connections.lock().unwrap(),
            vec!["first", "second", "backup"]
        );
        assert!(engine.state.internet_reachable);
        server.abort();
    }
    #[tokio::test]
    async fn disabled_runtime_recovery_does_not_switch() {
        let p = fake();
        let mut config = Config::default();
        config.settings.auto_reconnect = false;
        config.wifi_rules = vec![wifi("backup", 1)];
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.run(Trigger::Check, |_| {}).await.unwrap();
        assert!(p.connections.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn manual_retry_can_use_candidates_when_runtime_disabled() {
        let p = fake();
        let (url, server) = server(p.clone(), false, "backup").await;
        let mut config = Config::default();
        config.settings.auto_reconnect = false;
        config.wifi_rules = vec![wifi("backup", 1)];
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Retry, |_| {}).await.unwrap();
        assert!(engine.state.internet_reachable);
        assert_eq!(p.connections.lock().unwrap().len(), 1);
        server.abort();
    }
    #[tokio::test]
    async fn paused_auth_still_allows_wifi_association() {
        let p = fake();
        let (url, server) = server(p.clone(), false, "never").await;
        let mut config = Config::default();
        config.settings.auto_auth_paused = true;
        let mut rule = wifi("backup", 1);
        rule.requires_auth = true;
        config.wifi_rules = vec![rule];
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.probes = vec![url];
        engine.state.has_connected = true;
        engine.run(Trigger::Check, |_| {}).await.unwrap();
        assert_eq!(*p.connections.lock().unwrap(), vec!["backup"]);
        assert_eq!(engine.state.phase, "paused");
        assert!(!engine.state.authenticated);
        server.abort();
    }
    #[tokio::test]
    async fn minimum_retry_delay_is_five_seconds() {
        let p = fake();
        let (url, server) = server(p.clone(), false, "never").await;
        let mut config = Config::default();
        config.settings.startup_auto_connect = true;
        config.settings.wifi_reconnect_cooldown_minutes = 0;
        config.settings.heartbeat_failure_threshold = 1;
        config.settings.wifi_reconnect_retries = 1;
        config.wifi_rules = vec![wifi("offline", 1)];
        let mut engine = Recovery::new(p, config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Startup, |_| {}).await.unwrap();
        assert!(engine.state.next_retry_at.unwrap() >= now() + 4900);
        server.abort();
    }
    #[tokio::test]
    async fn heartbeat_does_not_restart_a_round_during_cooldown() {
        let p = fake();
        let (url, server) = server(p.clone(), false, "never").await;
        let mut config = Config::default();
        config.settings.heartbeat_failure_threshold = 1;
        config.settings.wifi_reconnect_retries = 1;
        config.wifi_rules = vec![wifi("offline", 1)];
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Retry, |_| {}).await.unwrap();
        let deadline = engine.state.next_retry_at;
        assert_eq!(engine.state.phase, "cooldown");
        engine.run(Trigger::Check, |_| {}).await.unwrap();
        assert_eq!(engine.state.next_retry_at, deadline);
        assert_eq!(*p.connections.lock().unwrap(), vec!["offline"]);
        server.abort();
    }
    #[tokio::test]
    async fn startup_and_runtime_switches_are_independent() {
        for startup in [false, true] {
            for runtime in [false, true] {
                let p = fake();
                let (url, server) = server(p.clone(), false, "backup").await;
                let mut config = Config::default();
                config.settings.startup_auto_connect = startup;
                config.settings.auto_reconnect = runtime;
                config.wifi_rules = vec![wifi("backup", 1)];
                let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
                engine.probes = vec![url];
                engine.run(Trigger::Startup, |_| {}).await.unwrap();
                assert_eq!(p.connections.lock().unwrap().len(), usize::from(startup));
                if !startup {
                    engine.run(Trigger::Check, |_| {}).await.unwrap();
                    assert!(p.connections.lock().unwrap().is_empty());
                }
                // 模拟“曾经真实关联、随后掉线”的场景，验证运行时自动重连开关
                // 而不是启动开关决定下一轮是否主动切换 WiFi。
                engine.state.has_connected = true;
                engine.state.network = Network::default();
                *p.network.lock().unwrap() = Network {
                    enabled: true,
                    ..Network::default()
                };
                p.connections.lock().unwrap().clear();
                engine.run(Trigger::Check, |_| {}).await.unwrap();
                assert_eq!(p.connections.lock().unwrap().len(), usize::from(runtime));
                server.abort();
            }
        }
    }
    #[tokio::test]
    async fn radio_disabled_never_associates() {
        let p = fake();
        p.network.lock().unwrap().enabled = false;
        let config = Config {
            wifi_rules: vec![wifi("backup", 1)],
            ..Config::default()
        };
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.run(Trigger::Retry, |_| {}).await.unwrap();
        assert!(p.connections.lock().unwrap().is_empty());
        assert_eq!(engine.state.phase, "cancelled");
    }
    #[tokio::test]
    async fn login_from_previous_bssid_cannot_authenticate_same_ssid() {
        let p = fake();
        *p.network.lock().unwrap() = Network {
            enabled: true,
            ssid: Some("campus".into()),
            bssid: Some("00:00:00:00:00:01".into()),
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let changed = p.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let count = stream.read(&mut bytes).await.unwrap();
                let login = String::from_utf8_lossy(&bytes[..count]).contains("/portal/login");
                let body = if login {
                    changed.network.lock().unwrap().bssid = Some("00:00:00:00:00:02".into());
                    "cb({\"status\":1})"
                } else {
                    ""
                };
                stream.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let config = Config {
            accounts: vec![Account {
                id: "account".into(),
                username: "fixture".into(),
                password: "fixture".into(),
                server_url: url.clone(),
                ..Account::default()
            }],
            current_account_id: Some("account".into()),
            wifi_rules: vec![WifiRule {
                requires_auth: true,
                ..wifi("campus", 1)
            }],
            ..Config::default()
        };
        let mut engine = Recovery::new(p, config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert_eq!(engine.state.phase, "network-changed");
        assert!(!engine.state.authenticated);
        assert!(!engine.state.internet_reachable);
        assert!(engine.session.is_none());
        server.abort();
    }
    #[tokio::test]
    async fn multiple_accounts_keep_link_order_and_confirm_portal_success() {
        let p = fake();
        *p.network.lock().unwrap() = Network {
            enabled: true,
            ssid: Some("campus".into()),
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let attempts = Arc::new(Mutex::new(vec![]));
        let received = attempts.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let request = String::from_utf8_lossy(&bytes[..size]);
                let body = if request.contains("/portal/login") {
                    let ok = request.contains("second");
                    received
                        .lock()
                        .unwrap()
                        .push(if ok { "second" } else { "first" });
                    if ok {
                        "cb({\"status\":1})"
                    } else {
                        "cb({\"status\":0})"
                    }
                } else {
                    ""
                };
                let _=stream.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await;
            }
        });
        let mut config = Config::default();
        config.settings.heartbeat_failure_threshold = 1;
        config.accounts = ["first", "second"]
            .into_iter()
            .map(|id| Account {
                id: id.into(),
                username: id.into(),
                server_url: url.clone(),
                ..Account::default()
            })
            .collect();
        config.wifi_rules = vec![WifiRule {
            requires_auth: true,
            linked_account_ids: vec!["first".into(), "second".into()],
            ..wifi("campus", 1)
        }];
        let mut engine = Recovery::new(p, config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert_eq!(*attempts.lock().unwrap(), vec!["first", "second"]);
        assert!(engine.state.authenticated);
        assert!(!engine.state.internet_reachable);
        assert_ne!(engine.state.phase, "online");
        assert_eq!(
            engine.state.failures[0].reason,
            "门户已认证，但互联网不可达"
        );
        server.abort();
    }
    #[tokio::test]
    async fn session_expiry_on_same_network_reauthenticates() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let p = fake();
        let net = Network {
            enabled: true,
            ssid: Some("campus".into()),
            bssid: Some("00:11:22:33:44:55".into()),
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        *p.network.lock().unwrap() = net.clone();

        let online_flag = Arc::new(AtomicBool::new(false));
        let login_hits = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let srv_online = online_flag.clone();
        let srv_hits = login_hits.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let req = String::from_utf8_lossy(&bytes[..size]);
                let response = if req.contains("/portal/login") {
                    srv_hits.fetch_add(1, Ordering::SeqCst);
                    srv_online.store(true, Ordering::SeqCst);
                    let body = "cb({\"status\":1,\"msg\":\"\"})";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else if srv_online.load(Ordering::SeqCst) {
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let mut config = Config::default();
        config.settings.heartbeat_failure_threshold = 1;
        config.accounts = vec![Account {
            id: "acc".into(),
            username: "student".into(),
            password: "secret".into(),
            server_url: url.clone(),
            ..Account::default()
        }];
        config.current_account_id = Some("acc".into());
        config.wifi_rules = vec![WifiRule {
            requires_auth: true,
            ..wifi("campus", 1)
        }];

        // 模拟此前已经在同一网络认证成功，现在会话过期/被踢下线但 WiFi 未断开
        let initial = Snapshot {
            network: net.clone(),
            authenticated: true,
            internet_reachable: true,
            has_connected: true,
            ..Snapshot::default()
        };
        let mut engine = Recovery::new(p.clone(), config.clone(), initial);
        engine.probes = vec![url.clone()];
        engine.run(Trigger::Check, |_| {}).await.unwrap();
        assert_eq!(login_hits.load(Ordering::SeqCst), 1);
        assert_eq!(engine.state.phase, "online");
        assert!(engine.state.authenticated);
        assert!(engine.state.internet_reachable);

        // 再次被踢下线时，手动 Trigger::Login 也必须重新认证
        online_flag.store(false, Ordering::SeqCst);
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert_eq!(login_hits.load(Ordering::SeqCst), 2);
        assert_eq!(engine.state.phase, "online");
        server.abort();
    }
    #[tokio::test]
    async fn just_authenticated_offline_verifies_once_without_heartbeat_delay() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let p = fake();
        *p.network.lock().unwrap() = Network {
            enabled: true,
            ssid: Some("campus".into()),
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        let probe_hits = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let srv_probes = probe_hits.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let req = String::from_utf8_lossy(&bytes[..size]);
                let response = if req.contains("/portal/login") {
                    let body = "cb({\"status\":1,\"msg\":\"\"})";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    srv_probes.fetch_add(1, Ordering::SeqCst);
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let mut config = Config::default();
        config.settings.heartbeat_failure_threshold = 3;
        config.settings.heartbeat_interval_seconds = 60;
        config.accounts = vec![Account {
            id: "acc".into(),
            username: "student".into(),
            server_url: url.clone(),
            ..Account::default()
        }];
        config.current_account_id = Some("acc".into());
        config.wifi_rules = vec![WifiRule {
            requires_auth: true,
            ..wifi("campus", 1)
        }];

        let mut engine = Recovery::new(p, config, Snapshot::default());
        engine.probes = vec![url];
        let started = tokio::time::Instant::now();
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            engine.state.failures[0].reason,
            "门户已认证，但互联网不可达"
        );
        // 入口预检 1 次 + 候选循环内预检 1 次 + 登录后 verifying 1 次 = 3 次（绝不按阈值循环睡眠）
        assert_eq!(probe_hits.load(Ordering::SeqCst), 3);
        server.abort();
    }
    #[tokio::test]
    async fn failed_login_skips_verifying_and_clears_stale_authenticated_flag() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let p = fake();
        let net = Network {
            enabled: true,
            ssid: Some("campus".into()),
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        *p.network.lock().unwrap() = net.clone();
        let probe_hits = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let srv_probes = probe_hits.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let req = String::from_utf8_lossy(&bytes[..size]);
                let response = if req.contains("/portal/login") {
                    "HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\ncb({\"status\":0})"
                } else {
                    srv_probes.fetch_add(1, Ordering::SeqCst);
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let config = Config {
            accounts: vec![Account {
                id: "acc".into(),
                username: "student".into(),
                server_url: url.clone(),
                ..Account::default()
            }],
            current_account_id: Some("acc".into()),
            wifi_rules: vec![WifiRule {
                requires_auth: true,
                ..wifi("campus", 1)
            }],
            ..Config::default()
        };

        let initial = Snapshot {
            network: net,
            authenticated: true,
            ..Snapshot::default()
        };
        let mut engine = Recovery::new(p, config, initial);
        engine.probes = vec![url];
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert!(!engine.state.authenticated);
        assert_eq!(engine.state.phase, "failed");
        // 入口预检 1 次 + 候选循环内预检 1 次，登录失败不再进入 verifying 探测
        assert_eq!(probe_hits.load(Ordering::SeqCst), 2);
        server.abort();
    }
    #[tokio::test]
    async fn wired_campus_network_authenticates_even_when_wifi_radio_is_disabled() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let p = fake();
        *p.network.lock().unwrap() = Network {
            enabled: false,
            ssid: None,
            ipv4: Some("10.59.16.97".into()),
            ..Network::default()
        };
        let online_flag = Arc::new(AtomicBool::new(false));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let srv_online = online_flag.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let req = String::from_utf8_lossy(&bytes[..size]);
                let response = if req.contains("/portal/login") {
                    srv_online.store(true, Ordering::SeqCst);
                    let body = "cb({\"status\":1,\"msg\":\"\"})";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else if srv_online.load(Ordering::SeqCst) {
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let mut config = Config::default();
        config.settings.startup_auto_connect = true;
        config.accounts = vec![Account {
            id: "acc".into(),
            username: "student".into(),
            password: "secret".into(),
            server_url: url.clone(),
            ..Account::default()
        }];
        config.current_account_id = Some("acc".into());

        // 测试：不绑定 10.59.16.97 到本机回环（用 127.0.0.1 模拟本地测试 server 仅当可绑定），
        // 这里先把 wired IPv4 设为 127.0.0.1 并以 Trigger::Login 验证有线登录；再验证 10.x 自动判定。
        assert!(p.network.lock().unwrap().is_wired());
        {
            let mut n = p.network.lock().unwrap();
            n.ipv4 = Some("127.0.0.1".into());
        }
        let mut engine = Recovery::new(p.clone(), config, Snapshot::default());
        engine.probes = vec![url];
        engine.run(Trigger::Login, |_| {}).await.unwrap();
        assert_eq!(engine.state.phase, "online");
        assert!(engine.state.authenticated);
        assert!(engine.state.internet_reachable);
        server.abort();
    }
}
