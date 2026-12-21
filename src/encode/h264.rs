//! Small helpers for H.264 Annex B byte streams: split the NAL units, read the SPS fields that
//! the GVSP leader needs, and check the form of an access unit (spec `phase2-csi.md`, section 4).

/// The NAL unit types that the bridge looks at (ITU-T H.264 table 7-1).
pub mod nal {
    pub const SLICE: u8 = 1;
    pub const IDR: u8 = 5;
    pub const SEI: u8 = 6;
    pub const SPS: u8 = 7;
    pub const PPS: u8 = 8;
    pub const AUD: u8 = 9;
}

/// The NAL units of an Annex B byte stream, each without its start code. Trailing zero bytes
/// of a unit (trailing_zero_8bits, or the chunk padding) are removed.
pub fn split_nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut e = if k + 1 < starts.len() {
            starts[k + 1] - 3
        } else {
            data.len()
        };
        while e > s && data[e - 1] == 0 {
            e -= 1;
        }
        if e > s {
            out.push(&data[s..e]);
        }
    }
    out
}

/// The type of a NAL unit (its low 5 bits).
pub fn nal_type(unit: &[u8]) -> u8 {
    unit.first().map(|b| b & 0x1F).unwrap_or(0)
}

/// The fields of an SPS that the GVSP leader carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsInfo {
    pub profile_idc: u8,
    /// constraint_set0_flag is bit 7.
    pub constraint_flags: u8,
    pub level_idc: u8,
    /// chroma_format_idc: 0 = 4:0:0, 1 = 4:2:0. Only the High profiles write it; the others
    /// are 4:2:0.
    pub chroma_format_idc: u32,
}

/// Reads the first SPS of an access unit.
pub fn sps_info(au: &[u8]) -> Option<SpsInfo> {
    let sps = split_nal_units(au)
        .into_iter()
        .find(|u| nal_type(u) == nal::SPS)?;
    if sps.len() < 4 {
        return None;
    }
    let rbsp = unescape(&sps[1..]);
    let profile_idc = rbsp[0];
    let mut chroma_format_idc = 1;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        let mut r = BitReader::new(&rbsp[3..]);
        let _sps_id = r.ue()?;
        chroma_format_idc = r.ue()?;
    }
    Some(SpsInfo {
        profile_idc,
        constraint_flags: rbsp[1],
        level_idc: rbsp[2],
        chroma_format_idc,
    })
}

/// Whether an access unit has the form that the bridge sends: an SPS, a PPS and IDR slices
/// only, with no non-IDR slice.
pub fn is_self_contained_idr(au: &[u8]) -> bool {
    let types: Vec<u8> = split_nal_units(au).iter().map(|u| nal_type(u)).collect();
    types.contains(&nal::SPS)
        && types.contains(&nal::PPS)
        && types.contains(&nal::IDR)
        && !types.contains(&nal::SLICE)
}

/// Removes the emulation prevention bytes (0x000003) of a NAL unit payload.
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// Reads Exp-Golomb codes.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(b as u32)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let mut v = 0u32;
        for _ in 0..zeros {
            v = (v << 1) | self.bit()?;
        }
        Some((1u32 << zeros) - 1 + v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An SPS of x264 for High profile, level 5.0, 4:2:0: profile 100, flags 0, level 50,
    /// sps_id 0 (`1`), chroma_format_idc 1 (`010`).
    const SPS_HIGH: &[u8] = &[0x67, 100, 0x00, 50, 0b1010_0000];
    const PPS: &[u8] = &[0x68, 0xEE, 0x3C, 0x80];
    const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x00, 0x33];

    fn au(units: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }

    #[test]
    fn splits_units_with_both_start_code_lengths() {
        let mut data = au(&[SPS_HIGH, PPS]);
        data.extend_from_slice(&[0, 0, 1]);
        data.extend_from_slice(IDR);
        data.extend_from_slice(&[0, 0]); // padding
        let units = split_nal_units(&data);
        assert_eq!(units, vec![SPS_HIGH, PPS, IDR]);
    }

    #[test]
    fn reads_the_sps_fields() {
        let info = sps_info(&au(&[SPS_HIGH, PPS, IDR])).unwrap();
        assert_eq!(info.profile_idc, 100);
        assert_eq!(info.level_idc, 50);
        assert_eq!(info.chroma_format_idc, 1);
    }

    #[test]
    fn reads_a_4_0_0_sps() {
        // sps_id 0 (`1`), chroma_format_idc 0 (`1`).
        let sps: &[u8] = &[0x67, 100, 0x00, 40, 0b1100_0000];
        assert_eq!(sps_info(&au(&[sps])).unwrap().chroma_format_idc, 0);
    }

    #[test]
    fn checks_the_form_of_an_access_unit() {
        assert!(is_self_contained_idr(&au(&[SPS_HIGH, PPS, IDR])));
        assert!(!is_self_contained_idr(&au(&[IDR])));
        assert!(!is_self_contained_idr(&au(&[SPS_HIGH, PPS, &[0x41, 0x9A]])));
    }

    #[test]
    fn removes_emulation_prevention_bytes() {
        assert_eq!(unescape(&[0, 0, 3, 1, 0, 0, 3]), vec![0, 0, 1, 0, 0]);
    }
}
