//! The config file (spec section 9): the camera-to-channel mapping, the network interface,
//! the default mode, exposure and gain of each channel, and the device name strings.
//! Everything else is set live over GenICam.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::encode::{EncoderKind, EncoderSettings};
use crate::gev::consts::GVCP_PORT;
use crate::gev::pacing::PacingMode;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The network interface of the device, for example "eth0". The bridge reports its address,
    /// MAC and link speed, and checks it for fq.
    pub interface: Option<String>,
    /// The address that the GVCP socket binds. The default, 0.0.0.0, also gets broadcast
    /// discovery.
    #[serde(default = "default_bind")]
    pub gvcp_bind: String,
    /// The GVCP port. IANA lists 3956.
    #[serde(default = "default_gvcp_port")]
    pub gvcp_port: u16,
    /// The bandwidth that all streams share, in Mbit/s.
    #[serde(default = "default_limit")]
    pub throughput_limit_mbps: u32,
    /// How many sent frames each stream keeps for resend.
    #[serde(default = "default_resend_frames")]
    pub resend_frames: usize,
    /// The send queue of each stream, in frames (spec section 9: 2).
    #[serde(default = "default_queue_frames")]
    pub queue_frames: usize,
    #[serde(default = "default_pacing")]
    pub pacing: PacingMode,
    /// Turns PTP on at the start (spec section 6). The feature PtpEnable changes it later.
    #[serde(default)]
    pub ptp: bool,
    /// Seconds between two statistics lines in the log. 0 turns them off.
    #[serde(default = "default_stats_interval")]
    pub stats_interval_s: u64,
    #[serde(default)]
    pub device: DeviceNames,
    #[serde(rename = "camera", default)]
    pub cameras: Vec<CameraConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceNames {
    #[serde(default = "default_manufacturer")]
    pub manufacturer: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub manufacturer_info: String,
    /// The serial number. The default is made from the MAC address.
    pub serial: Option<String>,
    #[serde(default)]
    pub user_name: String,
}

impl Default for DeviceNames {
    fn default() -> Self {
        Self {
            manufacturer: default_manufacturer(),
            model: default_model(),
            manufacturer_info: String::new(),
            serial: None,
            user_name: String::new(),
        }
    }
}

/// Where the frames of a channel come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraSource {
    /// A USB port path, as in /sys/bus/usb/devices, for example "1-2.3".
    UsbPort(String),
    /// A video device node, for example "/dev/video0". Use it when the port path is not known.
    Device(PathBuf),
    /// A Windows camera ID: 4 hex digits from the Media Foundation symbolic link of the camera,
    /// as `gige-bridge cameras` prints it (spec section 9).
    CameraId(String),
    /// A folder of JPEG files that stand in for a camera.
    Replay(PathBuf),
    /// A folder of 8-bit PGM files that stand in for a CSI camera. The bridge encodes them to
    /// H.264 (spec `phase2-csi.md`, section 9).
    Y8Replay(PathBuf),
    /// A CSI camera: the VICAP video node, and the sensor subdevice node when the bridge sets
    /// the sensor controls there (spec `phase2-csi.md`, section 3).
    Csi {
        video: PathBuf,
        subdev: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraConfig {
    /// The stream channel, which is also the source index.
    pub channel: usize,
    pub usb_port: Option<String>,
    pub device: Option<PathBuf>,
    /// Windows: the camera ID that `gige-bridge cameras` prints.
    pub camera_id: Option<String>,
    pub replay: Option<PathBuf>,
    /// A folder of 8-bit PGM files, encoded to H.264 like a CSI camera.
    pub y8_replay: Option<PathBuf>,
    /// The VICAP video node of a CSI camera, for example "/dev/video0".
    pub csi_video: Option<PathBuf>,
    /// The sensor subdevice node of a CSI camera, for example "/dev/v4l-subdev2". Without it,
    /// the bridge looks for the sensor subdevice in sysfs.
    pub csi_subdev: Option<PathBuf>,
    /// The clock of the VICAP buffer timestamps: "boottime" (the default, verify) or
    /// "monotonic".
    #[serde(default)]
    pub csi_clock: CsiClock,
    /// The DMA heap for the capture buffers of a CSI camera. The default tries
    /// "/dev/dma_heap/system-dma32", then "/dev/dma_heap/system", then "/dev/dma_heap/cma".
    pub dma_heap: Option<PathBuf>,
    /// The H.264 encoder of an encoding source: "mpp" or "x264". The default is the encoder of
    /// the build.
    pub encoder: Option<EncoderKind>,
    /// Frames from one IDR frame to the next (default 1: all-intra).
    pub gop: Option<u32>,
    pub qp_min: Option<u32>,
    pub qp_max: Option<u32>,
    /// The highest bitrate of the encoder, in Mbit/s (default 200).
    pub max_bitrate_mbps: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    #[serde(default = "default_exposure")]
    pub exposure_us: f64,
    #[serde(default)]
    pub gain: f64,
    #[serde(default)]
    pub exposure_auto: bool,
    /// The per-model offset from the recovered sensor time to start of exposure, in ns
    /// (measured with the LED test, spec section 6).
    #[serde(default)]
    pub model_offset_ns: i64,
    /// The fallback latency from start of exposure to the first USB packet, in ns.
    #[serde(default = "default_fallback_latency")]
    pub fallback_latency_ns: u64,
    /// The PFNC name of the decoded colour format: "YCbCr422_8" or "Mono8". The default is
    /// "YCbCr422_8" for a UVC camera and "Mono8" for a CSI camera or a Y8 replay.
    pub pixel_format: Option<String>,
    /// Replay only: the frame rates that the replay source offers.
    pub replay_rates: Option<Vec<f64>>,
}

/// The clock of the timestamps of the VICAP buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CsiClock {
    /// CLOCK_BOOTTIME, which the Rockchip VICAP driver uses (verify on the Aura).
    #[default]
    Boottime,
    /// CLOCK_MONOTONIC.
    Monotonic,
}

impl CameraConfig {
    /// Whether the bridge encodes the frames of this source to H.264.
    pub fn encodes(&self) -> bool {
        self.y8_replay.is_some() || self.csi_video.is_some()
    }

    /// The PFNC name of the pixel format, with the default of the kind of source.
    pub fn pixel_format_name(&self) -> String {
        match &self.pixel_format {
            Some(p) => p.clone(),
            None if self.encodes() => "Mono8".into(),
            None => "YCbCr422_8".into(),
        }
    }

    /// The encoder settings of the config, with the defaults for the rest.
    pub fn encoder_settings(&self) -> EncoderSettings {
        let d = EncoderSettings::default();
        EncoderSettings {
            gop: self.gop.unwrap_or(d.gop),
            qp_min: self.qp_min.unwrap_or(d.qp_min),
            qp_max: self.qp_max.unwrap_or(d.qp_max),
            max_bitrate_bps: self
                .max_bitrate_mbps
                .map(|m| m as u64 * 1_000_000)
                .unwrap_or(d.max_bitrate_bps),
        }
        .clamped()
    }

    pub fn source(&self) -> Result<CameraSource> {
        let n = self.usb_port.is_some() as u8
            + self.device.is_some() as u8
            + self.camera_id.is_some() as u8
            + self.replay.is_some() as u8
            + self.y8_replay.is_some() as u8
            + self.csi_video.is_some() as u8;
        if n != 1 {
            bail!(
                "camera on channel {}: set exactly one of usb_port, device, camera_id, replay, y8_replay and csi_video",
                self.channel
            );
        }
        if self.csi_subdev.is_some() && self.csi_video.is_none() {
            bail!(
                "camera on channel {}: csi_subdev needs csi_video",
                self.channel
            );
        }
        Ok(if let Some(p) = &self.usb_port {
            CameraSource::UsbPort(p.clone())
        } else if let Some(d) = &self.device {
            CameraSource::Device(d.clone())
        } else if let Some(id) = &self.camera_id {
            CameraSource::CameraId(id.trim().to_ascii_lowercase())
        } else if let Some(d) = &self.y8_replay {
            CameraSource::Y8Replay(d.clone())
        } else if let Some(v) = &self.csi_video {
            CameraSource::Csi {
                video: v.clone(),
                subdev: self.csi_subdev.clone(),
            }
        } else {
            CameraSource::Replay(self.replay.clone().unwrap())
        })
    }
}

fn default_bind() -> String {
    "0.0.0.0".into()
}
fn default_gvcp_port() -> u16 {
    GVCP_PORT
}
fn default_limit() -> u32 {
    900
}
fn default_resend_frames() -> usize {
    4
}
fn default_queue_frames() -> usize {
    2
}
fn default_pacing() -> PacingMode {
    PacingMode::Auto
}
fn default_stats_interval() -> u64 {
    5
}
fn default_manufacturer() -> String {
    "FreeMoCap".into()
}
fn default_model() -> String {
    "USB GigE Vision bridge".into()
}
fn default_exposure() -> f64 {
    1000.0
}
fn default_fallback_latency() -> u64 {
    0
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let mut c = Self::parse(&text)?;
        // A relative replay folder is relative to the config file.
        let dir = path.parent().unwrap_or(Path::new("."));
        for cam in &mut c.cameras {
            for r in [&mut cam.replay, &mut cam.y8_replay].into_iter().flatten() {
                if r.is_relative() {
                    *r = dir.join(&*r);
                }
            }
        }
        Ok(c)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut c: Config = toml::from_str(text).context("parse the config")?;
        c.validate()?;
        c.cameras.sort_by_key(|k| k.channel);
        Ok(c)
    }

    fn validate(&self) -> Result<()> {
        if self.cameras.is_empty() {
            bail!("the config has no [[camera]]");
        }
        if self.cameras.len() > 4 {
            bail!("the bridge takes 1 to 4 cameras (spec section 4)");
        }
        let mut channels: Vec<usize> = self.cameras.iter().map(|c| c.channel).collect();
        channels.sort();
        if channels != (0..self.cameras.len()).collect::<Vec<_>>() {
            bail!("camera channels must be 0, 1, ... with no gaps or repeats");
        }
        for c in &self.cameras {
            c.source()?;
            if crate::gev::xml::pfnc::from_name(&c.pixel_format_name()).is_none() {
                bail!(
                    "camera on channel {}: unknown pixel_format {:?}",
                    c.channel,
                    c.pixel_format_name()
                );
            }
        }
        if self.queue_frames == 0 || self.resend_frames == 0 {
            bail!("queue_frames and resend_frames must be at least 1");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_config_parses_with_defaults() {
        let c = Config::parse(
            r#"
interface = "eth0"
[[camera]]
channel = 1
usb_port = "1-2.3"
[[camera]]
channel = 0
replay = "frames"
replay_rates = [60.0]
"#,
        )
        .unwrap();
        assert_eq!(c.gvcp_port, 3956);
        assert_eq!(c.throughput_limit_mbps, 900);
        assert_eq!(c.queue_frames, 2);
        assert_eq!(c.pacing, PacingMode::Auto);
        assert_eq!(c.cameras[0].channel, 0);
        assert_eq!(
            c.cameras[1].source().unwrap(),
            CameraSource::UsbPort("1-2.3".into())
        );
    }

    #[test]
    fn the_example_config_parses() {
        let c = Config::parse(include_str!("../examples/bridge.toml")).unwrap();
        assert!(!c.ptp, "PTP is off by default");
        assert_eq!(c.cameras.len(), 2);
        assert_eq!(
            c.cameras[0].source().unwrap(),
            CameraSource::UsbPort("1-1.1".into())
        );
    }

    #[test]
    fn encoding_sources_parse_with_their_defaults() {
        let c = Config::parse(
            r#"
[[camera]]
channel = 0
csi_video = "/dev/video0"
csi_subdev = "/dev/v4l-subdev2"
qp_max = 30
max_bitrate_mbps = 120
[[camera]]
channel = 1
y8_replay = "pgm"
encoder = "x264"
csi_clock = "monotonic"
"#,
        )
        .unwrap();
        assert_eq!(
            c.cameras[0].source().unwrap(),
            CameraSource::Csi {
                video: "/dev/video0".into(),
                subdev: Some("/dev/v4l-subdev2".into())
            }
        );
        assert_eq!(c.cameras[0].pixel_format_name(), "Mono8");
        let s = c.cameras[0].encoder_settings();
        assert_eq!((s.gop, s.qp_max, s.max_bitrate_bps), (1, 30, 120_000_000));
        assert_eq!(c.cameras[0].csi_clock, CsiClock::Boottime);
        assert_eq!(c.cameras[1].encoder, Some(EncoderKind::X264));
        assert_eq!(c.cameras[1].csi_clock, CsiClock::Monotonic);
        assert!(
            Config::parse("[[camera]]\nchannel = 0\ncsi_subdev = \"/dev/v4l-subdev2\"\n").is_err()
        );
    }

    #[test]
    fn bad_configs_are_rejected() {
        assert!(Config::parse("").is_err());
        assert!(Config::parse("[[camera]]\nchannel = 1\ndevice = \"/dev/video0\"\n").is_err());
        assert!(
            Config::parse(
                "[[camera]]\nchannel = 0\ndevice = \"/dev/video0\"\nusb_port = \"1-1\"\n"
            )
            .is_err()
        );
        assert!(
            Config::parse("[[camera]]\nchannel = 0\ndevice = \"/dev/video0\"\nexposure = 3\n")
                .is_err()
        );
        assert!(
            Config::parse(
                "[[camera]]\nchannel = 0\ndevice = \"/dev/video0\"\npixel_format = \"RGB8\"\n"
            )
            .is_err()
        );
    }
}
