//! 不依赖 Node、JavaScript 或 GUI 运行时的系统网络快照。
//!
//! 每个平台模块提供两个阻塞查询，并在系统支持时提供事件监听：
//! - [`current_wifi`]：当前关联的 SSID/BSSID/安全类型和链路信息；
//! - [`network_info`]：活动路径的 IPv4/IPv6/MAC/网关/DNS；
//! - `watch_network`（Linux/Windows）：关联或链路状态变化时回调通知。
//!
//! Linux 直接读 nl80211/netlink，Windows 使用 Native WiFi，macOS 使用 CoreWLAN。
//! 后台把三者统一成 [`NativeWifiInfo`] 和 [`NativeNetworkInfo`]，恢复状态机
//! 因此不需要知道底层系统差异。
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "linux")]
pub use linux::{current_wifi, network_info};
#[cfg(target_os = "macos")]
pub use macos::{current_wifi, network_info};
#[cfg(target_os = "windows")]
pub use windows::{current_wifi, network_info};
pub type NetworkCallback = Arc<dyn Fn() + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub struct Error(String);
#[derive(Debug)]
pub enum Status {
    GenericFailure,
}
impl Error {
    pub fn new(_: Status, text: impl Into<String>) -> Self {
        Self(text.into())
    }
    pub fn from_reason(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Error {}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeWifiInfo {
    /// 接口关闭或权限不足时为空；权限不足通常发生在 macOS 未授权定位服务时。
    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub rssi: Option<i32>,
    pub link_speed: Option<i32>,
    pub channel: Option<i32>,
    pub frequency: Option<i32>,
    pub security: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeNetworkInfo {
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub mac: Option<String>,
    pub gateway: Option<String>,
    pub dns: Option<Vec<String>>,
    pub subnet_mask: Option<String>,
}
