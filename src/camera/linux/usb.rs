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
    pub usb3: Usb3,
}

/// Whether a device can use USB 3 speeds. The answer does not depend on the speed of its link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Usb3 {
    #[default]
    No,
    /// The device has the USB version that a USB 3 device reports on a USB 2.0 link, but some
    /// USB 2.0 devices report it too.
    Maybe,
    Yes,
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
    let descriptors = std::fs::read(dir.join("descriptors")).unwrap_or_default();
    let bos = std::fs::read(dir.join("bos_descriptors")).ok();
    Some(UsbDevice {
        port: port.to_string(),
        manufacturer: read_trim(&dir.join("manufacturer")),
        product: read_trim(&dir.join("product")),
        serial: read_trim(&dir.join("serial")),
        speed_mbps: speed,
        clock_hz: clock_frequency(&descriptors),
        usb3: usb3_support(&descriptors, bos.as_deref()),
    })
}

/// The vendor, product and serial number of the device on `port`, if it has a serial number.
pub fn unit_of(root: &Path, port: &str) -> Option<String> {
    let [vid, pid, serial] =
        ["idVendor", "idProduct", "serial"].map(|f| read_trim(&root.join(port).join(f)));
    (!serial.is_empty()).then(|| format!("{vid}:{pid}:{serial}"))
}

/// Tells if a device can use USB 3 speeds, from the sysfs files `descriptors` and
/// `bos_descriptors`. The kernel fills the two files when the device connects, so to read them
/// sends nothing to the camera, and needs no root. Linux has `bos_descriptors` from version 6.9.
///
/// The sure sign is a SuperSpeed capability (type 0x03) in the BOS descriptor. With no BOS, a
/// bcdUSB of 2.10 is only a hint. Source: USB 3.2, section 9.6 (verify), and linux/usb/ch9.h.
pub fn usb3_support(descriptors: &[u8], bos: Option<&[u8]>) -> Usb3 {
    let Some(bcd) = descriptors.get(2..4) else {
        return Usb3::No;
    };
    let bcd = u16::from_le_bytes([bcd[0], bcd[1]]);
    match bos.and_then(has_superspeed_capability) {
        _ if bcd >= 0x0300 => Usb3::Yes,
        Some(true) => Usb3::Yes,
        Some(false) => Usb3::No,
        None if bcd >= 0x0210 => Usb3::Maybe,
        None => Usb3::No,
    }
}

/// Whether a BOS descriptor (type 0x0F) has a device capability (type 0x10) of the SuperSpeed
/// type (0x03). `None` when the descriptor is not complete.
fn has_superspeed_capability(bos: &[u8]) -> Option<bool> {
    if bos.len() < 5 || bos[1] != 0x0F {
        return None;
    }
    let total = u16::from_le_bytes([bos[2], bos[3]]) as usize;
    let mut rest = bos.get(bos[0] as usize..total)?;
    while !rest.is_empty() {
        let cap = rest.get(..rest[0] as usize).filter(|c| c.len() >= 3)?;
        if cap[1] == 0x10 && cap[2] == 0x03 {
            return Some(true);
        }
        rest = &rest[cap.len()..];
    }
    Some(false)
}

/// The warning for a USB 3 camera on a link of USB 2.0 speed or less.
pub fn slow_link_warning(u: &UsbDevice, model: &str) -> Option<String> {
    if u.speed_mbps == 0 || u.speed_mbps > 480 {
        return None;
    }
    let (what, cause) = match u.usb3 {
        Usb3::No => return None,
        Usb3::Maybe => ("can be a USB 3 camera", "If it is, the likely cause is"),
        Usb3::Yes => ("is a USB 3 camera", "The likely cause is"),
    };
    Some(format!(
        "{model:?} on port {} {what}, but its link is only {} Mbit/s. {cause} the cable, a hub, \
         an adapter or a USB 2.0 port",
        u.port, u.speed_mbps
    ))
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

    /// A device descriptor with this bcdUSB.
    fn device(bcd_usb: u16) -> Vec<u8> {
        let mut d = vec![18, 0x01];
        d.extend(bcd_usb.to_le_bytes());
        d.extend([0u8; 14]);
        d
    }

    /// A BOS descriptor with these device capabilities.
    fn bos(caps: &[&[u8]]) -> Vec<u8> {
        let len = 5 + caps.iter().map(|c| c.len()).sum::<usize>();
        let mut d = vec![5, 0x0F, len as u8, 0, caps.len() as u8];
        d.extend(caps.concat());
        d
    }

    const USB2_EXTENSION: &[u8] = &[7, 0x10, 0x02, 0x02, 0, 0, 0];
    const SUPERSPEED: &[u8] = &[10, 0x10, 0x03, 0, 0x0E, 0, 1, 10, 0xFF, 0x07];
    /// The platform capability of a USB 2.0 laptop webcam with bcdUSB 2.01.
    const PLATFORM: &[u8] = &[
        28, 0x10, 0x05, 0, 0xDF, 0x60, 0xDD, 0xD8, 0x89, 0x45, 0xC7, 0x4C, 0x9C, 0xD2, 0x65, 0x9D,
        0x9E, 0x64, 0x8A, 0x9F, 0, 0, 0, 0x0A, 0xBC, 0x01, 0x5F, 0,
    ];

    #[test]
    fn the_superspeed_capability_shows_a_usb_3_device() {
        let b = bos(&[USB2_EXTENSION, SUPERSPEED]);
        assert_eq!(usb3_support(&device(0x0210), Some(&b)), Usb3::Yes);
        assert_eq!(usb3_support(&device(0x0320), None), Usb3::Yes);
    }

    #[test]
    fn a_bos_with_no_superspeed_capability_shows_a_usb_2_device() {
        for (bcd, caps) in [(0x0210, USB2_EXTENSION), (0x0201, PLATFORM)] {
            assert_eq!(usb3_support(&device(bcd), Some(&bos(&[caps]))), Usb3::No);
        }
    }

    #[test]
    fn with_no_usable_bos_only_usb_2_10_is_a_possible_usb_3_device() {
        assert_eq!(usb3_support(&device(0x0210), None), Usb3::Maybe);
        assert_eq!(usb3_support(&device(0x0201), None), Usb3::No);
        assert_eq!(usb3_support(&device(0x0200), None), Usb3::No);
        assert_eq!(usb3_support(&[], None), Usb3::No);
        // An empty BOS, a BOS that is cut in a capability, and a capability of length 0.
        let cut = &bos(&[USB2_EXTENSION, SUPERSPEED])[..14];
        for b in [&[][..], cut, &[5, 0x0F, 8, 0, 1, 0, 0x10, 0x03][..]] {
            assert_eq!(usb3_support(&device(0x0210), Some(b)), Usb3::Maybe);
        }
    }

    #[test]
    fn only_a_usb_3_camera_on_a_slow_link_gives_a_warning() {
        let warn = |usb3, speed_mbps| {
            let u = UsbDevice {
                port: "1-2.3".into(),
                speed_mbps,
                usb3,
                ..Default::default()
            };
            slow_link_warning(&u, "AR0234 Camera")
        };
        let sure = warn(Usb3::Yes, 480).unwrap();
        let maybe = warn(Usb3::Maybe, 480).unwrap();
        for text in [&sure, &maybe] {
            for part in [
                "AR0234 Camera",
                "1-2.3",
                "480 Mbit/s",
                "cable",
                "hub",
                "adapter",
            ] {
                assert!(text.contains(part), "{part:?} is not in {text:?}");
            }
        }
        assert!(sure.contains("is a USB 3 camera"), "{sure}");
        assert!(maybe.contains("can be a USB 3 camera"), "{maybe}");
        assert!(warn(Usb3::Yes, 12).is_some());
        assert_eq!(warn(Usb3::Yes, 5000), None);
        assert_eq!(warn(Usb3::Maybe, 5000), None);
        assert_eq!(warn(Usb3::No, 480), None);
        // The speed is not known.
        assert_eq!(warn(Usb3::Yes, 0), None);
    }

    #[test]
    fn read_device_uses_the_bos_file_when_the_kernel_has_it() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("1-2");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("descriptors"), device(0x0210)).unwrap();
        assert_eq!(read_device(t.path(), "1-2").unwrap().usb3, Usb3::Maybe);
        std::fs::write(dir.join("bos_descriptors"), bos(&[SUPERSPEED])).unwrap();
        assert_eq!(read_device(t.path(), "1-2").unwrap().usb3, Usb3::Yes);
        std::fs::write(dir.join("bos_descriptors"), bos(&[USB2_EXTENSION])).unwrap();
        assert_eq!(read_device(t.path(), "1-2").unwrap().usb3, Usb3::No);
    }
}
