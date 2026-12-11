//! The UVC payload header in the capture metadata of a Media Foundation sample.
//!
//! The blob of `MF_CAPTURE_METADATA_FRAME_RAWSTREAM` is a list of items. Each item starts with
//! `KSCAMERA_METADATA_ITEMHEADER` (ksmedia.h), little-endian:
//!
//! | Bytes | Field                                                      |
//! |-------|------------------------------------------------------------|
//! | 0-3   | `MetadataId`                                               |
//! | 4-7   | `Size`: the item size in bytes, this header included        |
//!
//! The UVC driver (usbvideo.sys) adds an item with `MetadataId_UsbVideoHeader` (2) whose data
//! is the UVC payload header of the frame as the camera sent it: `bHeaderLength`,
//! `bmHeaderInfo`, then the PTS (4 bytes) if flag 0x04 and the SCR (STC 4, SOF 2) if flag 0x08.
//! The driver adds the item only when the camera's registry key `MetadataBufferSizeInKB0` is
//! set. Sources: the Microsoft documentation of KSCAMERA_METADATA_ITEMHEADER and of the UVC
//! metadata of usbvideo.sys (verify on the target Windows build).

/// `MetadataId_UsbVideoHeader` of `KSCAMERA_MetadataId` (ksmedia.h, verify).
pub const METADATA_ID_USB_VIDEO_HEADER: u32 = 2;

const FLAG_PTS: u8 = 0x04;
const FLAG_SCR: u8 = 0x08;

/// The timing fields of one UVC payload header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UvcHeader {
    pub flags: u8,
    pub pts: Option<u32>,
    /// The device clock (STC) and the device USB frame number (11 bits).
    pub scr: Option<(u32, u16)>,
}

/// Finds the UVC payload header in a metadata blob. `None` when the blob has no such item, or
/// the item is too short.
pub fn find_uvc_header(blob: &[u8]) -> Option<UvcHeader> {
    let mut i = 0;
    while i + 8 <= blob.len() {
        let id = u32::from_le_bytes(blob[i..i + 4].try_into().unwrap());
        let size = u32::from_le_bytes(blob[i + 4..i + 8].try_into().unwrap()) as usize;
        if size < 8 || i + size > blob.len() {
            return None;
        }
        if id == METADATA_ID_USB_VIDEO_HEADER {
            return parse_payload_header(&blob[i + 8..i + size]);
        }
        i += size;
    }
    None
}

/// Parses a UVC payload header: `bHeaderLength`, `bmHeaderInfo`, then PTS and SCR.
pub fn parse_payload_header(h: &[u8]) -> Option<UvcHeader> {
    if h.len() < 2 {
        return None;
    }
    let len = (h[0] as usize).min(h.len());
    let flags = h[1];
    let body = &h[2..len.max(2)];
    let mut at = 0;
    let pts = if flags & FLAG_PTS != 0 && body.len() >= 4 {
        at = 4;
        Some(u32::from_le_bytes(body[0..4].try_into().unwrap()))
    } else {
        None
    };
    let scr = if flags & FLAG_SCR != 0 && body.len() >= at + 6 {
        let stc = u32::from_le_bytes(body[at..at + 4].try_into().unwrap());
        let sof = u16::from_le_bytes([body[at + 4], body[at + 5]]) & 0x7FF;
        Some((stc, sof))
    } else {
        None
    };
    Some(UvcHeader { flags, pts, scr })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, data: &[u8]) -> Vec<u8> {
        let size = (8 + data.len()).div_ceil(8) * 8;
        let mut v = Vec::new();
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&(size as u32).to_le_bytes());
        v.extend_from_slice(data);
        v.resize(size, 0);
        v
    }

    #[test]
    fn the_uvc_header_is_found_after_other_items() {
        let mut uvc = vec![12u8, 0x8C | 0x02];
        uvc.extend_from_slice(&0x1122_3344u32.to_le_bytes());
        uvc.extend_from_slice(&0xAABB_CCDDu32.to_le_bytes());
        uvc.extend_from_slice(&0xF801u16.to_le_bytes());
        let mut blob = item(3, &[0; 20]);
        blob.extend(item(METADATA_ID_USB_VIDEO_HEADER, &uvc));
        let h = find_uvc_header(&blob).unwrap();
        assert_eq!(h.pts, Some(0x1122_3344));
        // The SOF keeps 11 bits.
        assert_eq!(h.scr, Some((0xAABB_CCDD, 0x001)));
    }

    #[test]
    fn a_header_without_pts_or_a_short_blob_gives_no_timing() {
        let h = find_uvc_header(&item(2, &[2, 0x80])).unwrap();
        assert_eq!((h.pts, h.scr), (None, None));
        assert_eq!(find_uvc_header(&item(1, &[0; 8])), None);
        assert_eq!(find_uvc_header(&[2, 0, 0, 0, 200, 0, 0, 0]), None);
    }
}
