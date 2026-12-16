//! 恢复流程和平台消息使用的异步日志 Sink。
//!
//! 恢复任务不能因为 SQLite 写入而阻塞，因此日志先进入有界通道，再由单独线程
//! 批量落盘。写入线程每次最多合并 64 条记录到一个事务；队列满时丢弃新日志
//! 并累计计数，随后写一条“省略 N 条”告警，而不是让队列无限增长。

use netmate_core::{
    journal::{JSON_EXPORT_HEADER, Journal, LogQuery, LogWrite, TEXT_EXPORT_HEADER},
    model::{Network, Snapshot, now},
};
use serde_json::{Map, Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, BufWriter, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
};

/// 跨恢复轮次保留的日志去重状态。
///
/// 定时心跳若网络与阶段完全未变，不应每 30 秒重复写入一条相同的 `online` 记录；
/// 只有阶段、网络身份、认证状态、联网可达性或尝试序号发生变化时才记录新日志。
#[derive(Default, Clone, PartialEq, Eq)]
pub struct LogTracker {
    pub phase: String,
    pub network_key: String,
    pub authenticated: bool,
    pub internet_reachable: bool,
    pub attempt: u32,
    pub message: String,
}

impl LogTracker {
    /// 判断一次快照变化是否应写入运行日志；若需要，更新内部游标并返回 `(level, source, message, data)`。
    pub fn record_transition(
        &mut self,
        snapshot: &Snapshot,
        trigger: &str,
    ) -> Option<(&'static str, &'static str, String, Value)> {
        let key = snapshot.network.key();
        let same_phase = self.phase == snapshot.phase;
        let same_net = self.network_key == key;
        let same_conn = self.authenticated == snapshot.authenticated
            && self.internet_reachable == snapshot.internet_reachable;
        let same_attempt = self.attempt == snapshot.attempt;

        // 稳态重复心跳直接静默：同一网络维持 online / offline / cooldown / paused 时不刷屏。
        if same_phase
            && same_net
            && same_conn
            && (snapshot.phase != "connecting" || same_attempt)
            && !(snapshot.phase == "failed" && self.message != snapshot.message)
        {
            return None;
        }

        let prev_phase = self.phase.clone();
        self.phase = snapshot.phase.clone();
        self.network_key = key;
        self.authenticated = snapshot.authenticated;
        self.internet_reachable = snapshot.internet_reachable;
        self.attempt = snapshot.attempt;
        self.message = snapshot.message.clone();

        let brief = network_brief(&snapshot.network);
        let (level, source, msg) = match snapshot.phase.as_str() {
            "online" => {
                let auth_recovered = matches!(prev_phase.as_str(), "authenticating" | "verifying")
                    && snapshot.authenticated;
                let src = if auth_recovered { "auth" } else { "network" };
                let text = if auth_recovered {
                    format!("校园网认证成功，外网已连通 · {brief}")
                } else if prev_phase.is_empty() {
                    format!("网络在线 · {brief}")
                } else if !same_net && !prev_phase.is_empty() {
                    format!("已切换并连通网络 · {brief}")
                } else {
                    format!("网络已恢复在线 · {brief}")
                };
                ("success", src, text)
            }
            "connecting" => {
                let target = if snapshot.message.is_empty() {
                    network_name(&snapshot.network)
                } else {
                    snapshot.message.clone()
                };
                let text = if snapshot.max_attempts > 1 {
                    format!(
                        "正在连接网络 · {target}（第 {}/{} 次尝试）",
                        snapshot.attempt.max(1),
                        snapshot.max_attempts
                    )
                } else {
                    format!("正在连接网络 · {target}")
                };
                ("info", "wifi", text)
            }
            "awaiting-address" => (
                "info",
                "wifi",
                format!(
                    "已关联无线网络，等待分配 IPv4 地址 · {}",
                    network_name(&snapshot.network)
                ),
            ),
            "authenticating" => ("info", "auth", format!("正在进行校园网门户认证 · {brief}")),
            "verifying" => (
                "info",
                "auth",
                format!("认证已提交，正在验证外网连通性 · {brief}"),
            ),
            "paused" => (
                "info",
                "auth",
                if snapshot.message.is_empty() {
                    "自动认证已暂停".into()
                } else {
                    snapshot.message.clone()
                },
            ),
            "cancelled" => (
                "warn",
                "network",
                if snapshot.message.is_empty() {
                    "自动恢复已停止".into()
                } else {
                    snapshot.message.clone()
                },
            ),
            "cooldown" => {
                let wait = snapshot
                    .next_retry_at
                    .map(|deadline| {
                        let secs = deadline
                            .saturating_sub(netmate_core::model::now())
                            .div_ceil(1000);
                        if secs >= 60 {
                            format!("，约 {} 分钟后重试", secs.div_ceil(60))
                        } else {
                            format!("，约 {secs} 秒后重试")
                        }
                    })
                    .unwrap_or_default();
                let count = snapshot.failures.len();
                let text = if count > 0 {
                    format!("全部 {count} 个候选网络均失败，进入重连冷却{wait}")
                } else {
                    format!("进入重连冷却{wait}")
                };
                ("warn", "network", text)
            }
            "failed" => {
                let detail = if snapshot.message.is_empty() {
                    "无法完成网络连接或认证".into()
                } else {
                    snapshot.message.clone()
                };
                ("error", "network", format!("网络恢复失败 · {detail}"))
            }
            "network-changed" => ("info", "wifi", format!("检测到网络切换 · {brief}")),
            "offline" => {
                let detail = if snapshot.message.is_empty() {
                    brief.clone()
                } else {
                    format!("{} · {brief}", snapshot.message)
                };
                ("warn", "network", format!("当前网络离线 · {detail}"))
            }
            other => (
                "info",
                "network",
                if snapshot.message.is_empty() {
                    other.to_string()
                } else {
                    format!("{other} · {}", snapshot.message)
                },
            ),
        };

        let mut data = Map::new();
        data.insert("trigger".into(), json!(trigger));
        data.insert("phase".into(), json!(snapshot.phase));
        if !prev_phase.is_empty() {
            data.insert("previousPhase".into(), json!(prev_phase));
        }
        data.insert("requiresAuth".into(), json!(snapshot.requires_auth));
        data.insert("authenticated".into(), json!(snapshot.authenticated));
        data.insert(
            "internetReachable".into(),
            json!(snapshot.internet_reachable),
        );
        if snapshot.max_attempts > 0 {
            data.insert(
                "attempt".into(),
                json!(format!("{}/{}", snapshot.attempt, snapshot.max_attempts)),
            );
        }
        if !snapshot.message.is_empty() {
            data.insert("statusMessage".into(), json!(snapshot.message));
        }
        let net = network_data(&snapshot.network);
        if !net.is_null() {
            data.insert("network".into(), net);
        }
        if !snapshot.failures.is_empty() {
            data.insert("failures".into(), json!(snapshot.failures));
        }

        Some((level, source, msg, Value::Object(data)))
    }
}

pub fn network_name(n: &Network) -> String {
    if let Some(ssid) = n.ssid.as_deref().filter(|s| !s.is_empty()) {
        ssid.to_string()
    } else if n.is_wired() {
        "有线网络".into()
    } else {
        "未连接 WiFi".into()
    }
}

pub fn band_name(freq: Option<i32>) -> Option<&'static str> {
    match freq? {
        5925.. => Some("6GHz"),
        4900..=5924 => Some("5GHz"),
        2400..=2500 => Some("2.4GHz"),
        _ => None,
    }
}

pub fn network_brief(n: &Network) -> String {
    let name = network_name(n);
    let mut parts = Vec::new();
    if let Some(ip) = n.ipv4.as_deref().filter(|s| !s.is_empty()) {
        parts.push(ip.to_string());
    }
    if let Some(band) = band_name(n.frequency) {
        parts.push(band.to_string());
    }
    if let Some(rssi) = n.rssi {
        parts.push(format!("{rssi} dBm"));
    }
    if let Some(speed) = n.link_speed.filter(|s| *s > 0) {
        parts.push(format!("{speed} Mbps"));
    }
    if parts.is_empty() {
        name
    } else {
        format!("{name} ({})", parts.join(" · "))
    }
}

pub fn network_data(n: &Network) -> Value {
    let mut m = Map::new();
    m.insert("enabled".into(), json!(n.enabled));
    if let Some(v) = &n.ssid {
        m.insert("ssid".into(), json!(v));
    }
    if let Some(v) = &n.bssid {
        m.insert("bssid".into(), json!(v));
    }
    if let Some(v) = &n.security {
        m.insert("security".into(), json!(v));
    }
    if let Some(v) = &n.ipv4 {
        m.insert("ipv4".into(), json!(v));
    }
    if let Some(v) = &n.ipv6 {
        m.insert("ipv6".into(), json!(v));
    }
    if let Some(v) = n.rssi {
        let percent = ((v + 100) * 100 / 60).clamp(0, 100);
        m.insert("rssi".into(), json!(format!("{v} dBm ({percent}%)")));
    }
    if let Some(v) = n.frequency {
        m.insert("frequencyMHz".into(), json!(v));
    }
    if let Some(v) = n.channel {
        m.insert("channel".into(), json!(v));
    }
    if let Some(v) = n.link_speed.filter(|s| *s > 0) {
        m.insert("linkSpeedMbps".into(), json!(v));
    }
    Value::Object(m)
}

pub fn export(
    journal: &Journal,
    directory: &Path,
    query: &LogQuery,
    format: &str,
) -> anyhow::Result<PathBuf> {
    let exports = directory.join("exports");
    fs::create_dir_all(&exports)?;
    let extension = if format == "json" { "json" } else { "txt" };

    // 完整写入后才发布新导出。写入失败时临时文件会被清理，旧导出仍可读取。
    let mut temporary = tempfile::NamedTempFile::new_in(&exports)?;
    journal.export(query, BufWriter::new(temporary.as_file_mut()), format)?;
    temporary.as_file().sync_all()?;
    let mut timestamp = now();
    let path = loop {
        let path = exports.join(format!("netmate-logs-{timestamp}.{extension}"));
        match temporary.persist_noclobber(&path) {
            Ok(_) => break path,
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                temporary = error.file;
                timestamp += 1;
            }
            Err(error) => return Err(error.error.into()),
        }
    };

    for entry in fs::read_dir(&exports)? {
        let entry = entry?;
        let previous = entry.path();
        if previous != path && entry.file_type()?.is_file() && is_managed_export(&previous) {
            fs::remove_file(previous)?;
        }
    }
    Ok(path)
}

fn is_managed_export(path: &Path) -> bool {
    let has_export_name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("netmate-logs-"))
        .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|byte| byte.is_ascii_digit()));
    if !has_export_name {
        return false;
    }
    // 旧版本也使用这些文件头。文件名碰巧相同的其他文件继续保留。
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    match path.extension().and_then(|value| value.to_str()) {
        Some("json") => {
            let mut header = [0; JSON_EXPORT_HEADER.len()];
            file.read_exact(&mut header).is_ok() && header == JSON_EXPORT_HEADER.as_bytes()
        }
        Some("txt") => {
            let mut line = String::new();
            if BufReader::new(file.take(256)).read_line(&mut line).is_err() || !line.ends_with('\n')
            {
                return false;
            }
            let mut fields = line.trim_end().split(" / ");
            let version = fields
                .next()
                .and_then(|value| value.strip_prefix(TEXT_EXPORT_HEADER));
            let platform = fields.next();
            let arch = fields.next();
            version.is_some_and(|version| {
                version.as_bytes().first().is_some_and(u8::is_ascii_digit) && version.contains('.')
            }) && matches!(platform, Some("linux" | "macos" | "windows"))
                && arch.is_some_and(|arch| !arch.is_empty())
                && fields.next().is_none()
        }
        _ => false,
    }
}

/// 生产者侧句柄。
///
/// 使用 `try_send` 是刻意设计：队列满时宁可丢弃日志并增加 `dropped`，
/// 也不能让网络恢复流程卡在 logger 上。
#[derive(Clone)]
pub struct Sink {
    tx: SyncSender<LogWrite>,
    dropped: Arc<AtomicUsize>,
}
impl Sink {
    /// 启动后台写入线程，并返回可克隆的生产者句柄。
    pub fn new(journal: Arc<Mutex<Journal>>, state: tokio::sync::watch::Sender<Snapshot>) -> Self {
        let (tx, rx) = sync_channel::<LogWrite>(128);
        let dropped = Arc::new(AtomicUsize::new(0));
        let count = dropped.clone();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut entries = vec![first];
                entries.extend(rx.try_iter().take(63));
                let skipped = count.swap(0, Ordering::Relaxed);
                if skipped > 0 {
                    entries.push(LogWrite {
                        level: "warn".into(),
                        source: "logging".into(),
                        message: format!("日志队列已满或写入失败，省略 {skipped} 条记录"),
                        data: Value::Null,
                    });
                }
                if journal.lock().unwrap().append_batch(&entries).is_err() {
                    count.fetch_add(entries.len() + skipped, Ordering::Relaxed);
                } else {
                    state.send_modify(|s| {
                        s.log_revision += 1;
                        s.sequence += 1;
                    });
                }
            }
        });
        Self { tx, dropped }
    }

    /// 写入一条结构化日志；超过 4 KiB 时在 UTF-8 字符边界截断。
    pub fn record(&self, level: &str, source: &str, message: &str, data: Value) {
        let mut message = message.to_string();
        if message.len() > 4096 {
            let mut end = 4096;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
        }
        let entry = LogWrite {
            level: level.to_string(),
            source: source.to_string(),
            message,
            data,
        };
        if self.tx.try_send(entry).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 兼容旧签名：默认写入 `network` 来源。
    pub fn write(&self, level: &str, message: &str) {
        self.record(level, "network", message, Value::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn online_snapshot(ssid: &str, ip: &str) -> Snapshot {
        Snapshot {
            phase: "online".into(),
            message: "互联网可达".into(),
            authenticated: true,
            internet_reachable: true,
            requires_auth: true,
            network: Network {
                enabled: true,
                ssid: Some(ssid.into()),
                ipv4: Some(ip.into()),
                rssi: Some(-55),
                frequency: Some(5200),
                link_speed: Some(433),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn tracker_suppresses_identical_heartbeat_polls() {
        let mut tracker = LogTracker::default();
        let s1 = online_snapshot("TUST", "10.48.2.193");
        let first = tracker.record_transition(&s1, "heartbeat");
        assert!(first.is_some());
        assert_eq!(first.unwrap().0, "success");

        // 连续重复心跳状态未变，不再刷屏
        assert!(tracker.record_transition(&s1, "heartbeat").is_none());

        // 切换到另一个 WiFi 时立即记录
        let s2 = online_snapshot("TUST-5G", "10.48.3.10");
        let switched = tracker.record_transition(&s2, "heartbeat");
        assert!(switched.is_some());
        assert!(switched.unwrap().2.contains("TUST-5G"));
    }
}
