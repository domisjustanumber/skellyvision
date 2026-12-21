//! UVC metadata blocks (V4L2_META_FMT_UVC, kernel `struct uvc_meta_buf`).
//!
//! Each block is packed, little-endian:
//!
//! | Bytes | Field                                                          |
//! |-------|----------------------------------------------------------------|
//! | 0-7   | `ns`: host CLOCK_MONOTONIC time when the packet was handled     |
//! | 8-9   | `sof`: the host USB frame number at that time                   |
//! | 10    | `length`: the UVC payload header length, these 2 bytes included |
//! | 11    | `flags`: the UVC payload header `bmHeaderInfo`                  |
//! | 12-   | the rest of the payload header: PTS (4) if flag 0x04, then SCR  |
//! |       | (STC 4, SOF 2) if flag 0x08                                     |
//!
//! The kernel adds a block when the header has a new SCR, or for the first packet of a frame.
//! Source: the kernel documentation of V4L2_META_FMT_UVC (verify against the running kernel).

/// `bmHeaderInfo` bit: the header has a PTS.
pub const FLAG_PTS: u8 = 0x04;
/// `bmHeaderInfo` bit: the header has an SCR.
pub const FLAG_SCR: u8 = 0x08;
/// `bmHeaderInfo` bit: end of frame.
pub const FLAG_EOF: u8 = 0x02;

/// One metadata block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetaBlock {
    pub host_ns: u64,
    /// The host USB frame number (11 bits are used).
    pub host_sof: u16,
    pub flags: u8,
    pub pts: Option<u32>,
    /// The device clock (STC) and the device USB frame number (11 bits).
    pub scr: Option<(u32, u16)>,
}

const FIXED: usize = 12;

/// Parses the blocks of one metadata buffer. `data` must be cut to `bytesused`. A block that
/// does not fit ends the list.
pub fn parse(data: &[u8]) -> Vec<MetaBlock> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + FIXED <= data.len() {
        let host_ns = u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
        let host_sof = u16::from_le_bytes([data[i + 8], data[i + 9]]);
        let length = data[i + 10] as usize;
        let flags = data[i + 11];
        if length < 2 || i + 10 + length > data.len() {
            break;
        }
        let hdr = &data[i + 12..i + 10 + length];
        let mut at = 0;
        let pts = if flags & FLAG_PTS != 0 && hdr.len() >= at + 4 {
            at += 4;
            Some(u32::from_le_bytes(hdr[0..4].try_into().unwrap()))
        } else {
            None
        };
        let scr = if flags & FLAG_SCR != 0 && hdr.len() >= at + 6 {
            let stc = u32::from_le_bytes(hdr[at..at + 4].try_into().unwrap());
            let sof = u16::from_le_bytes([hdr[at + 4], hdr[at + 5]]) & 0x7FF;
            Some((stc, sof))
        } else {
            None
        };
        out.push(MetaBlock {
            host_ns,
            host_sof,
            flags,
            pts,
            scr,
        });
        i += 10 + length;
    }
    out
}

/// The PTS of the frame, and the SCR of the same block: the last block with a PTS that is not zero.
/// The first packets of a frame can still have the PTS of the previous frame.
pub fn frame_times(blocks: &[MetaBlock]) -> (Option<u32>, Option<(u32, u16)>) {
    match blocks.iter().rev().find(|b| b.pts.is_some_and(|p| p != 0)) {
        Some(b) => (b.pts, b.scr),
        None => (None, None),
    }
}

/// Writes one block in the kernel layout. For tests and the simulator.
pub fn encode(b: &MetaBlock) -> Vec<u8> {
    let mut hdr = Vec::new();
    let mut flags = b.flags & !(FLAG_PTS | FLAG_SCR);
    if let Some(p) = b.pts {
        flags |= FLAG_PTS;
        hdr.extend_from_slice(&p.to_le_bytes());
    }
    if let Some((stc, sof)) = b.scr {
        flags |= FLAG_SCR;
        hdr.extend_from_slice(&stc.to_le_bytes());
        hdr.extend_from_slice(&sof.to_le_bytes());
    }
    let mut d = Vec::with_capacity(FIXED + hdr.len());
    d.extend_from_slice(&b.host_ns.to_le_bytes());
    d.extend_from_slice(&b.host_sof.to_le_bytes());
    d.push((2 + hdr.len()) as u8);
    d.push(flags);
    d.extend_from_slice(&hdr);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_block_gives_the_pts_of_the_frame() {
        let block = |pts, stc| MetaBlock {
            host_ns: 1,
            host_sof: 1,
            flags: FLAG_PTS | FLAG_SCR,
            pts: Some(pts),
            scr: Some((stc, 5)),
        };
        // The first packet has the PTS of the previous frame.
        let blocks = [block(100, 510), block(500, 520), block(500, 530)];
        assert_eq!(frame_times(&blocks), (Some(500), Some((530, 5))));
        assert_eq!(frame_times(&[block(0, 510)]), (None, None));
        assert_eq!(frame_times(&[]), (None, None));
    }

    #[test]
    fn blocks_round_trip() {
        let a = MetaBlock {
            host_ns: 123_456_789,
            host_sof: 1999,
            flags: FLAG_PTS | FLAG_SCR | 0x80,
            pts: Some(0xDEAD_BEEF),
            scr: Some((0x0102_0304, 0x7FF)),
        };
        let b = MetaBlock {
            host_ns: 5,
            host_sof: 7,
            flags: FLAG_SCR,
            pts: None,
            scr: Some((9, 10)),
        };
        let c = MetaBlock {
            host_ns: 6,
            host_sof: 8,
            flags: FLAG_EOF,
            pts: None,
            scr: None,
        };
        let mut d = encode(&a);
        d.extend(encode(&b));
        d.extend(encode(&c));
        assert_eq!(parse(&d), vec![a, b, c]);
        // A cut block is left out.
        assert_eq!(parse(&d[..d.len() - 1]), vec![a, b]);
    }

    #[test]
    fn sof_keeps_11_bits() {
        let mut d = encode(&MetaBlock {
            host_ns: 1,
            host_sof: 1,
            flags: 0,
            pts: None,
            scr: Some((1, 0x7FF)),
        });
        let n = d.len();
        d[n - 1] = 0xFF;
        assert_eq!(parse(&d)[0].scr, Some((1, 0x7FF)));
    }
}
