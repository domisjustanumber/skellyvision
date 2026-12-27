//! Names of Media Foundation cameras: the camera ID, the USB IDs and the serial in the
//! symbolic link, and the virtual camera rule. These match SkellyCam (branch `dom/native-jpeg`).
//!
//! A symbolic link looks like
//! `\\?\usb#vid_046d&pid_085c&mi_00#7&2a1b3c4d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global`.
//! The part after the USB IDs is the device instance. A camera with a USB serial number has
//! its serial there, so its link (and its ID) stays the same on any port. A camera without one
//! has a number that Windows makes from the port, so its ID stays the same only on the same
//! port.

use sha2::{Digest, Sha256};

/// The camera ID: the first 2 bytes of the SHA-256 of the lower-case link, as 4 hex digits.
pub fn camera_id_of(link: &str) -> String {
    let d = Sha256::digest(link.to_lowercase().as_bytes());
    format!("{:02x}{:02x}", d[0], d[1])
}

/// A virtual camera: the name has "virtual", or the link is under a software device root
/// (`root#`, or `swd#vcamdevapi#` for the virtual camera API of Windows 11).
pub fn is_virtual(name: &str, link: &str) -> bool {
    let l = link.to_lowercase();
    let tail = l.strip_prefix(r"\\?\").unwrap_or(&l);
    name.to_lowercase().contains("virtual")
        || tail.starts_with("root#")
        || tail.starts_with("swd#vcamdevapi#")
}

/// The 4 hex digits after `key_` in the link, for example `vid` or `pid`.
pub fn usb_id(link: &str, key: &str) -> Option<u16> {
    let l = link.to_lowercase();
    let at = l.find(&format!("{key}_"))? + key.len() + 1;
    let hex = l.get(at..at + 4)?;
    if hex.chars().all(|c| c.is_ascii_hexdigit()) {
        u16::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

/// The USB serial number in the link, if the device instance looks like one. Windows makes
/// an instance with `&` in it when the camera has no serial number.
pub fn serial_of(link: &str) -> Option<String> {
    let l = link.strip_prefix(r"\\?\").unwrap_or(link);
    let parts: Vec<&str> = l.split('#').collect();
    if parts.len() < 3 || !parts[0].eq_ignore_ascii_case("usb") {
        return None;
    }
    let inst = parts[2];
    (!inst.is_empty() && !inst.contains('&')).then(|| inst.to_string())
}

/// The device instance ID of a USB camera, for example `usb\vid_046d&pid_085c&mi_00\7&2a1b&0&0000`.
pub fn usb_instance_of(link: &str) -> Option<String> {
    let l = link.strip_prefix(r"\\?\").unwrap_or(link);
    let parts: Vec<&str> = l.split('#').collect();
    (parts.len() > 3 && parts[0].eq_ignore_ascii_case("usb")).then(|| parts[..3].join("\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = r"\\?\usb#vid_046d&pid_085c&mi_00#7&2a1b3c4d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";

    #[test]
    fn the_id_hashes_the_lower_case_link() {
        let id = camera_id_of(LINK);
        assert_eq!(id.len(), 4);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(id, camera_id_of(&LINK.to_uppercase()));
        // The same value as Python's
        // format(int.from_bytes(hashlib.sha256(b"abc").digest()[:2], "big"), "04x").
        assert_eq!(camera_id_of("abc"), "ba78");
    }

    #[test]
    fn usb_ids_and_serial_come_from_the_link() {
        assert_eq!(usb_id(LINK, "vid"), Some(0x046d));
        assert_eq!(usb_id(LINK, "pid"), Some(0x085c));
        assert_eq!(usb_id(r"\\?\root#camera#0000", "vid"), None);
        assert_eq!(serial_of(LINK), None);
        let with_serial =
            r"\\?\usb#vid_32e4&pid_0234#SN0012ab#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
        assert_eq!(serial_of(with_serial).as_deref(), Some("SN0012ab"));
    }

    #[test]
    fn the_device_instance_comes_from_the_link() {
        assert_eq!(
            usb_instance_of(LINK).as_deref(),
            Some(r"usb\vid_046d&pid_085c&mi_00\7&2a1b3c4d&0&0000")
        );
        assert_eq!(usb_instance_of(r"\\?\root#camera#0000#{x}"), None);
    }

    #[test]
    fn virtual_cameras_are_found() {
        assert!(is_virtual("OBS Virtual Camera", LINK));
        assert!(is_virtual("NDI Webcam", r"\\?\root#image#0000#{x}"));
        assert!(is_virtual("Cam", r"\\?\swd#vcamdevapi#abc"));
        assert!(!is_virtual("Arducam", LINK));
    }
}
