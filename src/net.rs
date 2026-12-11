//! Facts about a network interface: its IPv4 address and mask, the default gateway, the MAC
//! address, the link speed and the MTU. Linux reads them from getifaddrs and sysfs. Windows
//! reads them from GetAdaptersAddresses, and an interface name is the adapter's friendly name
//! (for example "Ethernet 2", as `Get-NetAdapter` shows it) or its GUID name.

use std::net::{Ipv4Addr, UdpSocket};

use anyhow::Result;

#[cfg(unix)]
pub use unix::{interface_info, list_ipv4};
#[cfg(windows)]
pub use win::{interface_info, list_ipv4};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceInfo {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub mac: [u8; 6],
    pub speed_mbps: u32,
    pub mtu: u32,
}

/// The interface that has `ip`, if one has it.
pub fn interface_with_ip(ip: Ipv4Addr) -> Option<String> {
    list_ipv4()
        .ok()?
        .into_iter()
        .find(|(_, a, _)| *a == ip)
        .map(|(n, _, _)| n)
}

/// Stops a Windows UDP socket from failing the next receive with "connection reset" after an
/// ICMP port-unreachable message (for example, when a receiver closes its stream port). Other
/// systems do not do this, so there it does nothing.
pub fn ignore_udp_connreset(socket: &UdpSocket) {
    #[cfg(windows)]
    win::ignore_udp_connreset(socket);
    #[cfg(not(windows))]
    let _ = socket;
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = s
        .split(':')
        .map(|p| u8::from_str_radix(p, 16))
        .collect::<Result<_, _>>()
        .ok()?;
    parts.try_into().ok()
}

/// The default gateway of `iface` from the text of /proc/net/route.
pub fn default_gateway(route_table: &str, iface: &str) -> Option<Ipv4Addr> {
    for line in route_table.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() > 2 && f[0] == iface && f[1] == "00000000" {
            let g = u32::from_str_radix(f[2], 16).ok()?;
            // The table is in host byte order (little-endian on x86 and arm64).
            return Some(Ipv4Addr::from(u32::from_be(g.to_le())));
        }
    }
    None
}

#[cfg(unix)]
mod unix {
    use std::ffi::CStr;
    use std::net::Ipv4Addr;

    use anyhow::{Result, bail};

    use super::{InterfaceInfo, default_gateway, parse_mac};

    fn ipv4_of(name: &str) -> Result<(Ipv4Addr, Ipv4Addr)> {
        for (n, ip, mask) in list_ipv4()? {
            if n == name {
                return Ok((ip, mask));
            }
        }
        bail!("interface {name} has no IPv4 address")
    }

    /// Reads the facts of `name`.
    pub fn interface_info(name: &str) -> Result<InterfaceInfo> {
        let (ip, netmask) = ipv4_of(name)?;
        let sys = format!("/sys/class/net/{name}");
        let mac = std::fs::read_to_string(format!("{sys}/address"))
            .ok()
            .and_then(|s| parse_mac(s.trim()))
            .unwrap_or([0; 6]);
        // A virtual interface reports -1 or nothing: assume 1000.
        let speed_mbps = std::fs::read_to_string(format!("{sys}/speed"))
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|s| *s > 0)
            .unwrap_or(1000) as u32;
        let mtu = std::fs::read_to_string(format!("{sys}/mtu"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1500);
        let gateway = std::fs::read_to_string("/proc/net/route")
            .ok()
            .and_then(|t| default_gateway(&t, name))
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        Ok(InterfaceInfo {
            name: name.to_string(),
            ip,
            netmask,
            gateway,
            mac,
            speed_mbps,
            mtu,
        })
    }

    /// Each (interface, address, netmask) of the host.
    pub fn list_ipv4() -> Result<Vec<(String, Ipv4Addr, Ipv4Addr)>> {
        let mut out = Vec::new();
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: getifaddrs fills a list that freeifaddrs releases below.
        if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
            bail!("getifaddrs: {}", std::io::Error::last_os_error());
        }
        let mut p = ifap;
        while !p.is_null() {
            // SAFETY: p walks the list that getifaddrs returned.
            unsafe {
                let ifa = &*p;
                if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let mask = if ifa.ifa_netmask.is_null() {
                        0
                    } else {
                        (*(ifa.ifa_netmask as *const libc::sockaddr_in))
                            .sin_addr
                            .s_addr
                    };
                    let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                    out.push((
                        name,
                        Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)),
                        Ipv4Addr::from(u32::from_be(mask)),
                    ));
                }
                p = ifa.ifa_next;
            }
        }
        // SAFETY: ifap came from getifaddrs.
        unsafe { libc::freeifaddrs(ifap) };
        Ok(out)
    }
}

#[cfg(windows)]
mod win {
    use std::net::{Ipv4Addr, UdpSocket};
    use std::os::windows::io::AsRawSocket;

    use anyhow::{Result, bail};
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR, SOCKADDR_IN, SOCKET, WSAIoctl};

    use super::InterfaceInfo;

    /// `_WSAIOW(IOC_VENDOR, 12)` (mstcpip.h).
    const SIO_UDP_CONNRESET: u32 = 0x9800_000C;

    pub fn ignore_udp_connreset(socket: &UdpSocket) {
        let off: u32 = 0;
        let mut returned = 0u32;
        // SAFETY: a live socket; the input is one BOOL; no output, no overlapped call.
        let r = unsafe {
            WSAIoctl(
                SOCKET(socket.as_raw_socket() as usize),
                SIO_UDP_CONNRESET,
                Some(&off as *const u32 as *const _),
                4,
                None,
                0,
                &mut returned,
                None,
                None,
            )
        };
        if r != 0 {
            log::debug!("SIO_UDP_CONNRESET: {}", std::io::Error::last_os_error());
        }
    }

    /// One adapter with an IPv4 address.
    struct Adapter {
        friendly: String,
        guid_name: String,
        ip: Ipv4Addr,
        netmask: Ipv4Addr,
        gateway: Ipv4Addr,
        mac: [u8; 6],
        speed_mbps: u32,
        mtu: u32,
    }

    fn v4(sa: *const SOCKADDR) -> Option<Ipv4Addr> {
        if sa.is_null() {
            return None;
        }
        // SAFETY: the pointer comes from GetAdaptersAddresses and lives as long as its buffer.
        unsafe {
            if (*sa).sa_family != AF_INET {
                return None;
            }
            let a = &*(sa as *const SOCKADDR_IN);
            Some(Ipv4Addr::from(u32::from_be(a.sin_addr.S_un.S_addr)))
        }
    }

    fn mask_of(prefix: u8) -> Ipv4Addr {
        let p = prefix.min(32) as u32;
        Ipv4Addr::from(if p == 0 { 0 } else { u32::MAX << (32 - p) })
    }

    /// Every adapter address, one entry for each IPv4 unicast address.
    fn adapters() -> Result<Vec<Adapter>> {
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16 * 1024;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..4 {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: the buffer has `size` bytes, aligned for the structures.
            let r = unsafe {
                GetAdaptersAddresses(
                    AF_INET.0 as u32,
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                    &mut size,
                )
            };
            if r == ERROR_SUCCESS.0 {
                break;
            }
            if r != ERROR_BUFFER_OVERFLOW.0 {
                bail!("GetAdaptersAddresses failed: error {r}");
            }
        }
        let mut out = Vec::new();
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: p walks the linked list in `buf`, which lives until the end of the function.
        unsafe {
            while !p.is_null() {
                let a = &*p;
                let friendly = a.FriendlyName.to_string().unwrap_or_default();
                let guid_name = a.AdapterName.to_string().unwrap_or_default();
                let mut mac = [0u8; 6];
                if a.PhysicalAddressLength as usize >= 6 {
                    mac.copy_from_slice(&a.PhysicalAddress[..6]);
                }
                let mut gateway = Ipv4Addr::UNSPECIFIED;
                let mut g = a.FirstGatewayAddress;
                while !g.is_null() {
                    if let Some(ip) = v4((*g).Address.lpSockaddr) {
                        gateway = ip;
                        break;
                    }
                    g = (*g).Next;
                }
                // A virtual adapter reports 0 or an unknown speed: assume 1000.
                let bps = a.TransmitLinkSpeed;
                let speed_mbps = if bps == 0 || bps == u64::MAX {
                    1000
                } else {
                    (bps / 1_000_000).min(u32::MAX as u64) as u32
                };
                let mut u = a.FirstUnicastAddress;
                while !u.is_null() {
                    if let Some(ip) = v4((*u).Address.lpSockaddr) {
                        out.push(Adapter {
                            friendly: friendly.clone(),
                            guid_name: guid_name.clone(),
                            ip,
                            netmask: mask_of((*u).OnLinkPrefixLength),
                            gateway,
                            mac,
                            speed_mbps,
                            mtu: a.Mtu,
                        });
                    }
                    u = (*u).Next;
                }
                p = a.Next;
            }
        }
        Ok(out)
    }

    /// Reads the facts of `name`: the friendly name or the GUID name of an adapter.
    pub fn interface_info(name: &str) -> Result<InterfaceInfo> {
        let all = adapters()?;
        let Some(a) = all.iter().find(|a| {
            a.friendly.eq_ignore_ascii_case(name) || a.guid_name.eq_ignore_ascii_case(name)
        }) else {
            let names: Vec<&str> = all.iter().map(|a| a.friendly.as_str()).collect();
            bail!("interface {name} has no IPv4 address. Interfaces with one: {names:?}");
        };
        Ok(InterfaceInfo {
            name: a.friendly.clone(),
            ip: a.ip,
            netmask: a.netmask,
            gateway: a.gateway,
            mac: a.mac,
            speed_mbps: a.speed_mbps,
            mtu: a.mtu,
        })
    }

    /// Each (friendly name, address, netmask) of the host.
    pub fn list_ipv4() -> Result<Vec<(String, Ipv4Addr, Ipv4Addr)>> {
        Ok(adapters()?
            .into_iter()
            .map(|a| (a.friendly, a.ip, a.netmask))
            .collect())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn prefix_lengths_become_masks() {
            assert_eq!(
                super::mask_of(24),
                std::net::Ipv4Addr::new(255, 255, 255, 0)
            );
            assert_eq!(super::mask_of(0), std::net::Ipv4Addr::UNSPECIFIED);
            assert_eq!(super::mask_of(32), std::net::Ipv4Addr::BROADCAST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_table_and_mac_parse() {
        let t = "Iface\tDestination\tGateway \tFlags\n\
                 eth0\t00000000\t010200C0\t0003\n\
                 eth0\t000200C0\t00000000\t0001\n";
        assert_eq!(
            default_gateway(t, "eth0"),
            Some(Ipv4Addr::new(192, 0, 2, 1))
        );
        assert_eq!(default_gateway(t, "eth1"), None);
        assert_eq!(
            parse_mac("02:00:5e:10:00:01"),
            Some([2, 0, 0x5e, 0x10, 0, 1])
        );
        assert_eq!(parse_mac("02:00"), None);
    }

    #[test]
    fn loopback_is_listed() {
        let l = list_ipv4().unwrap();
        assert!(l.iter().any(|(_, ip, _)| ip.is_loopback()));
        let lo = interface_with_ip(Ipv4Addr::LOCALHOST).unwrap();
        let info = interface_info(&lo).unwrap();
        assert_eq!(info.ip, Ipv4Addr::LOCALHOST);
    }
}
