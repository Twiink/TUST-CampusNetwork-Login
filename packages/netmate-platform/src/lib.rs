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
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket},
    sync::Arc,
};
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

/// TUST 校园网门户默认探测目标（仅用于内核路由选路，不发送实际 UDP 数据包）。
pub const DEFAULT_PORTAL_TARGET: &str = "10.10.102.50:801";

/// 判断 IPv4 地址是否为可用于校园网/外网通信的单播地址（排除回环、未指定、APIPA 169.254/16 等）。
pub fn is_usable_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
}

/// 判断 IPv6 地址是否为非回环、非链路本地（`fe80::/10`）的可用单播地址。
pub fn is_usable_ipv6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    let is_unicast_link_local = (seg0 & 0xffc0) == 0xfe80;
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() && !is_unicast_link_local
}

/// 利用操作系统路由表查询通往目标地址的本地出站 IPv4（不发包，天然兼容有线/无线多网卡）。
pub fn route_ipv4(target: &str) -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if is_usable_ipv4(ip) => Some(ip.to_string()),
        _ => None,
    }
}

/// 优先按校园网门户路由选出本机出站 IPv4；若校园网路由不可用则回退到公网路由。
pub fn default_route_ipv4() -> Option<String> {
    route_ipv4(DEFAULT_PORTAL_TARGET).or_else(|| route_ipv4("223.5.5.5:53"))
}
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

#[cfg(test)]
mod common_tests {
    use super::*;

    #[test]
    fn filters_loopback_apipa_and_link_local_addresses() {
        assert!(!is_usable_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_usable_ipv4(Ipv4Addr::new(0, 0, 0, 0)));
        assert!(!is_usable_ipv4(Ipv4Addr::new(169, 254, 12, 34)));
        assert!(is_usable_ipv4(Ipv4Addr::new(10, 59, 16, 97)));
        assert!(is_usable_ipv4(Ipv4Addr::new(192, 168, 1, 10)));

        assert!(!is_usable_ipv6("::1".parse().unwrap()));
        assert!(!is_usable_ipv6("::".parse().unwrap()));
        assert!(!is_usable_ipv6("fe80::1".parse().unwrap()));
        assert!(!is_usable_ipv6("febf::1234".parse().unwrap()));
        assert!(is_usable_ipv6("2001:da8::7".parse().unwrap()));
    }
}
