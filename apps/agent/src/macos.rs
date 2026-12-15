//! macOS 平台适配器。
//!
//! CoreWLAN 查询和关联位于 `netmate-platform`；本模块负责 macOS 特有生命周期：
//! - 启动并监督 Swift 菜单栏宿主；
//! - 用互斥锁串行化关联请求；
//! - 为登录自启写入 LaunchAgent plist。
//!
//! 通知由 Swift 宿主根据快照发出，因此这里的 `notify` 是刻意留空，
//! 避免同一事件既从后台弹一次、又从菜单栏弹一次。

use super::*;
#[derive(Clone)]
pub struct Platform {
    connection: std::sync::Arc<tokio::sync::Mutex<()>>,
}
impl Platform {
    pub async fn new() -> Result<Self> {
        Ok(Self {
            connection: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        })
    }
    pub async fn watch(&self, _events: tokio::sync::mpsc::Sender<()>) -> Result<()> {
        let exe = std::env::current_exe()?.with_file_name("netmate-host");
        let mut host = tokio::process::Command::new(exe)
            .kill_on_drop(true)
            .spawn()?;
        host.wait().await?;
        anyhow::bail!("macOS 原生菜单栏宿主已退出")
    }
    pub async fn notify(&self, _title: &str, _message: &str) {}
    pub fn autostart(&self, enabled: bool) -> Result<()> {
        let dir = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("用户目录不可用"))?
            .join("Library/LaunchAgents");
        let file = dir.join("com.netmate.native.plist");
        if !enabled {
            if !file.exists() {
                return Ok(());
            }
            let uid = unsafe { libc::geteuid() };
            let _ = std::process::Command::new("/bin/launchctl")
                .args(["bootout", &format!("gui/{uid}/com.netmate.native")])
                .status();
            std::fs::remove_file(file)?;
            return Ok(());
        }
        std::fs::create_dir_all(&dir)?;
        let exe = std::env::current_exe()?
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        netmate_core::store::atomic_write(&file,format!(r#"<?xml version="1.0"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>Label</key><string>com.netmate.native</string><key>ProgramArguments</key><array><string>{exe}</string><string>--background</string></array><key>RunAtLoad</key><true/></dict></plist>"#).as_bytes())
    }
}
impl Wifi for Platform {
    async fn snapshot(&self) -> Result<Network> {
        Ok(tokio::task::spawn_blocking(|| {
            let mut network = super::native_snapshot();
            network.enabled = netmate_platform::macos::wifi_enabled();
            network
        })
        .await?)
    }
    async fn scan(&self) -> Result<Vec<Network>> {
        Ok(
            tokio::task::spawn_blocking(netmate_platform::macos::scan_wifi)
                .await??
                .into_iter()
                .map(|w| Network {
                    enabled: true,
                    ssid: w.ssid,
                    bssid: w.bssid,
                    security: w.security,
                    rssi: w.rssi,
                    frequency: w.frequency,
                    channel: w.channel,
                    link_speed: w.link_speed,
                    ..Network::default()
                })
                .collect(),
        )
    }
    async fn connect(&self, rule: &WifiRule) -> Result<()> {
        let rule = rule.clone();
        // 把串行锁的所有权移进阻塞任务：即使等待方被取消，锁也只会在真正的
        // CoreWLAN 关联调用结束后释放，避免两个连接操作互相覆盖。
        let serial = self.connection.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _serial = serial;
            netmate_platform::macos::connect_wifi(
                &rule.ssid,
                &rule.password,
                rule.bssid.as_deref(),
                rule.security.as_deref(),
            )
        })
        .await??;
        Ok(())
    }
}
