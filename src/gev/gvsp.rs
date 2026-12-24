// Parts of this file are ported from viva-genicam, crates/viva-fake-gige/src/gvsp.rs, at commit
// dc461feb6fe6b5231eed8d85e7d725a791986655. Copyright (c) 2025 Vitaly Vorobyev. MIT licence.
// See LICENSES/viva-genicam-MIT.txt.

//! GVSP blocks for JPEG and H.264 frames: the leader, the data packets and the trailer.
//!
//! The bridge always uses extended ids (GEV 2.0): a 64-bit block id and a 32-bit packet id.
//!
//! | Bytes | Extended-id header (20) |
//! |-------|-------------------------|
//! | 0-1   | status                  |
//! | 2-3   | flags (0)               |
//! | 4     | `0x80` or packet format |
//! | 5-7   | 0                       |
//! | 8-15  | block id                |
//! | 16-19 | packet id               |
//!
//! The JPEG leader (payload type `0x0006`, or `0x4006` with extended chunks) is, after the
//! header: field info (1), generic flags (1), payload type (2), timestamp (8), payload data
//! size (8), timestamp tick frequency (8), data format (4). This is the layout that the
//! Wireshark GVSP dissector reads (`dissect_jpeg_leader`). Verify against the standard.
//!
//! The H.264 leader (payload type `0x0008`, or `0x4008` with extended chunks) is, after the
//! header: field info (1), reserved (1), payload type (2), payload data size (8), reserved (1),
//! packetization mode (1), packet size (2), reserved (1), profile_idc (1), constraint flags cs0
//! to cs3 (1), level_idc (1), sprop-interleaving-depth (2), sprop-max-don-diff (2),
//! sprop-deint-buf-req (4), sprop-init-buf-time (4). This is the layout of
//! `dissect_h264_leader`. It has no timestamp, so the receiver takes start of exposure from
//! `ChunkTimestamp` (spec `phase2-csi.md`, section 4). Verify against the standard.
//!
//! The JPEG and H.264 trailers are generic: reserved (2), payload type (2). With extended chunks it adds the
//! chunk data payload length (4) and the chunk layout id (4) (`dissect_extra_chunk_info`).
//!
//! With chunks, the payload is a chunk payload: the JPEG bytes are the first chunk, then each
//! other chunk. Each chunk is its data, then its tag: chunk id (4), data length (4), big-endian.
//! A receiver reads the tags from the end.

use super::consts::*;

/// One chunk: its id and its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: u32,
    pub data: Vec<u8>,
}

/// Bytes of a chunk tag.
pub const CHUNK_TAG_LEN: usize = 8;

/// Lays out a chunk payload: the JPEG as the first chunk, then each chunk of `chunks`.
///
/// Chunk data lengths must be multiples of 4 (verify against the standard), so up to 3 zero
/// bytes follow the JPEG end-of-image marker inside the JPEG chunk. JPEG decoders ignore bytes
/// after the end-of-image marker. Without chunks, the payload is the JPEG with no padding.
pub fn chunk_payload(jpeg_chunk_id: u32, jpeg: &[u8], chunks: &[Chunk]) -> Vec<u8> {
    let padded = jpeg.len().next_multiple_of(4);
    let total = padded
        + CHUNK_TAG_LEN
        + chunks
            .iter()
            .map(|c| c.data.len() + CHUNK_TAG_LEN)
            .sum::<usize>();
    let mut buf = Vec::with_capacity(total);
    buf.extend_from_slice(jpeg);
    buf.resize(padded, 0);
    buf.extend_from_slice(&jpeg_chunk_id.to_be_bytes());
    buf.extend_from_slice(&(padded as u32).to_be_bytes());
    for c in chunks {
        buf.extend_from_slice(&c.data);
        buf.extend_from_slice(&c.id.to_be_bytes());
        buf.extend_from_slice(&(c.data.len() as u32).to_be_bytes());
    }
    buf
}

/// Reads a chunk payload from its end. Returns `(id, data)` pairs in payload order.
/// Used by the tests and by the receiver in `client`.
pub fn parse_chunks(payload: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    let mut out = Vec::new();
    let mut end = payload.len();
    while end > 0 {
        if end < CHUNK_TAG_LEN {
            return None;
        }
        let tag = &payload[end - CHUNK_TAG_LEN..end];
        let id = u32::from_be_bytes(tag[0..4].try_into().unwrap());
        let len = u32::from_be_bytes(tag[4..8].try_into().unwrap()) as usize;
        let data_end = end - CHUNK_TAG_LEN;
        if len > data_end {
            return None;
        }
        out.push((id, &payload[data_end - len..data_end]));
        end = data_end - len;
    }
    out.reverse();
    Some(out)
}

/// What one block looks like on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSpec {
    pub block_id: u64,
    /// `GevSCPSPacketSize`: the IP datagram size of a data packet.
    pub packet_size: u32,
    /// The payload type: `0x0006`, or `0x4006` with chunks.
    pub payload_type: u16,
    /// Start of exposure, in device ticks.
    pub timestamp: u64,
    /// The PFNC code of the decoded image (the "data format" field).
    pub data_format: u32,
    /// The chunk layout id. It changes when the set of chunks changes.
    pub chunk_layout_id: u32,
    /// The fields of the H.264 leader. `None` for a JPEG block.
    pub h264: Option<H264Leader>,
}

/// The fields of an H.264 leader, from the SPS of the access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct H264Leader {
    pub profile_idc: u8,
    /// The constraint_set flags byte of the SPS: cs0 is bit 7.
    pub constraint_flags: u8,
    pub level_idc: u8,
}

/// The packetization mode in the H.264 leader. The payload is one access unit in Annex B form
/// (start codes), as one block. Verify the value against the standard.
pub const H264_PACKETIZATION_MODE: u8 = 1;

impl BlockSpec {
    pub fn has_chunks(&self) -> bool {
        self.payload_type & PAYLOAD_TYPE_EXTENDED_CHUNK != 0
    }

    /// Payload bytes that one data packet carries.
    pub fn payload_stride(&self) -> usize {
        (self.packet_size as usize).saturating_sub(IP_UDP_OVERHEAD + GVSP_EXTENDED_HEADER_LEN)
    }
}

fn put_header(buf: &mut Vec<u8>, block_id: u64, status: u16, format: u8, packet_id: u32) {
    buf.extend_from_slice(&status.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.push(GVSP_EXTENDED_ID_FLAG | format);
    buf.extend_from_slice(&[0, 0, 0]);
    buf.extend_from_slice(&block_id.to_be_bytes());
    buf.extend_from_slice(&packet_id.to_be_bytes());
}

/// The leader. `payload_len` is the total payload: the frame bytes, or the chunk payload.
pub fn leader(spec: &BlockSpec, payload_len: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(GVSP_EXTENDED_HEADER_LEN + 32);
    put_header(&mut buf, spec.block_id, 0, GVSP_FORMAT_LEADER, 0);
    if let Some(h) = &spec.h264 {
        buf.push(0); // field info
        buf.push(0); // reserved
        buf.extend_from_slice(&spec.payload_type.to_be_bytes());
        buf.extend_from_slice(&(payload_len as u64).to_be_bytes());
        buf.push(0); // reserved
        buf.push(H264_PACKETIZATION_MODE);
        buf.extend_from_slice(&(spec.packet_size.min(u16::MAX as u32) as u16).to_be_bytes());
        buf.push(0); // reserved
        buf.push(h.profile_idc);
        buf.push(h.constraint_flags & 0xF0);
        buf.push(h.level_idc);
        buf.extend_from_slice(&0u16.to_be_bytes()); // sprop-interleaving-depth
        buf.extend_from_slice(&0u16.to_be_bytes()); // sprop-max-don-diff
        buf.extend_from_slice(&0u32.to_be_bytes()); // sprop-deint-buf-req
        buf.extend_from_slice(&0u32.to_be_bytes()); // sprop-init-buf-time
        return buf;
    }
    buf.push(0); // field info
    buf.push(0); // generic flags
    buf.extend_from_slice(&spec.payload_type.to_be_bytes());
    buf.extend_from_slice(&spec.timestamp.to_be_bytes());
    buf.extend_from_slice(&(payload_len as u64).to_be_bytes());
    buf.extend_from_slice(&TICK_FREQUENCY_HZ.to_be_bytes());
    buf.extend_from_slice(&spec.data_format.to_be_bytes());
    buf
}

/// The generic trailer.
pub fn trailer(spec: &BlockSpec, packet_id: u32, payload_len: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(GVSP_EXTENDED_HEADER_LEN + 12);
    put_header(&mut buf, spec.block_id, 0, GVSP_FORMAT_TRAILER, packet_id);
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&spec.payload_type.to_be_bytes());
    if spec.has_chunks() {
        buf.extend_from_slice(&(payload_len as u32).to_be_bytes());
        buf.extend_from_slice(&spec.chunk_layout_id.to_be_bytes());
    }
    buf
}

/// The header of a data packet. The payload bytes follow it.
pub fn payload_header(block_id: u64, packet_id: u32) -> [u8; GVSP_EXTENDED_HEADER_LEN] {
    let mut v = Vec::with_capacity(GVSP_EXTENDED_HEADER_LEN);
    put_header(&mut v, block_id, 0, GVSP_FORMAT_PAYLOAD, packet_id);
    v.try_into().unwrap()
}

/// A header-only packet that carries a status: the answer to a resend request for a packet
/// that the bridge does not hold.
pub fn header_only(block_id: u64, packet_id: u32, status: u16) -> Vec<u8> {
    let mut buf = Vec::with_capacity(GVSP_EXTENDED_HEADER_LEN);
    put_header(&mut buf, block_id, status, GVSP_FORMAT_PAYLOAD, packet_id);
    buf
}

/// The test packet: `packet_size - 28` bytes, a payload header then zeros. The receiver checks
/// only its size.
pub fn test_packet(packet_size: u32) -> Vec<u8> {
    let len = (packet_size as usize).saturating_sub(IP_UDP_OVERHEAD);
    let mut buf = header_only(0, 0, 0);
    buf.resize(len.max(GVSP_EXTENDED_HEADER_LEN), 0);
    buf
}

/// A block, ready to send: each datagram in order. Datagram `i` has packet id `i`.
#[derive(Debug, Clone)]
pub struct Block {
    pub block_id: u64,
    pub datagrams: Vec<Vec<u8>>,
}

impl Block {
    /// Builds every datagram of one block: the leader, `payload` split at the stride, and the
    /// trailer.
    pub fn build(spec: &BlockSpec, payload: &[u8]) -> Block {
        let stride = spec.payload_stride().max(1);
        let mut datagrams = Vec::with_capacity(payload.len() / stride + 3);
        datagrams.push(leader(spec, payload.len()));
        let mut packet_id = 1u32;
        for piece in payload.chunks(stride) {
            let mut d = Vec::with_capacity(GVSP_EXTENDED_HEADER_LEN + piece.len());
            d.extend_from_slice(&payload_header(spec.block_id, packet_id));
            d.extend_from_slice(piece);
            datagrams.push(d);
            packet_id += 1;
        }
        datagrams.push(trailer(spec, packet_id, payload.len()));
        Block {
            block_id: spec.block_id,
            datagrams,
        }
    }

    /// Bytes on the wire, with the IP and UDP headers.
    pub fn wire_bytes(&self) -> usize {
        self.datagrams
            .iter()
            .map(|d| d.len() + IP_UDP_OVERHEAD)
            .sum()
    }
}

/// A parsed GVSP header. Used by the receiver in `client` and by the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHeader {
    pub status: u16,
    pub format: u8,
    pub extended: bool,
    pub block_id: u64,
    pub packet_id: u32,
    pub header_len: usize,
}

pub fn parse_header(d: &[u8]) -> Option<ParsedHeader> {
    if d.len() < GVSP_HEADER_LEN {
        return None;
    }
    let status = u16::from_be_bytes([d[0], d[1]]);
    let fmt = d[4];
    if fmt & GVSP_EXTENDED_ID_FLAG != 0 {
        if d.len() < GVSP_EXTENDED_HEADER_LEN {
            return None;
        }
        Some(ParsedHeader {
            status,
            format: fmt & 0x7F,
            extended: true,
            block_id: u64::from_be_bytes(d[8..16].try_into().unwrap()),
            packet_id: u32::from_be_bytes(d[16..20].try_into().unwrap()),
            header_len: GVSP_EXTENDED_HEADER_LEN,
        })
    } else {
        Some(ParsedHeader {
            status,
            format: fmt & 0x7F,
            extended: false,
            block_id: u64::from(u16::from_be_bytes([d[2], d[3]])),
            packet_id: u32::from_be_bytes([0, d[5], d[6], d[7]]),
            header_len: GVSP_HEADER_LEN,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> BlockSpec {
        BlockSpec {
            block_id: 0x0102_0304_0506_0708,
            packet_size: 1500,
            payload_type: PAYLOAD_TYPE_JPEG | PAYLOAD_TYPE_EXTENDED_CHUNK,
            timestamp: 0x1122_3344_5566_7788,
            data_format: 0x0210_0032,
            chunk_layout_id: 0xCAFE_0001,
            h264: None,
        }
    }

    /// The H.264 leader written field by field from the dissector's table.
    #[test]
    fn h264_leader_matches_the_field_table() {
        let mut s = spec();
        s.payload_type = PAYLOAD_TYPE_H264 | PAYLOAD_TYPE_EXTENDED_CHUNK;
        s.h264 = Some(H264Leader {
            profile_idc: 100,
            constraint_flags: 0x0C,
            level_idc: 50,
        });
        #[rustfmt::skip]
        let expected: Vec<u8> = vec![
            0x00, 0x00, 0x00, 0x00, 0x81, 0x00, 0x00, 0x00, // header
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, // block id
            0x00, 0x00, 0x00, 0x00,                         // packet id 0
            0x00,                                           // field info
            0x00,                                           // reserved
            0x40, 0x08,                                     // payload type
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x39, // payload data size 12345
            0x00,                                           // reserved
            0x01,                                           // packetization mode
            0x05, 0xDC,                                     // packet size 1500
            0x00,                                           // reserved
            100,                                            // profile_idc
            0x00,                                           // cs0 to cs3 (low bits cleared)
            50,                                             // level_idc
            0x00, 0x00,                                     // sprop-interleaving-depth
            0x00, 0x00,                                     // sprop-max-don-diff
            0x00, 0x00, 0x00, 0x00,                         // sprop-deint-buf-req
            0x00, 0x00, 0x00, 0x00,                         // sprop-init-buf-time
        ];
        assert_eq!(leader(&s, 12345), expected);
    }

    /// The leader written field by field from the dissector's table.
    #[test]
    fn jpeg_leader_matches_the_field_table() {
        #[rustfmt::skip]
        let expected: Vec<u8> = vec![
            0x00, 0x00,                                     // status
            0x00, 0x00,                                     // flags
            0x81,                                           // EI | leader
            0x00, 0x00, 0x00,                               // unused
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, // block id
            0x00, 0x00, 0x00, 0x00,                         // packet id 0
            0x00,                                           // field info
            0x00,                                           // generic flags
            0x40, 0x06,                                     // payload type
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, // timestamp
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x39, // payload data size 12345
            0x00, 0x00, 0x00, 0x00, 0x3B, 0x9A, 0xCA, 0x00, // tick frequency 1e9
            0x02, 0x10, 0x00, 0x32,                         // data format
        ];
        assert_eq!(leader(&spec(), 12345), expected);
    }

    #[test]
    fn chunk_trailer_adds_length_and_layout() {
        let t = trailer(&spec(), 7, 0x2C);
        assert_eq!(t.len(), 20 + 12);
        assert_eq!(t[4], 0x82);
        assert_eq!(&t[16..20], &7u32.to_be_bytes());
        assert_eq!(
            &t[20..],
            &[0, 0, 0x40, 0x06, 0, 0, 0, 0x2C, 0xCA, 0xFE, 0x00, 0x01]
        );
        let mut s = spec();
        s.payload_type = PAYLOAD_TYPE_JPEG;
        assert_eq!(trailer(&s, 7, 0x2C).len(), 24);
    }

    #[test]
    fn a_block_splits_at_the_stride() {
        let s = spec();
        assert_eq!(s.payload_stride(), 1500 - 28 - 20);
        let payload = vec![0xAB; 1452 * 2 + 10];
        let b = Block::build(&s, &payload);
        assert_eq!(b.datagrams.len(), 1 + 3 + 1);
        for (i, d) in b.datagrams.iter().enumerate() {
            let h = parse_header(d).unwrap();
            assert_eq!(h.packet_id as usize, i);
            assert_eq!(h.block_id, s.block_id);
        }
        assert_eq!(b.datagrams[1].len(), 1472);
        assert_eq!(b.datagrams[3].len(), 30);
        let total: usize = b.datagrams[1..4].iter().map(|d| d.len() - 20).sum();
        assert_eq!(total, payload.len());
    }

    #[test]
    fn chunks_round_trip() {
        let jpeg = [0xFF, 0xD8, 0x01, 0xFF, 0xD9];
        let chunks = [
            Chunk {
                id: 7,
                data: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            Chunk {
                id: 9,
                data: vec![9, 9, 9, 9],
            },
        ];
        let p = chunk_payload(1, &jpeg, &chunks);
        let parsed = parse_chunks(&p).unwrap();
        assert_eq!(parsed.len(), 3);
        // The JPEG chunk is padded to a multiple of 4 with zeros after the end-of-image marker.
        assert_eq!(parsed[0], (1, &[0xFF, 0xD8, 0x01, 0xFF, 0xD9, 0, 0, 0][..]));
        assert_eq!(p.len() % 4, 0);
        assert_eq!(parsed[1].0, 7);
        assert_eq!(parsed[2], (9, &[9u8, 9, 9, 9][..]));
    }

    #[test]
    fn test_packet_has_the_datagram_size() {
        assert_eq!(test_packet(1500).len(), 1472);
        assert_eq!(test_packet(9000).len(), 8972);
    }

    #[test]
    fn header_only_carries_the_status() {
        let p = header_only(7, 9, status::PACKET_UNAVAILABLE);
        assert_eq!(&p[..5], &[0x80, 0x0C, 0x00, 0x00, 0x83]);
        let h = parse_header(&p).unwrap();
        assert_eq!((h.block_id, h.packet_id, h.status), (7, 9, 0x800C));
    }
}
