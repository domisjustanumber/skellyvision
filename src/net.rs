//! Facts about a network interface: its IPv4 address and mask, the default gateway, the MAC
//! address, the link speed and the MTU.

use std::ffi::CStr;
use std::net::Ipv4Addr;

use anyhow::{Result, bail};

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

/// The interface that has `ip`, if one has it.
pub fn interface_with_ip(ip: Ipv4Addr) -> Option<String> {
    list_ipv4()
        .ok()?
        .into_iter()
        .find(|(_, a, _)| *a == ip)
        .map(|(n, _, _)| n)
}

fn ipv4_of(name: &str) -> Result<(Ipv4Addr, Ipv4Addr)> {
    for (n, ip, mask) in list_ipv4()? {
        if n == name {
            return Ok((ip, mask));
        }
    }
    bail!("interface {name} has no IPv4 address")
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
