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
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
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
            let _ = stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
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
