//! H.264 encoding for the sources that send raw frames: CSI cameras and the Y8 replay source
//! (spec `phase2-csi.md`, section 4).
//!
//! Each source gives the encoder one NV12 picture for each frame: the sensor's 8-bit luma, and
//! a chroma plane that is flat at 128, or the colour of a colour camera. The encoder makes one access unit for each picture: an
//! SPS, a PPS and one IDR picture, so that each frame decodes alone.
//!
//! | Back end  | Feature     | Use                                                        |
//! |-----------|-------------|------------------------------------------------------------|
//! | [`mpp`]   | `rockchip`  | The hardware encoder of Rockchip SoCs, through MPP          |
//! | [`x264`]  | `test-x264` | x264 through the `ffmpeg` program, for tests on any system |
//!
//! The x264 back end is only for tests. It is never in a release build, because x264 is
//! GPL-2.0. It runs `ffmpeg` as a separate program, so the bridge does not link x264.

pub mod h264;
#[cfg(all(target_os = "linux", feature = "rockchip"))]
pub mod mpp;
#[cfg(feature = "test-x264")]
pub mod x264;

use anyhow::{Result, bail};

/// The chroma value of a monochrome picture (spec `phase2-csi.md`, section 4).
pub const FLAT_CHROMA: u8 = 128;

/// The highest bitrate of the encoder, in bits per second (the VEPU511 rating, verify).
pub const MAX_ENCODER_BITRATE_BPS: u64 = 200_000_000;
pub const MIN_ENCODER_BITRATE_BPS: u64 = 1_000_000;
/// The pixels in each second that the encoder takes, for all streams together. The encoder of the
/// RV1126B took 271 to 297 million with one stream and 336 to 348 with two (ADR-VYB4).
pub const ENCODER_BUDGET_PX_PER_S: f64 = 250e6;
/// The highest GOP length and QP. The lowest of each is 1.
pub const MAX_GOP: u32 = 1000;
pub const MAX_QP: u32 = 51;

/// Rounds `v` up to a multiple of `a`.
pub fn align_up(v: u32, a: u32) -> u32 {
    v.div_ceil(a) * a
}

/// The memory layout of an NV12 picture: a luma plane of `hor_stride` x `ver_stride` bytes,
/// then an interleaved chroma plane of half that size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nv12Layout {
    pub width: u32,
    pub height: u32,
    /// Bytes from one luma row to the next. The chroma rows use the same stride.
    pub hor_stride: u32,
    /// Rows of the luma plane, with the padding rows.
    pub ver_stride: u32,
    /// The chroma is real. Without it, the picture is mono with flat chroma.
    pub colour: bool,
}

impl Nv12Layout {
    /// The layout for a picture of `width` x `height` with a luma stride of at least
    /// `min_stride` bytes. Both strides are multiples of 16, as the Rockchip encoders need.
    pub fn new(width: u32, height: u32, min_stride: u32) -> Self {
        Self {
            width,
            height,
            hor_stride: align_up(width.max(min_stride), 16),
            ver_stride: align_up(height, 16),
            colour: false,
        }
    }

    /// The layout of a colour picture of the ISP: the chroma plane starts immediately after the last
    /// luma row.
    pub fn colour(width: u32, height: u32, min_stride: u32) -> Self {
        Self {
            ver_stride: height,
            colour: true,
            ..Self::new(width, height, min_stride)
        }
    }

    /// Bytes of the luma plane, with its padding rows.
    pub fn luma_size(&self) -> usize {
        self.hor_stride as usize * self.ver_stride as usize
    }

    /// Where the chroma plane starts.
    pub fn chroma_offset(&self) -> usize {
        self.luma_size()
    }

    /// Bytes of a buffer for the whole picture. The ISP driver refuses a buffer without room for a
    /// multiple of 16 rows, also when the chroma starts after fewer rows.
    pub fn size(&self) -> usize {
        self.hor_stride as usize * align_up(self.ver_stride, 16) as usize * 3 / 2
    }

    /// A new picture: black luma and flat chroma.
    pub fn blank(&self) -> Vec<u8> {
        let mut v = vec![0u8; self.size()];
        v[self.chroma_offset()..].fill(FLAT_CHROMA);
        v
    }

    /// Copies `rows` of 8-bit luma (`src_stride` bytes apart) into the luma plane of `dst`.
    pub fn put_luma(&self, dst: &mut [u8], src: &[u8], src_stride: usize) -> Result<()> {
        let w = self.width as usize;
        let h = self.height as usize;
        if src_stride < w || src.len() < src_stride * (h - 1) + w {
            bail!("the luma data is smaller than {w}x{h}");
        }
        if dst.len() < self.size() {
            bail!("the NV12 buffer is smaller than its layout");
        }
        let ds = self.hor_stride as usize;
        for y in 0..h {
            dst[y * ds..y * ds + w].copy_from_slice(&src[y * src_stride..y * src_stride + w]);
        }
        Ok(())
    }
}

/// How the encoder makes the stream (spec `phase2-csi.md`, section 4, and the GenICam
/// features of section 6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncoderSettings {
    /// Frames from one IDR frame to the next. 1 makes each frame an IDR frame (all-intra).
    pub gop: u32,
    /// The QP range of the rate control.
    pub qp_min: u32,
    pub qp_max: u32,
    /// The highest bitrate. The rate control uses it as its target (VBR).
    pub max_bitrate_bps: u64,
}

impl Default for EncoderSettings {
    /// The defaults until step 2a measures better values (spec `phase2-csi.md`, section 9).
    fn default() -> Self {
        Self {
            gop: 1,
            qp_min: 10,
            qp_max: 40,
            max_bitrate_bps: MAX_ENCODER_BITRATE_BPS,
        }
    }
}

impl EncoderSettings {
    /// The settings with each value moved into its allowed range.
    pub fn clamped(mut self) -> Self {
        self.gop = self.gop.clamp(1, MAX_GOP);
        self.qp_max = self.qp_max.clamp(1, MAX_QP);
        self.qp_min = self.qp_min.clamp(1, self.qp_max);
        self.max_bitrate_bps = self
            .max_bitrate_bps
            .clamp(MIN_ENCODER_BITRATE_BPS, MAX_ENCODER_BITRATE_BPS);
        self
    }
}

/// What one encode session needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncodeParams {
    pub layout: Nv12Layout,
    pub fps: f64,
    pub settings: EncoderSettings,
}

/// The pixels of one picture.
#[derive(Debug)]
pub enum PictureData<'a> {
    /// An NV12 picture in memory, in the layout of the session.
    Cpu(&'a [u8]),
    /// An NV12 picture in a DMA buffer, in the layout of the session. The encoder reads it
    /// with no copy.
    DmaBuf { fd: i32, len: usize },
}

/// One picture to encode. `tag` comes back with its access unit.
#[derive(Debug)]
pub struct Picture<'a> {
    pub tag: u64,
    pub data: PictureData<'a>,
}

/// One access unit, in Annex B form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    pub tag: u64,
    pub data: Vec<u8>,
}

/// An H.264 encoder.
pub trait Encoder: Send {
    /// A short name for logs, for example "mpp".
    fn name(&self) -> &'static str;
    /// Starts a session. A running session stops first.
    fn start(&mut self, params: &EncodeParams) -> Result<()>;
    /// Encodes one picture. Returns the access units that are complete now, oldest first. An
    /// encoder with a delay returns the unit of an earlier picture, or none.
    fn encode(&mut self, picture: Picture<'_>) -> Result<Vec<Encoded>>;
    /// Returns the access units that the encoder still holds.
    fn flush(&mut self) -> Result<Vec<Encoded>>;
    fn stop(&mut self);
}

/// The encoder back ends that a config can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EncoderKind {
    /// The Rockchip hardware encoder (feature `rockchip`).
    Mpp,
    /// x264 through `ffmpeg`, for tests (feature `test-x264`).
    X264,
}

impl EncoderKind {
    /// The encoder of this build when the config names none: MPP in a `rockchip` build, else
    /// x264 in a `test-x264` build.
    pub fn default_for_build() -> Option<Self> {
        if cfg!(all(target_os = "linux", feature = "rockchip")) {
            Some(Self::Mpp)
        } else if cfg!(feature = "test-x264") {
            Some(Self::X264)
        } else {
            None
        }
    }
}

/// Makes an encoder of this kind, if this build has it.
pub fn new_encoder(kind: EncoderKind) -> Result<Box<dyn Encoder>> {
    match kind {
        EncoderKind::Mpp => {
            #[cfg(all(target_os = "linux", feature = "rockchip"))]
            {
                return Ok(Box::new(mpp::MppEncoder::new()?));
            }
            #[allow(unreachable_code)]
            {
                bail!("this build has no MPP encoder: build with the feature `rockchip` on Linux")
            }
        }
        EncoderKind::X264 => {
            #[cfg(feature = "test-x264")]
            {
                return Ok(Box::new(x264::X264Encoder::new()));
            }
            #[allow(unreachable_code)]
            {
                bail!("this build has no x264 encoder: build with the feature `test-x264`")
            }
        }
    }
}

/// A synthetic colour picture, and the check of its decoded form.
#[cfg(test)]
pub(crate) mod colour_patches {
    use std::path::Path;
    use std::process::Command;

    use super::Nv12Layout;

    /// The patches as R, G, B, in 3 rows of 4.
    const PATCHES: [[u8; 3]; 12] = [
        [0, 0, 0],
        [64, 64, 64],
        [128, 128, 128],
        [255, 255, 255],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [0, 255, 255],
        [255, 0, 255],
        [200, 140, 110],
        [20, 60, 50],
    ];

    /// Full-range BT.601, which the SPS names (ADR-TT2S).
    fn ycbcr([r, g, b]: [u8; 3]) -> [u8; 3] {
        let (r, g, b) = (r as f64, g as f64, b as f64);
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        // `as u8` limits the value to 0 to 255.
        [y, 128.0 + (b - y) / 1.772, 128.0 + (r - y) / 1.402].map(|v| v.round() as u8)
    }

    /// Paints the patches into an NV12 picture.
    pub fn paint(l: &Nv12Layout, picture: &mut [u8]) {
        let (w, h, stride) = (l.width as usize, l.height as usize, l.hor_stride as usize);
        for y in 0..h {
            for x in 0..w {
                let [luma, cb, cr] = ycbcr(PATCHES[y * 3 / h * 4 + x * 4 / w]);
                picture[y * stride + x] = luma;
                let c = l.chroma_offset() + y / 2 * stride + x / 2 * 2;
                picture[c..c + 2].copy_from_slice(&[cb, cr]);
            }
        }
    }

    /// Decodes an H.264 file to RGB with `ffmpeg`, which takes the range and the matrix from the
    /// SPS. Fails when the middle of a patch is not its colour in one of the `count` pictures.
    pub fn check_file(l: &Nv12Layout, file: &Path, count: usize) {
        let out = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "h264", "-i"])
            .arg(file)
            .args(["-fps_mode", "passthrough", "-pix_fmt", "rgb24"])
            .args(["-f", "rawvideo", "pipe:1"])
            .output()
            .unwrap();
        let (w, h) = (l.width as usize, l.height as usize);
        assert_eq!(out.stdout.len(), count * w * h * 3);
        let mut worst = 0;
        for picture in out.stdout.chunks(w * h * 3) {
            for (i, want) in PATCHES.iter().enumerate() {
                let (x, y) = ((i % 4 * 2 + 1) * w / 8, (i / 4 * 2 + 1) * h / 6);
                let got = &picture[(y * w + x) * 3..][..3];
                let error = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max();
                worst = worst.max(error.unwrap());
                assert!(worst <= 4, "patch {i}: {got:?} is not {want:?}");
            }
        }
        println!("{count} pictures, largest error {worst} of 255");
    }

    #[test]
    fn the_patches_are_full_range_bt601() {
        let l = Nv12Layout::new(64, 48, 80);
        let mut p = l.blank();
        paint(&l, &mut p);
        let at = |x: usize, y: usize| {
            let c = l.chroma_offset() + y / 2 * 80 + x / 2 * 2;
            [p[y * 80 + x], p[c], p[c + 1]]
        };
        assert_eq!(at(8, 8), [0, 128, 128]);
        assert_eq!(at(56, 8), [255, 128, 128]);
        assert_eq!(at(8, 24), [76, 85, 255]);
        assert_eq!(at(40, 24), [29, 255, 107]);
    }

    /// Checks the file that the test `encodes_colour` made on a Rockchip board.
    #[test]
    #[ignore = "needs the file of a Rockchip board in COLOUR_H264"]
    fn the_file_of_a_board_keeps_its_colours() {
        let file = std::env::var_os("COLOUR_H264").expect("set COLOUR_H264");
        check_file(&Nv12Layout::new(1920, 1080, 0), Path::new(&file), 10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_aligns_the_strides() {
        let l = Nv12Layout::new(1920, 1080, 0);
        assert_eq!((l.hor_stride, l.ver_stride), (1920, 1088));
        assert_eq!(l.size(), 1920 * 1088 * 3 / 2);
        let l = Nv12Layout::new(1280, 800, 1344);
        assert_eq!(l.hor_stride, 1344);
        assert_eq!(l.chroma_offset(), 1344 * 800);
        // The chroma of the ISP starts after the last row. The buffer still has room for 1088 rows.
        let l = Nv12Layout::colour(1920, 1080, 0);
        assert_eq!(l.chroma_offset(), 1920 * 1080);
        assert_eq!(l.size(), 1920 * 1088 * 3 / 2);
    }

    #[test]
    fn blank_picture_has_flat_chroma() {
        let l = Nv12Layout::new(64, 48, 0);
        let p = l.blank();
        assert!(p[..l.luma_size()].iter().all(|b| *b == 0));
        assert!(p[l.chroma_offset()..].iter().all(|b| *b == FLAT_CHROMA));
    }

    #[test]
    fn put_luma_keeps_the_chroma() {
        let l = Nv12Layout::new(4, 2, 16);
        let mut p = l.blank();
        let src = [1u8, 2, 3, 4, 9, 9, 5, 6, 7, 8];
        l.put_luma(&mut p, &src, 6).unwrap();
        assert_eq!(&p[0..4], &[1, 2, 3, 4]);
        assert_eq!(&p[16..20], &[5, 6, 7, 8]);
        assert!(p[l.chroma_offset()..].iter().all(|b| *b == FLAT_CHROMA));
    }

    #[test]
    fn settings_clamp_to_the_encoder_range() {
        let s = EncoderSettings {
            gop: 0,
            qp_min: 60,
            qp_max: 70,
            max_bitrate_bps: 900_000_000,
        }
        .clamped();
        assert_eq!((s.gop, s.qp_min, s.qp_max), (1, 51, 51));
        assert_eq!(s.max_bitrate_bps, MAX_ENCODER_BITRATE_BPS);
    }
}
