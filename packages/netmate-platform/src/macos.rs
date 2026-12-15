#![cfg(target_os = "macos")]
//! macOS CoreWLAN 快照与关联。
//!
//! 通过 Objective-C 绑定使用 CoreWLAN，让 Rust 后台读取到与 Swift 菜单栏宿主
//! 相同的接口数据。事件代理位于 `apps/macos/Sources/NetMateHost`；本模块只暴露
//! 同步查询和恢复引擎调用的关联函数。
//!
//! 新版 macOS 读取 SSID 需要定位服务授权。`scan_wifi` 的错误信息会明确提示
//! 检查该权限，而不是返回难以排查的通用失败。
use crate::{
    Error, NativeNetworkInfo, NativeWifiInfo, Result, default_route_ipv4, is_usable_ipv4,
    is_usable_ipv6,
};
use objc2_core_wlan::{CWChannelBand, CWSecurity, CWWiFiClient};
use std::collections::HashMap;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};

pub fn scan_wifi() -> Result<Vec<NativeWifiInfo>> {
    unsafe {
        let client = CWWiFiClient::sharedWiFiClient();
        let interface = client
            .interface()
            .ok_or_else(|| Error::from_reason("WiFi interface unavailable"))?;
        let networks = interface.scanForNetworksWithSSID_error(None).map_err(|_| {
            Error::from_reason("WiFi scan denied; check Location Services permission")
        })?;
        let mut result = Vec::new();
        for network in networks.iter() {
            let Some(ssid) = network.ssid().map(|value| value.to_string()) else {
                continue;
            };
            if ssid.is_empty() {
                continue;
            }
            let security = [
                CWSecurity::WPA3Enterprise,
                CWSecurity::WPA2Enterprise,
                CWSecurity::WPAEnterprise,
                CWSecurity::DynamicWEP,
                CWSecurity::WEP,
                CWSecurity::WPA3Transition,
                CWSecurity::WPA3Personal,
                CWSecurity::WPA2Personal,
                CWSecurity::WPAPersonal,
                CWSecurity::OWETransition,
                CWSecurity::OWE,
                CWSecurity::None,
            ]
            .into_iter()
            .find(|security| network.supportsSecurity(*security))
            .map(security_name)
            .unwrap_or("Unknown");
            result.push(NativeWifiInfo {
                ssid: Some(ssid),
                bssid: network.bssid().map(|value| value.to_string()),
                rssi: Some(network.rssiValue() as i32),
                link_speed: None,
                channel: None,
                frequency: None,
                security: Some(security.into()),
            });
        }
        Ok(result)
    }
}

const AF_INET_MACOS: u8 = 2;
const AF_INET6_MACOS: u8 = 30;
const AF_LINK_MACOS: u8 = 18;
const RTF_UP: i32 = 0x1;
const RTF_GATEWAY: i32 = 0x2;
const RTAX_DST: i32 = 0;
const RTAX_GATEWAY: i32 = 1;
const RTA_DST: i32 = 1;
const RTA_GATEWAY: i32 = 0x2;

fn channel_to_frequency(channel: i32, band: CWChannelBand) -> Option<i32> {
    match band {
        CWChannelBand::Band2GHz => match channel {
            1..=13 => Some(2407 + channel * 5),
            14 => Some(2484),
            _ => None,
        },
        CWChannelBand::Band5GHz => match channel {
            1..=200 => Some(5000 + channel * 5),
            _ => None,
        },
        CWChannelBand::Band6GHz => match channel {
            2 => Some(5935),
            1..=233 => Some(5950 + channel * 5),
            _ => None,
        },
        _ => match channel {
            1..=13 => Some(2407 + channel * 5),
            14 => Some(2484),
            32..=177 => Some(5000 + channel * 5),
            _ => None,
        },
    }
}

fn security_name(security: CWSecurity) -> &'static str {
    match security {
        CWSecurity::None => "Open",
        CWSecurity::WEP | CWSecurity::DynamicWEP => "WEP",
        CWSecurity::WPAPersonal => "WPA",
        CWSecurity::WPAPersonalMixed | CWSecurity::WPA2Personal | CWSecurity::Personal => "WPA2",
        CWSecurity::WPA3Personal => "WPA3",
        CWSecurity::WPA3Transition => "WPA2/WPA3",
        CWSecurity::WPAEnterprise
        | CWSecurity::WPAEnterpriseMixed
        | CWSecurity::WPA2Enterprise
        | CWSecurity::WPA3Enterprise
        | CWSecurity::Enterprise => "Enterprise",
        CWSecurity::OWE | CWSecurity::OWETransition => "OWE",
        _ => "Unknown",
    }
}

pub fn current_wifi() -> Option<NativeWifiInfo> {
    unsafe {
        let client = CWWiFiClient::sharedWiFiClient();
        let interface = client.interface()?;

        let ssid = interface.ssid()?.to_string();
        if ssid.is_empty() {
            return None;
        }

        let rssi = i32::try_from(interface.rssiValue()).ok();
        let (channel, frequency) = interface
            .wlanChannel()
            .map(|ch| {
                let number = i32::try_from(ch.channelNumber()).ok().filter(|n| *n > 0);
                let freq = number.and_then(|n| channel_to_frequency(n, ch.channelBand()));
                (number, freq)
            })
            .unwrap_or((None, None));
        let bssid = interface.bssid().map(|value| value.to_string());
        let security = interface.security();

        Some(NativeWifiInfo {
            ssid: Some(ssid),
            bssid,
            rssi,
            link_speed: None,
            channel,
            frequency,
            security: Some(security_name(security).into()),
        })
    }
}

pub fn network_info() -> Option<NativeNetworkInfo> {
    let wifi_name = unsafe {
        CWWiFiClient::sharedWiFiClient()
            .interface()
            .and_then(|iface| iface.interfaceName())
            .map(|name| name.to_string())
    };
    let (mut ipv4, mut ipv6, mut mac, mut subnet_mask) = match wifi_name.as_deref() {
        Some(name) => read_interfaces(Some(name)),
        None => (None, None, None, None),
    };
    // WiFi 未关联或无可用 IPv4 时（如 Mac mini/扩展坞有线网），按内核路由表选出活动接口。
    if ipv4.is_none() {
        let (r_v4, r_v6, r_mac, r_mask) = read_interfaces(None);
        if r_v4.is_some() {
            ipv4 = r_v4;
            ipv6 = r_v6;
            mac = r_mac;
            subnet_mask = r_mask;
        } else if let Some(routed) = default_route_ipv4() {
            ipv4 = Some(routed);
        }
    }
    let gateway = read_default_gateway();
    let dns = read_dns();
    if ipv4.is_none()
        && ipv6.is_none()
        && mac.is_none()
        && gateway.is_none()
        && subnet_mask.is_none()
        && dns.is_empty()
    {
        return None;
    }
    Some(NativeNetworkInfo {
        ipv4,
        ipv6,
        mac,
        gateway,
        dns: (!dns.is_empty()).then_some(dns),
        subnet_mask,
    })
}

struct IfaddrsList {
    ptr: *mut libc::ifaddrs,
}

impl Drop for IfaddrsList {
    fn drop(&mut self) {
        unsafe { libc::freeifaddrs(self.ptr) };
    }
}

fn read_interfaces(
    preferred_name: Option<&str>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut ptr: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ptr) } != 0 || ptr.is_null() {
        return (None, None, None, None);
    }
    let list = IfaddrsList { ptr };
    interface_addresses(list.ptr, preferred_name)
}

fn interface_addresses(
    head: *const libc::ifaddrs,
    preferred_name: Option<&str>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let target_name: Option<String> = if let Some(name) = preferred_name {
        Some(name.to_string())
    } else {
        let route_ip = default_route_ipv4();
        let mut matched = None;
        let mut campus_fallback = None;
        let mut cursor = head;
        while !cursor.is_null() {
            let entry = unsafe { &*cursor };
            cursor = entry.ifa_next;
            if entry.ifa_name.is_null()
                || entry.ifa_addr.is_null()
                || (entry.ifa_flags & (libc::IFF_UP as u32)) == 0
            {
                continue;
            }
            let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy() };
            if name == "lo0" || name.starts_with("utun") || name.starts_with("bridge") {
                continue;
            }
            let family = unsafe { *entry.ifa_addr }.sa_family;
            let length = unsafe { *entry.ifa_addr }.sa_len as usize;
            if family == AF_INET_MACOS && length >= std::mem::size_of::<libc::sockaddr_in>() {
                let addr = unsafe { &*(entry.ifa_addr.cast::<libc::sockaddr_in>()) };
                let ip = Ipv4Addr::from(addr.sin_addr.s_addr.to_ne_bytes());
                if !is_usable_ipv4(ip) {
                    continue;
                }
                let text = ip.to_string();
                if route_ip.as_deref() == Some(text.as_str()) {
                    matched = Some(name.into_owned());
                    break;
                }
                if campus_fallback.is_none() && ip.octets()[0] == 10 {
                    campus_fallback = Some(name.into_owned());
                }
            }
        }
        matched.or(campus_fallback)
    };
    let Some(target_name) = target_name else {
        return (None, None, None, None);
    };

    let mut ipv4 = None;
    let mut ipv6 = None;
    let mut mac = None;
    let mut mac_by_interface: HashMap<String, String> = HashMap::new();
    let mut mask = None;
    let mut selected_name = None;
    let mut cursor = head;
    while !cursor.is_null() {
        let entry = unsafe { &*cursor };
        cursor = entry.ifa_next;
        let name = if entry.ifa_name.is_null() {
            continue;
        } else {
            unsafe { std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy() }
        };
        if name != target_name || entry.ifa_addr.is_null() {
            continue;
        }

        let family = unsafe { *entry.ifa_addr }.sa_family;
        let length = unsafe { *entry.ifa_addr }.sa_len as usize;
        if family == AF_INET_MACOS
            && ipv4.is_none()
            && length >= std::mem::size_of::<libc::sockaddr_in>()
        {
            let addr = unsafe { &*(entry.ifa_addr.cast::<libc::sockaddr_in>()) };
            let ip = Ipv4Addr::from(addr.sin_addr.s_addr.to_ne_bytes());
            if is_usable_ipv4(ip) {
                ipv4 = Some(ip.to_string());
                selected_name = Some(name.clone());
                if !entry.ifa_netmask.is_null()
                    && unsafe { *entry.ifa_netmask }.sa_len as usize
                        >= std::mem::size_of::<libc::sockaddr_in>()
                {
                    let netmask = unsafe { &*(entry.ifa_netmask.cast::<libc::sockaddr_in>()) };
                    mask = Some(Ipv4Addr::from(netmask.sin_addr.s_addr.to_ne_bytes()).to_string());
                }
            }
        } else if family == AF_LINK_MACOS && length >= std::mem::size_of::<libc::sockaddr_dl>() {
            let addr = unsafe { &*(entry.ifa_addr.cast::<libc::sockaddr_dl>()) };
            let offset = usize::from(addr.sdl_nlen).min(addr.sdl_data.len());
            if addr.sdl_alen >= 6 && offset + 6 <= addr.sdl_data.len() {
                let bytes = &addr.sdl_data[offset..offset + 6];
                mac_by_interface.insert(
                    name.to_string(),
                    format!(
                        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                        bytes[0] as u8,
                        bytes[1] as u8,
                        bytes[2] as u8,
                        bytes[3] as u8,
                        bytes[4] as u8,
                        bytes[5] as u8
                    ),
                );
            }
        } else if family == AF_INET6_MACOS
            && ipv6.is_none()
            && length >= std::mem::size_of::<libc::sockaddr_in6>()
        {
            let addr = unsafe { &*(entry.ifa_addr.cast::<libc::sockaddr_in6>()) };
            let ip = Ipv6Addr::from(addr.sin6_addr.s6_addr);
            if is_usable_ipv6(ip) {
                ipv6 = Some(ip.to_string());
            }
        }
    }
    // AF_LINK 条目可能先于 AF_INET 出现；按选中的 IPv4 接口名回查 MAC。
    if let Some(selected) = selected_name {
        mac = mac_by_interface.get(&*selected).cloned();
    }
    (ipv4, ipv6, mac, mask)
}

fn read_default_gateway() -> Option<String> {
    let mut size = 0;
    if unsafe {
        libc::sysctl(
            [libc::CTL_NET, libc::AF_ROUTE, 0, 0, libc::NET_RT_DUMP, 0].as_mut_ptr(),
            6,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }

    let mut buffer = vec![0u8; size];
    let result = unsafe {
        libc::sysctl(
            [libc::CTL_NET, libc::AF_ROUTE, 0, 0, libc::NET_RT_DUMP, 0].as_mut_ptr(),
            6,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    buffer.truncate(size);
    parse_default_gateway(&buffer)
}

fn parse_default_gateway(bytes: &[u8]) -> Option<String> {
    let mut offset = 0;
    while offset + std::mem::size_of::<libc::rt_msghdr>() <= bytes.len() {
        let header = unsafe {
            std::ptr::read_unaligned(bytes.as_ptr().add(offset).cast::<libc::rt_msghdr>())
        };
        let message_len = usize::from(header.rtm_msglen);
        if message_len < std::mem::size_of::<libc::rt_msghdr>()
            || offset + message_len > bytes.len()
        {
            break;
        }

        let flags = header.rtm_flags;
        if header.rtm_version != libc::RTM_VERSION as u8 {
            offset += message_len;
            continue;
        }
        let addrs = header.rtm_addrs;
        let body = &bytes[offset + std::mem::size_of::<libc::rt_msghdr>()..offset + message_len];
        if flags & RTF_UP != 0
            && flags & RTF_GATEWAY != 0
            && addrs & RTA_DST != 0
            && addrs & RTA_GATEWAY != 0
        {
            let mut cursor = 0;
            let mut is_default = false;
            let mut gateway: Option<String> = None;
            for index in 0..=RTAX_GATEWAY {
                if addrs & (1 << index) == 0 {
                    continue;
                }
                let address_len = *body.get(cursor)?;
                if address_len < 2 {
                    return None;
                }
                let len = sockaddr_rounded_len(address_len);
                let sockaddr = &body.get(cursor..cursor + len)?;
                match index {
                    RTAX_DST => is_default = sockaddr_family_prefix_len(sockaddr) == Some(0),
                    RTAX_GATEWAY => gateway = sockaddr_ipv4(sockaddr),
                    _ => {}
                }
                cursor += len;
            }
            if is_default {
                return gateway;
            }
        }
        offset += message_len;
    }
    None
}

fn sockaddr_rounded_len(length: u8) -> usize {
    usize::from(length).max(4).div_ceil(4) * 4
}

fn sockaddr_family_prefix_len(sockaddr: &[u8]) -> Option<usize> {
    if usize::from(*sockaddr.first()?) > sockaddr.len() {
        return None;
    }
    match *sockaddr.get(1)? {
        AF_INET_MACOS => sockaddr.get(4..8).map(|bytes| {
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).count_ones() as usize
        }),
        AF_INET6_MACOS => sockaddr.get(8..24).map(|bytes| {
            let mut prefix = 0;
            for byte in bytes {
                prefix += byte.count_ones() as usize;
            }
            prefix
        }),
        _ => None,
    }
}

fn sockaddr_ipv4(sockaddr: &[u8]) -> Option<String> {
    if sockaddr.get(1)? != &AF_INET_MACOS
        || usize::from(*sockaddr.first()?) > sockaddr.len()
        || *sockaddr.first()? < 8
    {
        return None;
    }
    let bytes = sockaddr.get(4..8)?;
    let address = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if address == 0 {
        return None;
    }
    Some(Ipv4Addr::from(address).to_string())
}

fn read_dns() -> Vec<String> {
    fs::read_to_string("/etc/resolv.conf")
        .ok()
        .map(|content| {
            content
                .lines()
                .filter_map(|line| {
                    let mut parts = line.split_whitespace();
                    if parts.next() != Some("nameserver") {
                        return None;
                    }
                    parts.next().map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn wifi_enabled() -> bool {
    unsafe {
        CWWiFiClient::sharedWiFiClient()
            .interface()
            .is_some_and(|interface| interface.powerOn())
    }
}
pub fn connect_wifi(
    ssid: &str,
    password: &str,
    bssid: Option<&str>,
    security: Option<&str>,
) -> Result<()> {
    unsafe {
        let client = CWWiFiClient::sharedWiFiClient();
        let interface = client
            .interface()
            .ok_or_else(|| Error::from_reason("WiFi interface unavailable"))?;
        let data = objc2_foundation::NSData::with_bytes(ssid.as_bytes());
        let networks = interface
            .scanForNetworksWithSSID_error(Some(&data))
            .map_err(|_| Error::from_reason("WiFi scan denied; check Location permission"))?;
        let target = networks
            .iter()
            .filter(|network| {
                bssid.is_none_or(|expected| {
                    network
                        .bssid()
                        .is_some_and(|actual| actual.to_string().eq_ignore_ascii_case(expected))
                })
            })
            .filter(|network| {
                security.is_none_or(|expected| {
                    let expected = expected
                        .to_ascii_lowercase()
                        .replace(['-', '/', '_', ' '], "");
                    match expected.as_str() {
                        "open" => network.supportsSecurity(CWSecurity::None),
                        "wpa2" => network.supportsSecurity(CWSecurity::WPA2Personal),
                        "wpa3" => network.supportsSecurity(CWSecurity::WPA3Personal),
                        "wpa2wpa3" => {
                            network.supportsSecurity(CWSecurity::WPA2Personal)
                                || network.supportsSecurity(CWSecurity::WPA3Personal)
                        }
                        _ => false,
                    }
                })
            })
            .max_by_key(|network| network.rssiValue())
            .ok_or_else(|| Error::from_reason("Target WiFi identity not found"))?;
        let password = objc2_foundation::NSString::from_str(password);
        interface
            .associateToNetwork_password_error(&target, Some(&password))
            .map_err(|_| Error::from_reason("WiFi association failed"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_stay_on_core_wlan_interface_even_before_dhcp() {
        let wifi_name = std::ffi::CString::new("en1").unwrap();
        let vpn_name = std::ffi::CString::new("utun0").unwrap();
        let mut wifi_ip: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        wifi_ip.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        wifi_ip.sin_family = AF_INET_MACOS;
        wifi_ip.sin_addr.s_addr = u32::from_ne_bytes([192, 168, 5, 10]);
        let mut vpn_ip = wifi_ip;
        vpn_ip.sin_addr.s_addr = u32::from_ne_bytes([10, 88, 0, 2]);
        let mut vpn_ipv6: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
        vpn_ipv6.sin6_len = std::mem::size_of::<libc::sockaddr_in6>() as u8;
        vpn_ipv6.sin6_family = AF_INET6_MACOS;
        vpn_ipv6.sin6_addr.s6_addr = "2001:db8::99".parse::<Ipv6Addr>().unwrap().octets();
        let mut wifi: libc::ifaddrs = unsafe { std::mem::zeroed() };
        wifi.ifa_name = wifi_name.as_ptr().cast_mut();
        wifi.ifa_addr = (&mut wifi_ip as *mut libc::sockaddr_in).cast();
        let mut vpn: libc::ifaddrs = unsafe { std::mem::zeroed() };
        vpn.ifa_name = vpn_name.as_ptr().cast_mut();
        vpn.ifa_addr = (&mut vpn_ip as *mut libc::sockaddr_in).cast();
        vpn.ifa_next = &mut wifi;
        let mut vpn6: libc::ifaddrs = unsafe { std::mem::zeroed() };
        vpn6.ifa_name = vpn_name.as_ptr().cast_mut();
        vpn6.ifa_addr = (&mut vpn_ipv6 as *mut libc::sockaddr_in6).cast();
        vpn6.ifa_next = &mut vpn;
        let (ipv4, ipv6, _, _) = interface_addresses(&vpn6, Some("en1"));
        assert_eq!(ipv4.as_deref(), Some("192.168.5.10"));
        assert!(ipv6.is_none());
        wifi.ifa_addr = std::ptr::null_mut();
        vpn.ifa_next = &mut wifi;
        vpn6.ifa_next = &mut vpn;
        assert!(interface_addresses(&vpn6, Some("en1")).0.is_none());
    }

    #[test]
    fn security_modes_use_core_wlan_constants() {
        for (mode, expected) in [
            (CWSecurity::WPA2Personal, "WPA2"),
            (CWSecurity::WPA3Personal, "WPA3"),
            (CWSecurity::WPA3Transition, "WPA2/WPA3"),
            (CWSecurity::WPA2Enterprise, "Enterprise"),
            (CWSecurity::DynamicWEP, "WEP"),
            (CWSecurity::None, "Open"),
            (CWSecurity::Unknown, "Unknown"),
        ] {
            assert_eq!(security_name(mode), expected);
        }
    }

    fn make_route_message(flags: i32, addrs: i32, dst_mask: u32, gateway: [u8; 4]) -> Vec<u8> {
        let mut message = vec![0u8; std::mem::size_of::<libc::rt_msghdr>()];
        let header = message.as_mut_slice();
        header[2] = libc::RTM_VERSION as u8;
        header[3] = libc::RTM_GET as u8;
        header[8..12].copy_from_slice(&flags.to_ne_bytes());
        header[12..16].copy_from_slice(&addrs.to_ne_bytes());

        let mut dst = vec![0u8; 16];
        dst[0] = 16;
        dst[1] = AF_INET_MACOS;
        dst[4..8].copy_from_slice(&dst_mask.to_be_bytes());
        message.extend_from_slice(&dst);

        let mut gateway_sockaddr = vec![0u8; 16];
        gateway_sockaddr[0] = 16;
        gateway_sockaddr[1] = AF_INET_MACOS;
        gateway_sockaddr[4..8].copy_from_slice(&gateway);
        message.extend_from_slice(&gateway_sockaddr);

        let len = message.len() as u16;
        message[0..2].copy_from_slice(&len.to_ne_bytes());
        message
    }

    #[test]
    fn darwin_address_layouts_match_system_abi() {
        assert_eq!(std::mem::offset_of!(libc::sockaddr_in, sin_addr), 4);
        assert_eq!(std::mem::offset_of!(libc::sockaddr_in6, sin6_addr), 8);
        assert_eq!(std::mem::offset_of!(libc::sockaddr_dl, sdl_data), 8);
        let bytes = [16, AF_INET_MACOS, 0, 0, 10, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(sockaddr_ipv4(&bytes).as_deref(), Some("10.1.2.3"));
    }

    #[test]
    fn rejects_truncated_and_invalid_route_messages() {
        let bytes = make_route_message(
            RTF_UP | RTF_GATEWAY,
            RTA_DST | RTA_GATEWAY,
            0,
            [10, 1, 2, 1],
        );
        for length in 0..bytes.len() {
            assert_eq!(parse_default_gateway(&bytes[..length]), None);
        }
        let mut invalid = bytes.clone();
        invalid[std::mem::size_of::<libc::rt_msghdr>()] = 0;
        assert_eq!(parse_default_gateway(&invalid), None);
    }

    #[test]
    fn parses_default_ipv4_gateway() {
        let mut bytes = make_route_message(
            RTF_UP | RTF_GATEWAY,
            RTA_DST | RTA_GATEWAY,
            0,
            [192, 168, 1, 1],
        );
        bytes.extend_from_slice(&make_route_message(
            RTF_UP | RTF_GATEWAY,
            RTA_DST | RTA_GATEWAY,
            0xffffff00,
            [10, 0, 0, 1],
        ));

        assert_eq!(
            parse_default_gateway(&bytes).as_deref(),
            Some("192.168.1.1")
        );
    }

    #[test]
    fn ignores_subnet_routes_and_non_gateway_routes() {
        let bytes = [
            make_route_message(
                RTF_UP | RTF_GATEWAY,
                RTA_DST | RTA_GATEWAY,
                0xffffff00,
                [10, 0, 0, 1],
            ),
            make_route_message(RTF_UP, RTA_DST, 0, [192, 168, 1, 1]),
        ]
        .concat();

        assert_eq!(parse_default_gateway(&bytes), None);
    }

    #[test]
    fn converts_corewlan_channel_and_band_to_frequency() {
        assert_eq!(channel_to_frequency(1, CWChannelBand::Band2GHz), Some(2412));
        assert_eq!(channel_to_frequency(6, CWChannelBand::Band2GHz), Some(2437));
        assert_eq!(
            channel_to_frequency(14, CWChannelBand::Band2GHz),
            Some(2484)
        );
        assert_eq!(
            channel_to_frequency(36, CWChannelBand::Band5GHz),
            Some(5180)
        );
        assert_eq!(
            channel_to_frequency(149, CWChannelBand::Band5GHz),
            Some(5745)
        );
        assert_eq!(channel_to_frequency(2, CWChannelBand::Band6GHz), Some(5935));
        assert_eq!(
            channel_to_frequency(37, CWChannelBand::Band6GHz),
            Some(6135)
        );
        assert_eq!(channel_to_frequency(0, CWChannelBand::Band2GHz), None);
    }
}
