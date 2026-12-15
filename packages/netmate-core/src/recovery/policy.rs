//! 恢复状态机的纯策略选择函数（无 I/O、无异步）。
//!
//! 将规则匹配、校园网启发式判定、候选网络排序与关联账号选择与异步状态机
//! 隔离，便于独立阅读、审计与维护。

use super::Trigger;
use crate::model::*;
use anyhow::Result;

/// 按精确度选择最匹配的 WiFi 规则（BSSID/安全类型更具体的优先）。
pub(super) fn best_matching_rule<'a>(
    config: &'a Config,
    network: &Network,
) -> Option<&'a WifiRule> {
    config
        .wifi_rules
        .iter()
        .filter(|w| network.matches(w))
        .max_by_key(|w| usize::from(w.bssid.is_some()) + usize::from(w.security.is_some()))
}

/// 判定当前网络是否需要校园门户认证。
///
/// 显式规则优先（BSSID/安全类型更具体的优先）；未配置的网络才使用校园网
/// 启发式：WiFi SSID 以 TUST/CU_TUST 开头且拿到 10/8 地址，或有线网络拿到 10/8 地址。
pub(super) fn requires_auth(config: &Config, network: &Network) -> bool {
    best_matching_rule(config, network)
        .map(|w| w.requires_auth)
        .unwrap_or_else(|| {
            let is_campus_ip = network
                .ipv4
                .as_ref()
                .is_some_and(|ip| ip.starts_with("10."));
            if network.is_wired() {
                is_campus_ip
            } else {
                network.ssid.as_ref().is_some_and(|s| {
                    s.to_uppercase().starts_with("TUST") || s.to_uppercase().starts_with("CU_TUST")
                }) && is_campus_ip
            }
        })
}

/// 只有拿到真实地址的未知校园网才自动建规则。
///
/// 这样首次使用可以少一步手动配置，又不会为“只关联了一半”的网络留下无效规则。
pub(super) fn ensure_unknown_campus_rule(config: &mut Config, network: &Network) {
    if best_matching_rule(config, network).is_some() {
        return;
    }
    let Some(name) = network.ssid.clone() else {
        return;
    };
    if !config.wifi_rules.iter().any(|w| w.ssid == name)
        && network
            .ipv4
            .as_deref()
            .is_some_and(|ip| ip.starts_with("10."))
        && (name.to_uppercase().starts_with("TUST") || name.to_uppercase().starts_with("CU_TUST"))
    {
        let rule = WifiRule {
            id: "current-network".into(),
            ssid: name,
            requires_auth: true,
            linked_account_ids: config.current_account_id.clone().into_iter().collect(),
            priority: 1,
            ..WifiRule::default()
        };
        config.wifi_rules.push(rule);
    }
}

/// 获取当前命中的规则；若为需要认证的有线校园网且无显式规则，则构造临时有线规则。
pub(super) fn current_rule_or_wired(
    config: &Config,
    network: &Network,
    needs_auth: bool,
) -> Option<WifiRule> {
    best_matching_rule(config, network).cloned().or_else(|| {
        if network.is_wired() && needs_auth {
            Some(WifiRule {
                id: "wired-campus".into(),
                ssid: String::new(),
                requires_auth: true,
                linked_account_ids: config.current_account_id.clone().into_iter().collect(),
                priority: 1,
                auto_connect: true,
                ..WifiRule::default()
            })
        } else {
            None
        }
    })
}

/// 按触发来源构造并排序本轮候选网络列表：
/// - 手动连接：只尝试指定规则；
/// - 手动登录：只尝试当前规则，必要时构造一个临时规则；
/// - 启动且保留当前连接：只尝试当前规则；
/// - 普通恢复：所有自动连接规则，包括当前网络。
pub(super) fn select_candidates(
    config: &Config,
    network: &Network,
    trigger: &Trigger,
    current: Option<WifiRule>,
    current_id: Option<&str>,
) -> Result<Vec<WifiRule>> {
    let mut candidates = match trigger {
        Trigger::Connect(id) => vec![
            config
                .wifi_rules
                .iter()
                .find(|w| &w.id == id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("WiFi 配置不存在"))?,
        ],
        Trigger::Login => vec![current.clone().unwrap_or(WifiRule {
            id: "current".into(),
            ssid: network.ssid.clone().unwrap_or_default(),
            requires_auth: true,
            linked_account_ids: config.current_account_id.clone().into_iter().collect(),
            priority: 1,
            ..WifiRule::default()
        })],
        Trigger::Startup if network.connected() && config.settings.keep_current_connection => {
            current.clone().into_iter().collect()
        }
        _ => config
            .wifi_rules
            .iter()
            .filter(|w| {
                w.auto_connect && security(w.security.as_deref().unwrap_or("open")) != "enterprise"
            })
            .cloned()
            .collect(),
    };
    if !matches!(trigger, Trigger::Login | Trigger::Connect(_)) {
        candidates.sort_by_key(|w| {
            (
                if matches!(trigger, Trigger::Startup) && !config.settings.keep_current_connection {
                    false
                } else {
                    Some(w.id.as_str()) != current_id
                },
                w.priority,
            )
        });
    }
    if let Some(c) = current
        && !matches!(trigger, Trigger::Connect(_) | Trigger::Login)
        && !candidates.iter().any(|w| w.id == c.id)
        && (!matches!(trigger, Trigger::Startup) || config.settings.keep_current_connection)
    {
        candidates.insert(0, c);
    }
    Ok(candidates)
}

/// 按用户关联顺序选出候选账号；只有完全没有关联账号时才回退到“当前账号”。
pub(super) fn select_accounts(config: &Config, candidate: &WifiRule) -> Vec<Account> {
    let mut accounts: Vec<_> = candidate
        .linked_account_ids
        .iter()
        .filter_map(|id| config.accounts.iter().find(|a| &a.id == id).cloned())
        .collect();
    if accounts.is_empty() {
        accounts = config
            .current_account_id
            .as_ref()
            .and_then(|id| config.accounts.iter().find(|a| &a.id == id).cloned())
            .into_iter()
            .collect();
    }
    accounts
}
