//! 编译期平台适配器选择。
//!
//! 代理其他模块只依赖 `Platform` 和 `native_snapshot`。本模块根据目标系统
//! 选择 Linux/Windows/macOS 实现；启用 `test-driver` 时则换成可控测试夹具，
//! 让 UI 自动化不触碰真实无线硬件。

use anyhow::Result;
use netmate_core::{
    model::{Network, WifiRule},
    recovery::Wifi,
};
#[cfg(all(target_os = "linux", not(feature = "test-driver")))]
#[path = "linux.rs"]
mod imp;
#[cfg(all(target_os = "windows", not(feature = "test-driver")))]
#[path = "windows.rs"]
mod imp;
#[cfg(all(target_os = "macos", not(feature = "test-driver")))]
#[path = "macos.rs"]
mod imp;
#[cfg(feature = "test-driver")]
#[path = "fixture.rs"]
mod imp;
pub use imp::Platform;

/// 把平台 crate 的可选 DTO 转成核心 `Network` 结构。
///
/// 关联过程中暂时没有 IPv4 是正常现象，这里保留空值，由恢复状态机决定等待，
/// 不能在这里直接报错。
#[cfg(not(feature = "test-driver"))]
pub fn native_snapshot() -> Network {
    let wifi = netmate_platform::current_wifi();
    let info = netmate_platform::network_info();
    Network {
        enabled: true,
        ssid: wifi.as_ref().and_then(|w| w.ssid.clone()),
        bssid: wifi.as_ref().and_then(|w| w.bssid.clone()),
        security: wifi.as_ref().and_then(|w| w.security.clone()),
        rssi: wifi.as_ref().and_then(|w| w.rssi),
        frequency: wifi.as_ref().and_then(|w| w.frequency),
        channel: wifi.as_ref().and_then(|w| w.channel),
        link_speed: wifi.as_ref().and_then(|w| w.link_speed),
        ipv4: info.as_ref().and_then(|i| i.ipv4.clone()),
        ipv6: info.and_then(|i| i.ipv6),
    }
}

/// 把 MHz 频率换算成常用信道号；未知频段返回 0。
#[cfg(all(target_os = "linux", not(feature = "test-driver")))]
pub fn channel(f: i32) -> i32 {
    match f {
        2484 => 14,
        2412..=2472 => (f - 2407) / 5,
        5935 => 2,
        5955..=7115 => (f - 5950) / 5,
        5000..=5900 => (f - 5000) / 5,
        _ => 0,
    }
}

/// 在支持托盘的平台启动托盘实现。
///
/// macOS 的菜单栏由 Swift 的 `netmate-host` 负责，因此这里返回一个永不完成
/// 的任务，保持调用方接口一致但不重复创建托盘。
#[cfg(not(target_os = "linux"))]
pub fn start_tray(
    calls: tokio::sync::mpsc::Sender<crate::Call>,
    state: tokio::sync::watch::Receiver<netmate_core::model::Snapshot>,
) -> tokio::task::JoinHandle<()> {
    #[cfg(target_os = "windows")]
    {
        crate::win_tray::start(calls, state)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (calls, state);
        tokio::spawn(async { std::future::pending::<()>().await })
    }
}
