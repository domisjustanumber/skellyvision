//! The config file (spec section 9): the camera-to-channel mapping, the network interface,
//! the default mode, exposure and gain of each channel, and the device name strings.
//! Everything else is set live over GenICam.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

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
    /// The PFNC name of the decoded colour format: "YCbCr422_8" or "Mono8".
    #[serde(default = "default_pixel_format")]
    pub pixel_format: String,
    /// Replay only: the frame rates that the replay source offers.
    pub replay_rates: Option<Vec<f64>>,
}

impl CameraConfig {
    pub fn source(&self) -> Result<CameraSource> {
        let n = self.usb_port.is_some() as u8
            + self.device.is_some() as u8
            + self.camera_id.is_some() as u8
            + self.replay.is_some() as u8;
        if n != 1 {
            bail!(
                "camera on channel {}: set exactly one of usb_port, device, camera_id and replay",
                self.channel
            );
        }
        Ok(if let Some(p) = &self.usb_port {
            CameraSource::UsbPort(p.clone())
        } else if let Some(d) = &self.device {
            CameraSource::Device(d.clone())
        } else if let Some(id) = &self.camera_id {
            CameraSource::CameraId(id.trim().to_ascii_lowercase())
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
fn default_pixel_format() -> String {
    "YCbCr422_8".into()
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let mut c = Self::parse(&text)?;
        // A relative replay folder is relative to the config file.
        let dir = path.parent().unwrap_or(Path::new("."));
        for cam in &mut c.cameras {
            if let Some(r) = &cam.replay {
                if r.is_relative() {
                    cam.replay = Some(dir.join(r));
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
            if crate::gev::xml::pfnc::from_name(&c.pixel_format).is_none() {
                bail!(
                    "camera on channel {}: unknown pixel_format {:?}",
                    c.channel,
                    c.pixel_format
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
        assert_eq!(c.cameras.len(), 2);
        assert_eq!(
            c.cameras[0].source().unwrap(),
            CameraSource::UsbPort("1-1.1".into())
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
