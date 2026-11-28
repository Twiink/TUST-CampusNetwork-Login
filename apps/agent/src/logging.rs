//! 恢复流程和平台消息使用的异步日志 Sink。
//!
//! 恢复任务不能因为 SQLite 写入而阻塞，因此日志先进入有界通道，再由单独线程
//! 批量落盘。写入线程每次最多合并 64 条记录到一个事务；队列满时丢弃新日志
//! 并累计计数，随后写一条“省略 N 条”告警，而不是让队列无限增长。

use netmate_core::{
    journal::{Journal, LogWrite},
    model::Snapshot,
};
use serde_json::Value;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc::{SyncSender, sync_channel},
};

/// 生产者侧句柄。
///
/// 使用 `try_send` 是刻意设计：队列满时宁可丢弃日志并增加 `dropped`，
/// 也不能让网络恢复流程卡在 logger 上。
#[derive(Clone)]
pub struct Sink {
    tx: SyncSender<(String, String)>,
    dropped: Arc<AtomicUsize>,
}
impl Sink {
    /// 启动后台写入线程，并返回可克隆的生产者句柄。
    pub fn new(journal: Arc<Mutex<Journal>>, state: tokio::sync::watch::Sender<Snapshot>) -> Self {
        let (tx, rx) = sync_channel::<(String, String)>(128);
        let dropped = Arc::new(AtomicUsize::new(0));
        let count = dropped.clone();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut batch = vec![first];
                batch.extend(rx.try_iter().take(63));
                let mut entries: Vec<_> = batch
                    .into_iter()
                    .map(|(level, message)| LogWrite {
                        level,
                        message,
                        source: "network".into(),
                        data: Value::Null,
                    })
                    .collect();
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

    /// 写入一条消息；超过 4 KiB 时在 UTF-8 字符边界截断。
    ///
    /// 入队前截断可以限制队列内存上限；即使某个平台错误携带了巨大正文，
    /// 也不会把 128 条队列槽位全部撑满。
    pub fn write(&self, level: &str, message: &str) {
        let mut message = message.to_string();
        if message.len() > 4096 {
            let mut end = 4096;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
        }
        if self.tx.try_send((level.to_string(), message)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
