//! 恢复流程和平台消息使用的异步日志 Sink。
//!
//! 恢复任务不能因为 SQLite 写入而阻塞，因此日志先进入有界通道，再由单独线程
//! 批量落盘。写入线程每次最多合并 64 条记录到一个事务；队列满时丢弃新日志
//! 并累计计数，随后写一条“省略 N 条”告警，而不是让队列无限增长。

use netmate_core::{
    journal::{JSON_EXPORT_HEADER, Journal, LogQuery, LogWrite, TEXT_EXPORT_HEADER},
    model::{Snapshot, now},
};
use serde_json::Value;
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
