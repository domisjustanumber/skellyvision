//! The native media types of a Media Foundation camera, the choice of one, and the exposure
//! unit of `IAMCameraControl` (log2 seconds).

use crate::frame::VideoMode;

/// One native media type of the first video stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeType {
    /// The index for `GetNativeMediaType`.
    pub index: u32,
    /// The FOURCC of the subtype, for example "MJPG", "YUY2" or "NV12".
    pub fourcc: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
}

impl NativeType {
    pub fn fps(&self) -> f64 {
        if self.fps_den == 0 {
            0.0
        } else {
            self.fps_num as f64 / self.fps_den as f64
        }
    }

    pub fn is_mjpeg(&self) -> bool {
        self.fourcc == "MJPG"
    }
}

/// The largest difference between a requested and a native frame rate.
pub const FPS_TOLERANCE: f64 = 0.5;

/// The MJPEG modes, largest size first, each with its rates highest first.
pub fn video_modes(types: &[NativeType]) -> Vec<VideoMode> {
    let mut out: Vec<VideoMode> = Vec::new();
    for t in types.iter().filter(|t| t.is_mjpeg() && t.fps() > 0.0) {
        let fps = (t.fps() * 1000.0).round() / 1000.0;
        match out
            .iter_mut()
            .find(|m| m.width == t.width && m.height == t.height)
        {
            Some(m) => {
                if !m.fps.iter().any(|f| (f - fps).abs() < 1e-6) {
                    m.fps.push(fps);
                }
            }
            None => out.push(VideoMode {
                width: t.width,
                height: t.height,
                fps: vec![fps],
            }),
        }
    }
    for m in &mut out {
        m.fps.sort_by(|a, b| b.total_cmp(a));
    }
    out.sort_by(|a, b| {
        (b.width as u64 * b.height as u64)
            .cmp(&(a.width as u64 * a.height as u64))
            .then(b.width.cmp(&a.width))
    });
    out
}

/// The native MJPEG type for `width` x `height` with the rate nearest to `fps`, within
/// [`FPS_TOLERANCE`]. Media Foundation lists a made-up NV12 type before each MJPG type, so the
/// choice checks the subtype of each type and never takes the first match by size.
pub fn choose(types: &[NativeType], width: u32, height: u32, fps: f64) -> Option<&NativeType> {
    types
        .iter()
        .filter(|t| t.is_mjpeg() && t.width == width && t.height == height)
        .filter(|t| (t.fps() - fps).abs() <= FPS_TOLERANCE)
        .min_by(|a, b| (a.fps() - fps).abs().total_cmp(&(b.fps() - fps).abs()))
}

/// The FOURCC of a Media Foundation video subtype GUID, whose first 4 bytes are the FOURCC.
pub fn fourcc_of(data1: u32) -> String {
    data1
        .to_le_bytes()
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

/// An exposure of `IAMCameraControl` (log2 seconds) in microseconds.
pub fn log2_s_to_us(v: i32) -> f64 {
    2f64.powi(v) * 1e6
}

/// The exposure values of a `GetRange` result, in microseconds, lowest first.
pub fn exposure_steps_us(min: i32, max: i32, step: i32) -> Vec<f64> {
    let step = step.max(1);
    let mut out = Vec::new();
    let mut v = min;
    while v <= max && out.len() < 64 {
        out.push(log2_s_to_us(v));
        v += step;
    }
    out
}

/// The `IAMCameraControl` value nearest to `us`, on the steps of the range.
pub fn us_to_log2_s(us: f64, min: i32, max: i32, step: i32) -> i32 {
    let step = step.max(1);
    let want = (us.max(1e-3) / 1e6).log2();
    let k = ((want - min as f64) / step as f64).round() as i64;
    let k_max = ((max - min) / step) as i64;
    min + (k.clamp(0, k_max.max(0)) as i32) * step
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(index: u32, fourcc: &str, w: u32, h: u32, num: u32) -> NativeType {
        NativeType {
            index,
            fourcc: fourcc.into(),
            width: w,
            height: h,
            fps_num: num,
            fps_den: 1,
        }
    }

    #[test]
    fn the_choice_skips_the_nv12_twin_of_each_mjpg_type() {
        let types = vec![
            t(0, "NV12", 1920, 1080, 60),
            t(1, "MJPG", 1920, 1080, 60),
            t(2, "NV12", 1920, 1080, 30),
            t(3, "MJPG", 1920, 1080, 30),
            t(4, "YUY2", 640, 480, 30),
        ];
        assert_eq!(choose(&types, 1920, 1080, 30.0).unwrap().index, 3);
        assert_eq!(choose(&types, 1920, 1080, 59.94).unwrap().index, 1);
        assert!(choose(&types, 1920, 1080, 45.0).is_none());
        assert!(choose(&types, 640, 480, 30.0).is_none());
        let modes = video_modes(&types);
        assert_eq!(modes.len(), 1);
        assert_eq!(modes[0].fps, vec![60.0, 30.0]);
    }

    #[test]
    fn modes_are_largest_first() {
        let types = vec![
            t(0, "MJPG", 640, 480, 30),
            t(1, "MJPG", 1280, 720, 60),
            t(2, "MJPG", 1280, 720, 30),
        ];
        let m = video_modes(&types);
        assert_eq!((m[0].width, m[1].width), (1280, 640));
    }

    #[test]
    fn exposure_is_in_powers_of_two_seconds() {
        assert_eq!(log2_s_to_us(-6), 15_625.0);
        assert_eq!(us_to_log2_s(15_625.0, -13, -1, 1), -6);
        assert_eq!(us_to_log2_s(20_000.0, -13, -1, 1), -6);
        assert_eq!(us_to_log2_s(1.0, -13, -1, 1), -13);
        assert_eq!(us_to_log2_s(10e6, -13, -1, 1), -1);
        let s = exposure_steps_us(-13, -1, 1);
        assert_eq!(s.len(), 13);
        assert_eq!(s[0], log2_s_to_us(-13));
    }

    #[test]
    fn fourcc_reads_the_first_guid_word() {
        assert_eq!(fourcc_of(0x4750_4A4D), "MJPG");
        assert_eq!(fourcc_of(0x3231_564E), "NV12");
    }
}
