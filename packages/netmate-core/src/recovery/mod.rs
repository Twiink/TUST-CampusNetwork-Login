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

mod policy;
#[cfg(test)]
mod tests;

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
        let previously_online = self.state.internet_reachable;
        self.state.requires_auth = policy::requires_auth(&self.config, &self.state.network);

        let n = &self.state.network;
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

        policy::ensure_unknown_campus_rule(&mut self.config, &self.state.network);
        let current = policy::current_rule_or_wired(
            &self.config,
            &self.state.network,
            self.state.requires_auth,
        );
        let current_id = current
            .as_ref()
            .map(|w| w.id.clone())
            .or_else(|| self.state.target_id.clone());
        let candidates = policy::select_candidates(
            &self.config,
            &self.state.network,
            &trigger,
            current,
            current_id.as_deref(),
        )?;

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
                    let accounts = policy::select_accounts(&self.config, &candidate);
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
