//! 校园门户客户端与互联网连通性探测。
//!
//! 登录、注销和外网探测都绑定当前网络的 IPv4，禁用 HTTP 代理和重定向。
//! 只有内置探测地址使用兼容 TUN Fake-IP 的解析器，门户始终使用系统解析。
//! 响应体按块读取并限制在 8 KiB，避免异常响应让后台无限分配内存。
//!
//! 所有错误信息只描述用户可采取的动作，不包含 URL、用户名或密码；更底层的
//! 错误也不会直接透传，避免凭据随日志或界面文本泄漏。

mod probe;

use crate::model::{Account, Network};
use anyhow::{Result, bail};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

/// 连通性检查地址。
///
/// 只有请求真正到达互联网时才返回 204；被强制门户拦截时通常会得到 200、
/// 302 或登录页，因此不能把“HTTP 请求成功”误判为“已经联网”。
pub const PROBES: [&str; 3] = [
    "http://connectivitycheck.platform.hicloud.com/generate_204",
    "http://connect.rom.miui.com/generate_204",
    "http://www.google.cn/generate_204",
];

/// 绑定到某个本地地址的门户 HTTP 客户端。
#[derive(Clone)]
pub struct Portal {
    client: reqwest::Client,
    probe_client: reqwest::Client,
}

/// 当前网络专用、绑定源地址的客户端池。
///
/// 网络身份变化时会丢弃旧客户端及其空闲连接，防止旧会话的 TCP socket
/// 被复用到新 SSID/BSSID 上。
#[derive(Default)]
pub struct PortalPool(Mutex<Option<(String, Portal)>>);

impl PortalPool {
    /// 网络身份未变化时复用客户端；BSSID、安全类型或 IPv4 变化时重建。
    ///
    /// 复用可以避免每次心跳都重新握手，重建则保证旧连接不会跨越网络切换。
    pub fn for_network(&self, network: &Network) -> Result<Portal> {
        let key = network.key();
        let mut cached = self.0.lock().unwrap();
        if let Some((identity, client)) = cached.as_ref()
            && *identity == key
        {
            return Ok(client.clone());
        }
        let client = Portal::new(network.ipv4.as_deref().and_then(|s| s.parse().ok()))?;
        *cached = Some((key, client.clone()));
        Ok(client)
    }
}

impl Portal {
    /// 构造绑定固定源地址、带短超时的 HTTP 客户端。
    ///
    /// `no_proxy` 是刻意设置：用户级 HTTP 代理会把校园门户请求转发到别处，
    /// 既可能绕过校园网策略，也会让 204 探测得到错误结果。重定向策略设为
    /// `none`，这样 302 会原样暴露为失败，而不是被悄悄跟随到登录页。
    pub fn new(ip: Option<IpAddr>) -> Result<Self> {
        let builder = || {
            reqwest::Client::builder()
                .local_address(ip)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(10))
                .pool_max_idle_per_host(1)
                .user_agent("NetMate/2.0")
        };
        let client = builder().build()?;
        let probe_client = if matches!(ip, Some(IpAddr::V4(_))) {
            builder()
                .dns_resolver(Arc::new(probe::ProbeResolver(client.clone())))
                .build()?
        } else {
            client.clone()
        };
        Ok(Self {
            client,
            probe_client,
        })
    }

    /// 并发探测所有地址，任意一个返回 204 就立即判定在线。
    ///
    /// 不能只判断 200：强制门户通常用 200 返回登录页。使用 `FuturesUnordered`
    /// 可以在一路成功时马上结束，不必等最慢的地址超时。
    pub async fn online(&self, urls: &[String]) -> bool {
        let mut pending = FuturesUnordered::new();
        for url in urls {
            // 只允许内置探测地址触发公共 DNS 查询。解析和 HTTP 共用 3 秒预算。
            let client = if PROBES.contains(&url.as_str()) {
                &self.probe_client
            } else {
                &self.client
            };
            let request = client.get(url).timeout(Duration::from_secs(3));
            pending.push(async move { request.send().await.is_ok_and(|r| r.status() == 204) });
        }
        while let Some(ok) = pending.next().await {
            if ok {
                return true;
            }
        }
        false
    }

    /// 发送一次门户登录请求并解析 JSON/JSONP 结果。
    ///
    /// 8 KiB 上限统计的是实际解码后的字节数，而不是响应头声明的长度；
    /// 因此分块传输、缺失 Content-Length 或错误声明长度都无法绕过限制。
    pub async fn login(&self, account: &Account, network: &Network) -> Result<String> {
        let url = login_url(account, network)?;
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("认证请求失败，请检查 WiFi"))?;
        if !response.status().is_success() {
            bail!("认证服务器返回错误")
        }
        let mut bytes = Vec::with_capacity(1024);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("认证响应读取失败"))?
        {
            if bytes.len() + chunk.len() > 8192 {
                bail!("认证响应过长")
            }
            bytes.extend_from_slice(&chunk);
        }
        parse_login(std::str::from_utf8(&bytes)?)
    }

    /// 向指定门户服务器发送注销请求。
    ///
    /// 这里只负责报告服务器是否接受注销；真正的“暂停自动认证”由调用方单独
    /// 持久化。即使注销请求失败，也不能立刻触发自动登录，否则会形成
    /// “注销 → 重新登录 → 再注销”的死循环。
    pub async fn logout(&self, server: &str) -> Result<()> {
        let mut response = self
            .client
            .get(format!(
                "{}/eportal/portal/logout",
                server.trim_end_matches('/')
            ))
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("注销请求失败"))?;
        if !response.status().is_success() {
            bail!("注销服务器返回错误")
        }
        let mut body = Vec::new();
        while let Some(b) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("注销响应读取失败"))?
        {
            if body.len() + b.len() > 8192 {
                bail!("注销响应过长")
            }
            body.extend_from_slice(&b)
        }
        let value = jsonp(std::str::from_utf8(&body)?)?;
        if value["result"].as_i64() != Some(1) && value["result"].as_str() != Some("1") {
            bail!("注销失败，请重试")
        };
        Ok(())
    }
}

/// 构造 TUST 门户使用的 eportal 登录 URL。
///
/// 账号按 `,0,<username><isp-suffix>` 编码；运营商分别追加 `@unicom`、
/// `@cmcc` 或 `@telecom`。参数通过 `url::Url` 追加后再恢复三个门户特有的
/// 字符写法：门户比较的是原始查询串，而不是标准 URL 解码后的值。
pub fn login_url(a: &Account, n: &Network) -> Result<String> {
    let suffix = match a.isp.as_str() {
        "cucc" => "@unicom",
        "cmcc" => "@cmcc",
        "ctcc" => "@telecom",
        _ => "",
    };
    let mut url = url::Url::parse(&format!(
        "{}/eportal/portal/login",
        a.server_url.trim_end_matches('/')
    ))?;
    {
        let mut q = url.query_pairs_mut();
        q.extend_pairs([
            ("callback", "dr1005"),
            ("login_method", "1"),
            ("user_account", &format!(",0,{}{suffix}", a.username)),
            ("user_password", &a.password),
            (
                "wlan_user_ip",
                n.ipv4
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("等待网络地址"))?,
            ),
            ("wlan_user_ipv6", n.ipv6.as_deref().unwrap_or("")),
            ("wlan_user_mac", "000000000000"),
            ("jsVersion", "4.1.3"),
            ("terminal_type", "3"),
            ("lang", "zh-cn"),
            ("v", "9303"),
        ]);
    }
    Ok(url
        .as_str()
        .replace('+', "%20")
        .replace('*', "%2A")
        .replace("%7E", "~"))
}

/// 从裸 JSON 或 JSONP 包装中提取 JSON 数据。
///
/// 这是数据解析，不执行脚本：只截取第一个 `(` 和最后一个 `)` 之间的内容交给
/// `serde_json`。因此门户返回恶意 JavaScript 时不会被求值。
pub fn jsonp(body: &str) -> Result<serde_json::Value> {
    let text = body.trim();
    let payload = if text.starts_with('{') {
        text
    } else {
        let start = text
            .find('(')
            .ok_or_else(|| anyhow::anyhow!("门户响应格式无效"))?;
        let end = text
            .rfind(')')
            .filter(|e| *e > start)
            .ok_or_else(|| anyhow::anyhow!("门户响应格式无效"))?;
        &text[start + 1..end]
    };
    serde_json::from_str(payload).map_err(|_| anyhow::anyhow!("门户响应格式无效"))
}

/// 解释门户登录响应。
///
/// `status == 1` 和旧接口的“已经在线”都算成功；其他状态一律按账号、密码或
/// 运营商错误处理，而不是误报成网络传输失败，便于用户直接修正配置。
pub fn parse_login(body: &str) -> Result<String> {
    let value = jsonp(body)?;
    let msg = value["msg"].as_str().unwrap_or("");
    let ok_flag = value["status"].as_i64() == Some(1)
        || value["result"].as_i64() == Some(1)
        || value["result"].as_str() == Some("1");
    if ok_flag || msg.contains("已经在线") {
        Ok(if msg.contains("已经在线") {
            "账号已在线"
        } else {
            "登录成功"
        }
        .into())
    } else {
        bail!("认证失败，请核对账号、密码和运营商")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct OfflineDns(AtomicUsize);

    impl reqwest::dns::Resolve for OfflineDns {
        fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Err("offline".into()) })
        }
    }

    #[tokio::test]
    async fn only_builtin_probes_use_the_fake_ip_resolver() {
        let direct = Arc::new(OfflineDns::default());
        let probes = Arc::new(OfflineDns::default());
        let client = |dns| {
            reqwest::Client::builder()
                .no_proxy()
                .dns_resolver(dns)
                .build()
                .unwrap()
        };
        let portal = Portal {
            client: client(direct.clone()),
            probe_client: client(probes.clone()),
        };
        let account = Account {
            server_url: "http://portal.example".into(),
            ..Account::default()
        };
        let network = Network {
            ipv4: Some("127.0.0.1".into()),
            ..Network::default()
        };
        assert!(portal.login(&account, &network).await.is_err());
        assert!(portal.logout(&account.server_url).await.is_err());
        assert!(!portal.online(&[format!("{}?custom", PROBES[0])]).await);
        assert_eq!(probes.0.load(Ordering::Relaxed), 0);
        assert_eq!(direct.0.load(Ordering::Relaxed), 3);
        assert!(!portal.online(&PROBES.map(String::from)).await);
        assert_eq!(probes.0.load(Ordering::Relaxed), PROBES.len());
    }

    #[test]
    fn exact_portal_protocol() {
        for (isp, suffix) in [
            ("campus", ""),
            ("cucc", "@unicom"),
            ("cmcc", "@cmcc"),
            ("ctcc", "@telecom"),
        ] {
            let a = Account {
                username: "test".into(),
                password: "a b+*".into(),
                isp: isp.into(),
                ..Account::default()
            };
            let s = login_url(
                &a,
                &Network {
                    ipv4: Some("10.0.0.2".into()),
                    ..Network::default()
                },
            )
            .unwrap();
            let u = url::Url::parse(&s).unwrap();
            let q: std::collections::HashMap<_, _> = u.query_pairs().collect();
            assert_eq!(q["user_account"], format!(",0,test{suffix}"));
            assert_eq!(q["user_password"], "a b+*");
            assert!(s.contains("a%20b%2B%2A"));
            assert!(!q.contains_key("wlan_ac_ip"));
        }
    }
    #[test]
    fn jsonp_is_data_not_code() {
        assert!(parse_login("dr1005({\"status\":1});").is_ok());
        assert!(parse_login("dr1005({\"result\":\"1\"});").is_ok());
        assert!(parse_login("cb({\"status\":0,\"msg\":\"已经在线\"})").is_ok());
        assert!(parse_login("cb({\"status\":0})").is_err());
        assert!(parse_login("status:1").is_err());
    }
}
