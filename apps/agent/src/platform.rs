//! Compile-time platform adapter selection.
//!
//! The rest of the agent talks only to `Platform` and `native_snapshot`. This
//! module chooses the implementation for the target OS, or the controlled
//! fixture when the `test-driver` feature is enabled.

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

/// Converts the platform crate's optional DTOs into the core `Network` shape.
/// A missing IPv4 is normal during association and is not treated as an error.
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

/// Maps a WiFi frequency in MHz to a conventional channel number.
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

/// Starts a tray implementation on platforms that have one. macOS is handled by
/// the Swift menu-bar host and therefore returns a never-completing task here.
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
