//! USB facts from sysfs: which video nodes belong to a USB port, the product and serial
//! strings, and the UVC device clock rate (`dwClockFrequency`).
//!
//! A USB port path is the name of the device folder in /sys/bus/usb/devices, for example
//! "1-2.3": bus 1, root port 2, hub port 3. It stays the same while the camera stays in the same
//! socket, so the config maps cameras to channels by it (spec section 9).

use std::path::{Path, PathBuf};

/// What sysfs says about one USB device.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsbDevice {
    pub port: String,
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
    /// The link speed in Mbit/s: 480 for USB 2.0 high speed, 5000 for USB 3.0.
    pub speed_mbps: u32,
    pub clock_hz: Option<u32>,
}

fn read_trim(p: &Path) -> String {
    std::fs::read_to_string(p)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Whether `name` looks like a USB device folder ("1-2.3"), not an interface ("1-2.3:1.0") or a
/// root hub ("usb1").
pub fn is_port_name(name: &str) -> bool {
    let Some((bus, ports)) = name.split_once('-') else {
        return false;
    };
    !bus.is_empty()
        && bus.chars().all(|c| c.is_ascii_digit())
        && !ports.is_empty()
        && ports.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Reads one device under `root` (normally /sys/bus/usb/devices).
pub fn read_device(root: &Path, port: &str) -> Option<UsbDevice> {
    let dir = root.join(port);
    if !dir.is_dir() {
        return None;
    }
    let speed = read_trim(&dir.join("speed"))
        .parse::<f64>()
        .map(|s| s as u32)
        .unwrap_or(0);
    let clock_hz = std::fs::read(dir.join("descriptors"))
        .ok()
        .and_then(|d| clock_frequency(&d));
    Some(UsbDevice {
        port: port.to_string(),
        manufacturer: read_trim(&dir.join("manufacturer")),
        product: read_trim(&dir.join("product")),
        serial: read_trim(&dir.join("serial")),
        speed_mbps: speed,
        clock_hz,
    })
}

/// Finds `dwClockFrequency` in the raw descriptors of a device (the sysfs `descriptors` file:
/// the device descriptor, then each configuration descriptor). It is at offset 7 of the class
/// VC_HEADER descriptor (type 0x24, subtype 0x01) of a VideoControl interface (class 0x0E,
/// subclass 0x01). Source: USB Video Class 1.1 and 1.5, table 3-3 (verify).
pub fn clock_frequency(d: &[u8]) -> Option<u32> {
    let mut i = 0;
    let mut in_video_control = false;
    while i + 2 <= d.len() {
        let len = d[i] as usize;
        if len < 2 || i + len > d.len() {
            break;
        }
        let typ = d[i + 1];
        match typ {
            // Interface descriptor.
            0x04 if len >= 9 => {
                in_video_control = d[i + 5] == 0x0E && d[i + 6] == 0x01;
            }
            0x24 if in_video_control && len >= 12 && d[i + 2] == 0x01 => {
                return Some(u32::from_le_bytes(d[i + 7..i + 11].try_into().unwrap()));
            }
            _ => {}
        }
        i += len;
    }
    None
}

/// The USB port of a video node, for example "/dev/video2" gives "1-2.3".
pub fn port_of_video(class_root: &Path, node: &Path) -> Option<String> {
    let name = node.file_name()?.to_str()?;
    let iface = std::fs::canonicalize(class_root.join(name).join("device")).ok()?;
    let dev = iface.parent()?;
    let port = dev.file_name()?.to_str()?;
    is_port_name(port).then(|| port.to_string())
}

/// Every video node of the device on `port`, in name order. `class_root` is normally
/// /sys/class/video4linux.
pub fn video_nodes_of_port(class_root: &Path, port: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(class_root) else {
        return vec![];
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let node = PathBuf::from("/dev").join(&name);
            (port_of_video(class_root, &node).as_deref() == Some(port)).then_some(node)
        })
        .collect();
    out.sort_by_key(|p| {
        let s = p.to_string_lossy();
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().unwrap_or(u32::MAX)
    });
    out
}

/// Every USB device that has a video node, as (port, nodes).
pub fn video_devices(class_root: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let Ok(rd) = std::fs::read_dir(class_root) else {
        return vec![];
    };
    let mut ports: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let node = PathBuf::from("/dev").join(e.file_name());
            port_of_video(class_root, &node)
        })
        .collect();
    ports.sort();
    ports.dedup();
    ports
        .into_iter()
        .map(|p| {
            let n = video_nodes_of_port(class_root, &p);
            (p, n)
        })
        .collect()
}

pub const SYS_USB: &str = "/sys/bus/usb/devices";
pub const SYS_V4L: &str = "/sys/class/video4linux";

#[cfg(test)]
mod tests {
    use super::*;

    /// Descriptors with a VideoStreaming input header (also subtype 0x01) before the VC
    /// header, to check that only the VideoControl one counts.
    fn descriptors(clock: u32) -> Vec<u8> {
        let mut d = vec![18, 0x01];
        d.extend([0u8; 16]);
        d.extend([9, 0x02, 0, 0, 2, 1, 0, 0x80, 250]);
        // VideoStreaming interface and its input header.
        d.extend([9, 0x04, 1, 0, 1, 0x0E, 0x02, 0, 0]);
        d.extend([14, 0x24, 0x01, 1, 0, 0, 0x81, 0, 0, 0, 0, 0, 0, 0]);
        // VideoControl interface and its header.
        d.extend([9, 0x04, 0, 0, 1, 0x0E, 0x01, 0, 0]);
        let mut h = vec![13, 0x24, 0x01, 0x00, 0x01, 0x40, 0x00];
        h.extend(clock.to_le_bytes());
        h.extend([1, 1]);
        d.extend(h);
        d
    }

    #[test]
    fn clock_frequency_comes_from_the_video_control_header() {
        assert_eq!(clock_frequency(&descriptors(48_000_000)), Some(48_000_000));
        assert_eq!(clock_frequency(&descriptors(48_000_000)[..60]), None);
        assert_eq!(clock_frequency(&[]), None);
    }

    #[test]
    fn port_names() {
        assert!(is_port_name("1-2"));
        assert!(is_port_name("3-1.4.2"));
        assert!(!is_port_name("1-2:1.0"));
        assert!(!is_port_name("usb1"));
        assert!(!is_port_name("-1"));
    }

    #[test]
    fn nodes_map_to_ports_through_sysfs_links() {
        let t = tempfile::tempdir().unwrap();
        let usb = t.path().join("devices/pci0/usb1/1-2/1-2.3");
        for iface in ["1-2.3:1.0", "1-2.3:1.1"] {
            std::fs::create_dir_all(usb.join(iface)).unwrap();
        }
        let other = t.path().join("devices/pci0/usb1/1-4");
        std::fs::create_dir_all(other.join("1-4:1.0")).unwrap();
        std::fs::write(usb.join("product"), "AR0234 Camera\n").unwrap();
        std::fs::write(usb.join("serial"), "SN01\n").unwrap();
        std::fs::write(usb.join("speed"), "5000\n").unwrap();
        std::fs::write(usb.join("descriptors"), descriptors(1_000_000)).unwrap();
        let class = t.path().join("class");
        for (n, target) in [
            ("video0", usb.join("1-2.3:1.0")),
            ("video1", usb.join("1-2.3:1.0")),
            ("video2", other.join("1-4:1.0")),
            ("video10", usb.join("1-2.3:1.0")),
        ] {
            std::fs::create_dir_all(class.join(n)).unwrap();
            std::os::unix::fs::symlink(target, class.join(n).join("device")).unwrap();
        }
        assert_eq!(
            port_of_video(&class, Path::new("/dev/video2")).as_deref(),
            Some("1-4")
        );
        assert_eq!(
            video_nodes_of_port(&class, "1-2.3"),
            vec![
                PathBuf::from("/dev/video0"),
                PathBuf::from("/dev/video1"),
                PathBuf::from("/dev/video10")
            ]
        );
        assert_eq!(video_devices(&class).len(), 2);
        let d = read_device(&t.path().join("devices/pci0/usb1/1-2"), "1-2.3").unwrap();
        assert_eq!(d.product, "AR0234 Camera");
        assert_eq!(d.speed_mbps, 5000);
        assert_eq!(d.clock_hz, Some(1_000_000));
    }
}
