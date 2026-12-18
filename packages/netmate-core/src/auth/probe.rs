//! TUN 可能把域名解析到 198.18.0.0/15，绑定物理网卡的请求却无法经过 TUN。
//! 仅当系统返回的 IPv4 全为这类地址时，才在原网卡上查询真实 A 记录。

use anyhow::{Result, ensure};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{Ipv4Addr, SocketAddr};

/// 使用未安装本解析器的直连客户端，避免 DNS 查询递归。
pub(super) struct ProbeResolver(pub(super) reqwest::Client);

impl Resolve for ProbeResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let client = self.0.clone();
        Box::pin(async move {
            let host = name.as_str();
            let system = tokio::net::lookup_host((host, 0)).await?;
            let addresses = match system_ipv4(system) {
                Some(addresses) => addresses,
                None => lookup_real_ipv4(&client, host).await?,
            };
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

fn is_fake(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [198, 18 | 19, _, _])
}

// 公共解析器不能把 HTTP 探测引向内网、回环地址或另一个虚拟地址。
fn usable_answer(ip: Ipv4Addr) -> bool {
    !is_fake(ip)
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224.., ..] | [100, 64..=127, ..] | [192, 0, 0, _]
        )
}

/// 没有 A 记录时保留空结果。混合应答优先使用系统返回的真实地址。
fn system_ipv4(addresses: impl Iterator<Item = SocketAddr>) -> Option<Vec<SocketAddr>> {
    let mut saw_fake = false;
    let mut real = Vec::new();
    for address in addresses {
        if let SocketAddr::V4(v4) = address {
            if is_fake(*v4.ip()) {
                saw_fake = true;
            } else {
                real.push(address);
            }
        }
    }
    (!saw_fake || !real.is_empty()).then_some(real)
}

async fn lookup_real_ipv4(client: &reqwest::Client, host: &str) -> Result<Vec<SocketAddr>> {
    // 直接访问带有 IP 证书的 HTTPS 端点，避免解析 DNS 服务器本身时再次得到 Fake-IP。
    let mut response = client
        .get("https://223.5.5.5/resolve")
        .query(&[("name", host), ("type", "A")])
        .send()
        .await?;
    ensure!(response.status() == 200, "探测域名查询失败");
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= 8192, "DNS 响应过长");
        bytes.extend_from_slice(&chunk);
    }
    parse_answer(host, &bytes)
}

fn parse_answer(host: &str, bytes: &[u8]) -> Result<Vec<SocketAddr>> {
    let reply: serde_json::Value = serde_json::from_slice(bytes)?;
    let question = &reply["Question"];
    ensure!(
        reply["Status"] == 0
            && reply["TC"] == false
            && question["type"] == 1
            && question["name"]
                .as_str()
                .is_some_and(|n| n.trim_end_matches('.') == host),
        "DNS 应答无效"
    );
    let mut addresses = Vec::new();
    for record in reply["Answer"].as_array().into_iter().flatten() {
        if record["type"] == 1
            && let Some(ip) = record["data"]
                .as_str()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
            && usable_answer(ip)
        {
            // 端口 0 让 reqwest 沿用原 URL 的端口和 Host。
            addresses.push(SocketAddr::from((ip, 0)));
        }
    }
    ensure!(!addresses.is_empty(), "DNS 未返回可用的探测地址");
    Ok(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_synthetic_ipv4_answers_trigger_public_dns() {
        let fake = SocketAddr::from(([198, 18, 0, 16], 0));
        let other = SocketAddr::from(([198, 19, 255, 255], 0));
        let v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0));
        assert_eq!(system_ipv4([fake, other, v6].into_iter()), None);
        assert_eq!(system_ipv4([v6].into_iter()), Some(vec![]));
        assert_eq!(system_ipv4(std::iter::empty()), Some(vec![]));
    }

    #[test]
    fn real_system_answers_take_priority_including_captive_portals() {
        let fake = SocketAddr::from(([198, 18, 0, 16], 0));
        for ip in [[198, 17, 255, 255], [198, 20, 0, 0], [10, 0, 0, 1]] {
            let real = SocketAddr::from((ip, 0));
            assert_eq!(system_ipv4([real].into_iter()), Some(vec![real]));
            assert_eq!(system_ipv4([fake, real].into_iter()), Some(vec![real]));
        }
    }

    fn answer() -> serde_json::Value {
        json!({
            "Status": 0, "TC": false,
            "Question": {"name": "probe.example.", "type": 1},
            "Answer": [
                {"type": 5, "data": "edge.example."},
                {"type": 1, "data": "1.2.3.4"},
                {"type": 1, "data": "198.18.0.1"},
                {"type": 1, "data": "10.0.0.1"},
                {"type": 1, "data": "127.0.0.1"},
                {"type": 1, "data": "169.254.1.1"},
                {"type": 1, "data": "invalid"},
                {"type": 1, "data": "4.3.2.1"}
            ]
        })
    }

    #[test]
    fn accepts_public_a_records_behind_cname_in_order() {
        let bytes = serde_json::to_vec(&answer()).unwrap();
        assert_eq!(
            parse_answer("probe.example", &bytes).unwrap(),
            vec![
                SocketAddr::from(([1, 2, 3, 4], 0)),
                SocketAddr::from(([4, 3, 2, 1], 0))
            ]
        );
    }

    #[test]
    fn rejects_unrelated_truncated_or_unusable_dns_replies() {
        for (key, bad) in [
            ("Question", json!({"name": "unrelated.example.", "type": 1})),
            ("TC", json!(true)),
            ("Status", json!(3)),
            ("Answer", json!([{"type": 1, "data": "198.19.0.1"}])),
            ("Answer", json!([])),
        ] {
            let mut reply = answer();
            reply[key] = bad;
            assert!(parse_answer("probe.example", &serde_json::to_vec(&reply).unwrap()).is_err());
        }
        assert!(parse_answer("probe.example", b"<html>login</html>").is_err());
    }
}
