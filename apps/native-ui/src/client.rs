//! UI 侧 IPC 客户端与后台状态订阅。
//!
//! 整个界面只保留一条共享订阅。普通命令使用独立的短连接，因此导出大量日志
//! 不会阻塞状态推送。若 socket/pipe 连接失败，客户端会启动同目录的
//! `netmate-agent --background`，并短暂等待其开始监听。

use netmate_ipc::{dto::Network, ipc, protocol::*};
use serde_json::Value;
use std::time::Duration;
pub enum Event {
    Reply(Command, Value),
    State(Value),
    /// The failed command, or `None` when the state subscription was lost.
    Error(Option<Command>, String),
}
/// The config list `field`, created empty when the config lacks it. The agent
/// validates the saved result, so an edit never aborts the UI on an odd config.
pub fn list<'a>(config: &'a mut Value, field: &str) -> &'a mut Vec<Value> {
    if !config[field].is_array() {
        config[field] = Value::Array(Vec::new());
    }
    config[field]
        .as_array_mut()
        .expect("array was just ensured")
}

/// Group roaming access points by name and security, with the strongest first.
pub fn group_scans(scan: &[Value]) -> Vec<Vec<Network>> {
    let mut networks: Vec<Network> = scan
        .iter()
        .filter_map(|value| serde_json::from_value(value.clone()).ok())
        .filter(|network: &Network| network.ssid.as_ref().is_some_and(|ssid| !ssid.is_empty()))
        .collect();
    networks.sort_by_key(|network| std::cmp::Reverse(network.rssi));

    let mut groups: Vec<Vec<Network>> = Vec::new();
    let mut indices = std::collections::HashMap::new();
    for network in networks {
        let key = (
            network.ssid.clone(),
            network.security.as_deref().map(netmate_ipc::security),
        );
        let index = *indices.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push(network);
    }
    groups
}

/// Bounds one request so a stalled agent call cannot hold a permit forever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
async fn request(command: Command) -> anyhow::Result<Value> {
    tokio::time::timeout(REQUEST_TIMEOUT, ipc::request(command))
        .await
        .map_err(|_| anyhow::anyhow!("后台响应超时"))?
}
/// Lets UI-side workers, such as the appearance writer, report into the event stream.
static LOCAL: std::sync::OnceLock<async_channel::Sender<Event>> = std::sync::OnceLock::new();
/// Reports a failure that belongs to no agent command; the UI shows it as feedback.
pub fn report(message: String) {
    if let Some(events) = LOCAL.get() {
        let _ = events.try_send(Event::Error(None, message));
    }
}

/// 启动 UI 侧 IPC 工作线程，返回命令发送端和事件接收端。
///
/// 工作线程内部拥有 current-thread Tokio runtime；界面代码保持同步，
/// 只通过 channel 收发事件，不会在绘制线程上直接等待网络或后台响应。
pub fn start() -> (
    async_channel::Sender<Command>,
    async_channel::Receiver<Event>,
) {
    let (tx, rx) = async_channel::bounded::<Command>(8);
    let (events, output) = async_channel::bounded(16);
    let _ = LOCAL.set(events.clone());
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            if ipc::connect().await.is_err() {
                if let Ok(exe) = std::env::current_exe() {
                    let agent = exe.with_file_name(if cfg!(windows) {
                        "netmate-agent.exe"
                    } else {
                        "netmate-agent"
                    });
                    let _ = std::process::Command::new(agent)
                        .arg("--background")
                        .spawn();
                }
                for _ in 0..50 {
                    if ipc::connect().await.is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            let push = events.clone();
            // 订阅循环：后台重启后自动重连；重连成功时再读一次配置，
            // 因为新后台可能持有比界面缓存更新的 revision。
            let subscription = tokio::spawn(async move {
                // lost 保证一次断线只触发一次配置回读；否则重连期间的每个快照
                // 都可能重复请求配置，放大 IPC 压力。
                let mut lost = false;
                loop {
                    let result = async {
                        let mut stream = ipc::connect().await?;
                        ipc::write_frame(&mut stream, &Request::new(Command::Subscribe)).await?;
                        loop {
                            let r: Response = ipc::read_frame(&mut stream).await?;
                            if let Some(v) = r.result {
                                // 这里是等待发送而不是丢弃：界面稍慢时保留最新快照；
                                // 后台同时对订阅者做背压限制，避免慢界面无限占用内存。
                                if push.send(Event::State(v)).await.is_err() {
                                    return Ok::<(), anyhow::Error>(());
                                }
                                if lost {
                                    lost = false;
                                    if let Ok(value) = request(Command::Config).await {
                                        let _ =
                                            push.send(Event::Reply(Command::Config, value)).await;
                                    }
                                }
                            }
                        }
                    }
                    .await;
                    if let Err(error) = result
                        && !lost
                    {
                        lost = true;
                        let _ = push.send(Event::Error(None, error.to_string())).await;
                    }
                    if push.is_closed() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            });
            let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
            // 普通命令是独立的短请求。许可闸门限制同时连接数，避免连续点击
            // 创建无上限连接；超过并发上限时返回错误，而不是静默丢弃。
            let mut jobs = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _ = jobs.join_next(), if !jobs.is_empty() => {},
                    command = rx.recv() => {
                        let Ok(command) = command else { break };
                        let Ok(permit) = gate.clone().try_acquire_owned() else {
                            let _ = events
                                .send(Event::Error(Some(command), "操作进行中，请稍后重试".into()))
                                .await;
                            continue;
                        };
                        let events = events.clone();
                        jobs.spawn(async move {
                            let _permit = permit;
                            let refresh = matches!(command, Command::Login | Command::Logout);
                            let event = match request(command.clone()).await {
                                Ok(value) => Event::Reply(command, value),
                                Err(error) => Event::Error(Some(command), error.to_string()),
                            };
                            let _ = events.send(event).await;
                            if refresh && let Ok(value) = request(Command::Config).await {
                                let _ = events.send(Event::Reply(Command::Config, value)).await;
                            }
                        });
                    }
                }
            }
            jobs.abort_all();
            subscription.abort();
        });
    });
    (tx, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scan_groups_keep_strongest_representative_and_other_addresses() {
        let groups = group_scans(&[
            json!({"ssid": "Campus", "security": "WPA2-PSK", "bssid": "00:00:00:00:00:01", "rssi": -74}),
            json!({"ssid": "Campus", "security": "open", "rssi": -60}),
            json!({"ssid": "Campus", "security": "wpa2", "bssid": "00:00:00:00:00:02", "rssi": -42}),
            json!({"ssid": "Guest", "security": "open"}),
            json!({"ssid": "", "rssi": -20}),
        ]);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0].bssid.as_deref(), Some("00:00:00:00:00:02"));
        assert_eq!(groups[0][1].bssid.as_deref(), Some("00:00:00:00:00:01"));
        assert_eq!(groups[1][0].security.as_deref(), Some("open"));
        assert_eq!(groups[2][0].ssid.as_deref(), Some("Guest"));
    }
}
