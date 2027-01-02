//! The registers of one source (one camera): its settings, and the rules for a change of its mode.

use std::sync::atomic::{AtomicU64, Ordering};

use super::map::feat;
use super::{Effect, RegResult, string_word};
use crate::encode::EncoderSettings;
use crate::frame::{PayloadKind, SourceStats, VideoMode, mode_is_valid, nearest_rate};
use crate::gev::consts::status;

/// The low words of the f64 registers that take a write.
const FRAME_RATE_LOW: u32 = feat::FRAME_RATE + 4;
const EXPOSURE_TIME_LOW: u32 = feat::EXPOSURE_TIME + 4;
const GAIN_LOW: u32 = feat::GAIN + 4;

/// The settings and the static facts of one source (one camera).
#[derive(Debug, Clone)]
pub struct SourceRegs {
    pub modes: Vec<VideoMode>,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub exposure_us: f64,
    pub gain: f64,
    pub exposure_auto: bool,
    pub exposure_range: (f64, f64),
    /// The exposure values that the camera can set, lowest first. A write moves to the nearest
    /// one, and a read gives the value in use. Empty: any value in the range.
    pub exposure_steps: Vec<f64>,
    pub gain_range: (f64, f64),
    pub pixel_format: u32,
    pub payload_size: u32,
    pub acquiring: bool,
    /// The send rate that the frames of the stream need, in bytes per second. 0 before the first
    /// frame of an acquisition.
    pub need_bytes_per_s: u64,
    /// The send rate of the frame that is on its way, in bytes per second. 0 between two frames.
    pub sending_bytes_per_s: u64,
    /// JPEG from a UVC camera, or H.264 from an encoder.
    pub payload: PayloadKind,
    /// The encoder settings of an encoding source.
    pub encoder: EncoderSettings,
    /// The high word of an f64 register, written by WRITEREG before its low word.
    pending_high: Option<(u32, u32)>,
}

impl SourceRegs {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        modes: Vec<VideoMode>,
        width: u32,
        height: u32,
        fps: f64,
        exposure_us: f64,
        gain: f64,
        exposure_range: (f64, f64),
        gain_range: (f64, f64),
        pixel_format: u32,
    ) -> Self {
        let mut s = Self {
            modes,
            width,
            height,
            fps,
            exposure_us,
            gain,
            exposure_auto: false,
            exposure_range,
            exposure_steps: Vec::new(),
            gain_range,
            pixel_format,
            payload_size: 0,
            acquiring: false,
            need_bytes_per_s: 0,
            sending_bytes_per_s: 0,
            payload: PayloadKind::Jpeg,
            encoder: EncoderSettings::default(),
            pending_high: None,
        };
        s.payload_size = worst_case_jpeg_size(width, height);
        s
    }

    /// The text of BridgeModeList.
    pub fn mode_list_text(&self) -> String {
        self.modes
            .iter()
            .map(|m| {
                let rates: Vec<String> = m.fps.iter().map(|f| format_rate(*f)).collect();
                format!("{}x{}@{}", m.width, m.height, rates.join(","))
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    /// Reads the register at `off` in the block of this source. `mode_list` is the list of the
    /// whole device.
    pub fn read(
        &self,
        off: u32,
        stats: &SourceStats,
        camera_status: u32,
        mode_list: &[ModeEntry],
    ) -> RegResult<u32> {
        let (base, low) = (off & !7, off & 4 != 0);
        let word = |v: u64| if low { v as u32 } else { (v >> 32) as u32 };
        let float = |v: f64| Ok(word(v.to_bits()));
        let count = |v: &AtomicU64| Ok(word(v.load(Ordering::Relaxed)));
        if off % 4 != 0 {
            return Err(status::INVALID_ADDRESS);
        }
        match base {
            feat::FRAME_RATE => return float(self.fps),
            feat::EXPOSURE_TIME => return float(self.exposure_us),
            feat::GAIN => return float(self.gain),
            feat::EXPOSURE_MIN => return float(self.exposure_range.0),
            feat::EXPOSURE_MAX => return float(self.exposure_range.1),
            feat::GAIN_MIN => return float(self.gain_range.0),
            feat::GAIN_MAX => return float(self.gain_range.1),
            feat::FRAMES_CAPTURED => return count(&stats.frames_captured),
            feat::FRAMES_SENT => return count(&stats.frames_sent),
            feat::FRAMES_DROPPED => return count(&stats.frames_dropped),
            feat::TIMESTAMP_FALLBACKS => return count(&stats.timestamp_fallbacks),
            feat::MEASURED_BITRATE => return count(&stats.bitrate_bps),
            _ => {}
        }
        Ok(match off {
            feat::WIDTH => self.width,
            feat::HEIGHT => self.height,
            feat::EXPOSURE_AUTO => {
                if self.exposure_auto {
                    2
                } else {
                    0
                }
            }
            feat::PIXEL_FORMAT => self.pixel_format,
            feat::PAYLOAD_SIZE => self.payload_size,
            feat::ACQUISITION_MODE | feat::ACQUISITION_START | feat::ACQUISITION_STOP => 0,
            feat::COMPRESSION_MODE => compression_value(self.payload),
            feat::ENCODER_GOP => self.encoder.gop,
            feat::ENCODER_QP_MIN => self.encoder.qp_min,
            feat::ENCODER_QP_MAX => self.encoder.qp_max,
            feat::ENCODER_MAX_BITRATE => self.encoder.max_bitrate_bps.min(u32::MAX as u64) as u32,
            feat::CAMERA_STATUS => camera_status,
            feat::VIDEO_MODE => mode_list
                .iter()
                .position(|e| {
                    e.width == self.width
                        && e.height == self.height
                        && (e.fps - self.fps).abs() < 0.01
                })
                .unwrap_or(0) as u32,
            feat::ACQUISITION_STATUS => self.acquiring as u32,
            feat::WIDTH_MAX => self.modes.iter().map(|m| m.width).max().unwrap_or(0),
            feat::HEIGHT_MAX => self.modes.iter().map(|m| m.height).max().unwrap_or(0),
            feat::MODE_LIST..feat::MODE_LIST_END => string_word(
                &self.mode_list_text(),
                feat::MODE_LIST_LEN,
                off - feat::MODE_LIST,
            ),
            _ => return Err(status::INVALID_ADDRESS),
        })
    }

    /// Writes the register at `off` in the block of source `src`. A register that takes no write
    /// gives INVALID_ADDRESS.
    pub fn write(
        &mut self,
        src: usize,
        off: u32,
        v: u32,
        mode_list: &[ModeEntry],
    ) -> RegResult<Vec<Effect>> {
        // The f64 registers: the high word waits for the low word.
        let mut float = 0.0;
        if let base @ (feat::FRAME_RATE | feat::EXPOSURE_TIME | feat::GAIN) = off & !7 {
            if off == base {
                self.pending_high = Some((base, v));
                return Ok(vec![]);
            }
            let high = match self.pending_high.take() {
                Some((b, high)) if b == base => high,
                _ => {
                    let now = match base {
                        feat::FRAME_RATE => self.fps,
                        feat::EXPOSURE_TIME => self.exposure_us,
                        _ => self.gain,
                    };
                    (now.to_bits() >> 32) as u32
                }
            };
            float = f64::from_bits(((high as u64) << 32) | v as u64);
            if !float.is_finite() {
                return Err(status::INVALID_PARAMETER);
            }
        }
        let is_encoder = matches!(off, feat::ENCODER_GOP..=feat::ENCODER_MAX_BITRATE);
        if is_encoder && self.payload != PayloadKind::H264 {
            return Err(status::WRITE_PROTECT);
        }
        // The mode and the encoder settings cannot change while the source acquires.
        let is_mode = matches!(
            off,
            feat::WIDTH | feat::HEIGHT | FRAME_RATE_LOW | feat::VIDEO_MODE
        );
        if self.acquiring && (is_mode || is_encoder) {
            return Err(status::ACCESS_DENIED);
        }
        match off {
            feat::WIDTH => {
                let of_width = |m: &&VideoMode| m.width == v;
                let first = self.modes.iter().find(of_width);
                let first = first.ok_or(status::INVALID_PARAMETER)?.height;
                self.width = v;
                if !self
                    .modes
                    .iter()
                    .any(|m| m.width == v && m.height == self.height)
                {
                    self.height = first;
                }
                self.fix_rate();
                Ok(vec![])
            }
            feat::HEIGHT => {
                if !self
                    .modes
                    .iter()
                    .any(|m| m.width == self.width && m.height == v)
                {
                    return Err(status::INVALID_PARAMETER);
                }
                self.height = v;
                self.fix_rate();
                Ok(vec![])
            }
            feat::VIDEO_MODE => {
                let e = mode_list.get(v as usize).ok_or(status::INVALID_PARAMETER)?;
                if !mode_is_valid(&self.modes, e.width, e.height, e.fps) {
                    return Err(status::INVALID_PARAMETER);
                }
                self.width = e.width;
                self.height = e.height;
                self.fps = e.fps;
                self.payload_size = worst_case_jpeg_size(self.width, self.height);
                Ok(vec![])
            }
            FRAME_RATE_LOW => {
                if !mode_is_valid(&self.modes, self.width, self.height, float) {
                    return Err(status::INVALID_PARAMETER);
                }
                self.fps =
                    nearest_rate(&self.modes, self.width, self.height, float).unwrap_or(float);
                Ok(vec![])
            }
            EXPOSURE_TIME_LOW => {
                if float < self.exposure_range.0 || float > self.exposure_range.1 {
                    return Err(status::INVALID_PARAMETER);
                }
                self.exposure_us = crate::camera::snap_to_steps(&self.exposure_steps, float);
                Ok(vec![Effect::ApplyControls(src)])
            }
            GAIN_LOW => {
                if float < self.gain_range.0 || float > self.gain_range.1 {
                    return Err(status::INVALID_PARAMETER);
                }
                self.gain = float;
                Ok(vec![Effect::ApplyControls(src)])
            }
            feat::ENCODER_GOP..=feat::ENCODER_MAX_BITRATE => {
                let mut e = self.encoder;
                match off {
                    feat::ENCODER_GOP => e.gop = v,
                    feat::ENCODER_QP_MIN => e.qp_min = v,
                    feat::ENCODER_QP_MAX => e.qp_max = v,
                    _ => e.max_bitrate_bps = v as u64,
                }
                let c = e.clamped();
                // A value that the clamp changes is out of range, but QP min may move up to
                // QP max only when QP max is the value that changed.
                if c != e && !(off == feat::ENCODER_QP_MAX && c.qp_max == e.qp_max) {
                    return Err(status::INVALID_PARAMETER);
                }
                self.encoder = c;
                Ok(vec![])
            }
            feat::EXPOSURE_AUTO => {
                self.exposure_auto = match v {
                    0 => false,
                    // A source that encodes is a CSI camera, and its driver has no automatic exposure.
                    2 if self.payload == PayloadKind::Jpeg => true,
                    _ => return Err(status::INVALID_PARAMETER),
                };
                Ok(vec![Effect::ApplyControls(src)])
            }
            feat::ACQUISITION_MODE if v == 0 => Ok(vec![]),
            feat::ACQUISITION_MODE => Err(status::INVALID_PARAMETER),
            feat::ACQUISITION_START | feat::ACQUISITION_STOP if v == 0 => Ok(vec![]),
            feat::ACQUISITION_START => {
                self.acquiring = true;
                self.need_bytes_per_s = 0;
                Ok(vec![Effect::StartAcquisition(src)])
            }
            feat::ACQUISITION_STOP => {
                self.acquiring = false;
                Ok(vec![Effect::StopAcquisition(src)])
            }
            _ => Err(status::INVALID_ADDRESS),
        }
    }

    /// Moves the rate to one of the new size, and the payload size with it.
    fn fix_rate(&mut self) {
        if let Some(r) = nearest_rate(&self.modes, self.width, self.height, self.fps) {
            self.fps = r;
        }
        self.payload_size = worst_case_jpeg_size(self.width, self.height);
    }
}

fn format_rate(f: f64) -> String {
    if (f - f.round()).abs() < 1e-6 {
        format!("{}", f.round() as i64)
    } else {
        format!("{f:.3}")
    }
}

/// The value of ImageCompressionMode for a kind of payload.
pub fn compression_value(p: PayloadKind) -> u32 {
    match p {
        PayloadKind::Jpeg => 1,
        PayloadKind::H264 => 2,
    }
}

/// PayloadSize: a worst-case JPEG size. A JPEG of a camera image is far below 2 bytes per pixel,
/// so the bridge uses width x height x 2 plus room for the chunks.
pub fn worst_case_jpeg_size(width: u32, height: u32) -> u32 {
    width.saturating_mul(height).saturating_mul(2) + 4096
}

/// One entry of the device-wide mode list of BridgeVideoMode.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeEntry {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

impl ModeEntry {
    pub fn name(&self) -> String {
        format!(
            "Mode{}x{}at{}",
            self.width,
            self.height,
            format_rate(self.fps).replace('.', "p")
        )
    }
}

/// Builds the device-wide mode list from the modes of each source.
pub fn device_mode_list(sources: &[SourceRegs]) -> Vec<ModeEntry> {
    let mut out: Vec<ModeEntry> = Vec::new();
    for s in sources {
        for m in &s.modes {
            for f in &m.fps {
                let e = ModeEntry {
                    width: m.width,
                    height: m.height,
                    fps: *f,
                };
                if !out.contains(&e) {
                    out.push(e);
                }
            }
        }
    }
    out
}
