//! The config file (spec section 9): the camera-to-channel mapping, the network interface,
//! the default mode, exposure and gain of each channel, and the device name strings.
//! Everything else is set live over GenICam.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::encode::{EncoderKind, EncoderSettings};
use crate::gev::consts::GVCP_PORT;
use crate::gev::pacing::PacingMode;
use crate::gev::xml::pfnc;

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
    /// The file that holds which USB camera has which channel, for the channels with
    /// `usb = "any"`. The default is a file with the name of the config file and the extension
    /// `usb-cameras.json`.
    pub usb_memory: Option<PathBuf>,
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

/// Where a UVC camera is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UvcAddress {
    /// Any USB camera that no other channel names (`usb = "any"`). [`crate::usb_slots`] changes it
    /// to the address of a camera.
    Any,
    /// A USB port path, as in /sys/bus/usb/devices, for example "1-2.3".
    UsbPort(String),
    /// A video device node, for example "/dev/video0". Use it when the port path is not known.
    Device(PathBuf),
    /// A Windows camera ID: 4 hex digits from the Media Foundation symbolic link of the camera,
    /// as `gige-bridge cameras` prints it (spec section 9).
    CameraId(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvcSource {
    pub address: UvcAddress,
    /// The per-model offset from the recovered sensor time to start of exposure, in ns
    /// (measured with the LED test, spec section 6).
    pub model_offset_ns: i64,
    /// The fallback latency from start of exposure to the first USB packet, in ns.
    pub fallback_latency_ns: u64,
}

/// A CSI camera (spec `phase2-csi.md`, section 3).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CsiSource {
    /// The VICAP video node, or the main path of the ISP for a colour camera.
    pub video: PathBuf,
    /// The sensor subdevice node, when the bridge sets the sensor controls there. Without it,
    /// the bridge looks for the sensor subdevice in sysfs.
    pub subdev: Option<PathBuf>,
    pub clock: CsiClock,
    pub dma_heap: Option<PathBuf>,
    pub model_offset_ns: i64,
    /// A colour camera, through the ISP.
    pub colour: bool,
    /// The white-balance gains of red and blue of a colour camera. The default is in the values of
    /// its sensor.
    pub white_balance: [Option<f64>; 2],
}

/// Where the frames of a channel come from, with the settings of that kind of source.
#[derive(Debug, Clone, PartialEq)]
pub enum CameraSource {
    Uvc(UvcSource),
    /// A folder of JPEG files that stand in for a camera, and the frame rates that it offers.
    Replay {
        dir: PathBuf,
        rates: Vec<f64>,
    },
    /// A folder of 8-bit PGM files that stand in for a CSI camera. The bridge encodes them to
    /// H.264 (spec `phase2-csi.md`, section 9).
    Y8Replay {
        dir: PathBuf,
        rates: Vec<f64>,
    },
    Csi(CsiSource),
}

impl CameraSource {
    /// Whether the bridge encodes the frames of this source to H.264.
    pub fn encodes(&self) -> bool {
        matches!(self, Self::Y8Replay { .. } | Self::Csi(_))
    }
}

/// One camera of the config, checked at the load.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "CameraEntry")]
pub struct CameraConfig {
    /// The stream channel, which is also the source index.
    pub channel: usize,
    pub source: CameraSource,
    /// The H.264 encoder of an encoding source. The default is the encoder of the build.
    pub encoder: Option<EncoderKind>,
    pub encoder_settings: EncoderSettings,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub exposure_us: f64,
    pub gain: f64,
    pub exposure_auto: bool,
    /// The PFNC value of the decoded colour format.
    pub pixel_format: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum UsbAny {
    Any,
}

/// A `[[camera]]` block, as the file has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraEntry {
    channel: usize,
    /// "any": the bridge gives this channel a USB camera, on whatever port it is.
    usb: Option<UsbAny>,
    usb_port: Option<String>,
    device: Option<PathBuf>,
    /// Windows: the camera ID that `gige-bridge cameras` prints.
    camera_id: Option<String>,
    replay: Option<PathBuf>,
    /// A folder of 8-bit PGM files, encoded to H.264 like a CSI camera.
    y8_replay: Option<PathBuf>,
    /// The VICAP video node of a CSI camera, for example "/dev/video0". For a colour camera, the main
    /// path of the ISP.
    csi_video: Option<PathBuf>,
    /// The sensor subdevice node of a CSI camera, for example "/dev/v4l-subdev2".
    csi_subdev: Option<PathBuf>,
    /// The clock of the VICAP buffer timestamps: "boottime" (the default, verify) or
    /// "monotonic".
    #[serde(default)]
    csi_clock: CsiClock,
    /// The DMA heap for the capture buffers of a CSI camera. The default tries
    /// "/dev/dma_heap/system-dma32", then "/dev/dma_heap/system", then "/dev/dma_heap/cma".
    dma_heap: Option<PathBuf>,
    /// "mpp" or "x264".
    encoder: Option<EncoderKind>,
    /// Frames from one IDR frame to the next (default 1: all-intra).
    gop: Option<u32>,
    qp_min: Option<u32>,
    qp_max: Option<u32>,
    /// The highest bitrate of the encoder, in Mbit/s (default 200).
    max_bitrate_mbps: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    #[serde(default = "default_exposure")]
    exposure_us: f64,
    #[serde(default)]
    gain: f64,
    #[serde(default)]
    exposure_auto: bool,
    #[serde(default)]
    model_offset_ns: i64,
    #[serde(default)]
    fallback_latency_ns: u64,
    /// "YCbCr422_8" or "Mono8". The default is "YCbCr422_8" for a UVC camera or a replay, and
    /// "Mono8" for a CSI camera or a Y8 replay. "YCbCr420_8_YY_CbCr_Semiplanar" makes a CSI camera a
    /// colour camera.
    pixel_format: Option<String>,
    /// The white-balance gains of a colour CSI camera.
    white_balance_red: Option<f64>,
    white_balance_blue: Option<f64>,
    /// Replay only: the frame rates that the replay source offers.
    replay_rates: Option<Vec<f64>>,
}

impl TryFrom<CameraEntry> for CameraConfig {
    type Error = anyhow::Error;

    fn try_from(c: CameraEntry) -> Result<Self> {
        let channel = c.channel;
        let uvc = |address| {
            CameraSource::Uvc(UvcSource {
                address,
                model_offset_ns: c.model_offset_ns,
                fallback_latency_ns: c.fallback_latency_ns,
            })
        };
        if c.csi_subdev.is_some() && c.csi_video.is_none() {
            bail!("camera on channel {channel}: csi_subdev needs csi_video");
        }
        let encodes = c.csi_video.is_some() || c.y8_replay.is_some();
        let format =
            c.pixel_format
                .as_deref()
                .unwrap_or(if encodes { "Mono8" } else { "YCbCr422_8" });
        let pixel_format = pfnc::from_name(format).with_context(|| {
            format!("camera on channel {channel}: unknown pixel_format {format:?}")
        })?;
        let colour = pixel_format == pfnc::YCBCR420_8_SEMIPLANAR;
        if colour && c.csi_video.is_none() {
            bail!("camera on channel {channel}: pixel_format {format} needs csi_video");
        }
        let white_balance = [c.white_balance_red, c.white_balance_blue];
        for gain in white_balance.into_iter().flatten() {
            if !colour {
                bail!(
                    "camera on channel {channel}: white_balance_red and white_balance_blue need pixel_format {}",
                    pfnc::name(pfnc::YCBCR420_8_SEMIPLANAR)
                );
            }
            if !(0.1..=8.0).contains(&gain) {
                bail!("camera on channel {channel}: a white-balance gain must be from 0.1 to 8");
            }
        }
        let rates = c.replay_rates.unwrap_or_default();
        let sources = [
            c.usb.map(|UsbAny::Any| uvc(UvcAddress::Any)),
            c.usb_port.map(|p| uvc(UvcAddress::UsbPort(p))),
            c.device.map(|d| uvc(UvcAddress::Device(d))),
            c.camera_id
                .map(|id| uvc(UvcAddress::CameraId(id.trim().to_ascii_lowercase()))),
            c.replay.map(|dir| CameraSource::Replay {
                dir,
                rates: rates.clone(),
            }),
            c.y8_replay.map(|dir| CameraSource::Y8Replay { dir, rates }),
            c.csi_video.map(|video| {
                CameraSource::Csi(CsiSource {
                    video,
                    subdev: c.csi_subdev,
                    clock: c.csi_clock,
                    dma_heap: c.dma_heap,
                    model_offset_ns: c.model_offset_ns,
                    colour,
                    white_balance,
                })
            }),
        ];
        let mut sources = sources.into_iter().flatten();
        let (Some(source), None) = (sources.next(), sources.next()) else {
            bail!(
                "camera on channel {channel}: set exactly one of usb, usb_port, device, camera_id, replay, y8_replay and csi_video"
            );
        };
        let d = EncoderSettings::default();
        let encoder_settings = EncoderSettings {
            gop: c.gop.unwrap_or(d.gop),
            qp_min: c.qp_min.unwrap_or(d.qp_min),
            qp_max: c.qp_max.unwrap_or(d.qp_max),
            max_bitrate_bps: c
                .max_bitrate_mbps
                .map_or(d.max_bitrate_bps, |m| m as u64 * 1_000_000),
        };
        Ok(Self {
            channel,
            source,
            encoder: c.encoder,
            encoder_settings: encoder_settings.clamped(),
            width: c.width,
            height: c.height,
            fps: c.fps,
            exposure_us: c.exposure_us,
            gain: c.gain,
            exposure_auto: c.exposure_auto,
            pixel_format,
        })
    }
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

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let mut c = Self::parse(&text)?;
        // A relative replay folder is relative to the config file.
        let dir = path.parent().unwrap_or(Path::new("."));
        for cam in &mut c.cameras {
            if let CameraSource::Replay { dir: d, .. } | CameraSource::Y8Replay { dir: d, .. } =
                &mut cam.source
            {
                // An absolute path stays as it is.
                *d = dir.join(&*d);
            }
        }
        c.usb_memory = Some(match c.usb_memory {
            Some(f) => dir.join(f),
            None => path.with_extension("usb-cameras.json"),
        });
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
        let has = |test: fn(&UvcAddress) -> bool| {
            self.cameras
                .iter()
                .any(|c| matches!(&c.source, CameraSource::Uvc(u) if test(&u.address)))
        };
        if has(|a| *a == UvcAddress::Any) && has(|a| matches!(a, UvcAddress::Device(_))) {
            bail!("usb = \"any\" does not work together with device: use usb_port for that camera");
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
            c.cameras[1].source,
            CameraSource::Uvc(UvcSource {
                address: UvcAddress::UsbPort("1-2.3".into()),
                model_offset_ns: 0,
                fallback_latency_ns: 0,
            })
        );
    }

    #[test]
    fn any_usb_camera_parses_and_does_not_go_with_a_device_node() {
        let any = "[[camera]]\nchannel = 0\nusb = \"any\"\n";
        let c = Config::parse(any).unwrap();
        assert!(
            matches!(&c.cameras[0].source, CameraSource::Uvc(u) if u.address == UvcAddress::Any)
        );
        let mixed = format!("{any}[[camera]]\nchannel = 1\ndevice = \"/dev/video0\"\n");
        assert!(Config::parse(&mixed).is_err());
        assert!(Config::parse("[[camera]]\nchannel = 0\nusb = \"1-2\"\n").is_err());
    }

    #[test]
    fn the_example_config_parses() {
        let c = Config::parse(include_str!("../examples/bridge.toml")).unwrap();
        assert!(!c.ptp, "PTP is off by default");
        assert_eq!(c.cameras.len(), 2);
        assert!(matches!(
            &c.cameras[0].source,
            CameraSource::Uvc(u) if u.address == UvcAddress::UsbPort("1-1.1".into())
        ));
    }

    #[test]
    fn encoding_sources_parse_with_their_defaults() {
        let c = Config::parse(
            r#"
[[camera]]
channel = 0
csi_video = "/dev/video0"
csi_subdev = "/dev/v4l-subdev2"
csi_clock = "monotonic"
qp_max = 30
max_bitrate_mbps = 120
[[camera]]
channel = 1
y8_replay = "pgm"
encoder = "x264"
"#,
        )
        .unwrap();
        assert_eq!(
            c.cameras[0].source,
            CameraSource::Csi(CsiSource {
                video: "/dev/video0".into(),
                subdev: Some("/dev/v4l-subdev2".into()),
                clock: CsiClock::Monotonic,
                ..CsiSource::default()
            })
        );
        assert_eq!(c.cameras[0].pixel_format, pfnc::MONO8);
        let s = c.cameras[0].encoder_settings;
        assert_eq!((s.gop, s.qp_max, s.max_bitrate_bps), (1, 30, 120_000_000));
        assert_eq!(c.cameras[1].encoder, Some(EncoderKind::X264));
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

    #[test]
    fn a_colour_csi_camera_has_its_pixel_format_and_white_balance() {
        let parse = |keys: &str| Config::parse(&format!("[[camera]]\nchannel = 0\n{keys}\n"));
        let colour = "pixel_format = \"YCbCr420_8_YY_CbCr_Semiplanar\"";
        let csi = "csi_video = \"/dev/csi1-isp\"";

        let c = parse(&format!("{csi}\n{colour}\nwhite_balance_red = 1.2")).unwrap();
        assert_eq!(c.cameras[0].pixel_format, pfnc::YCBCR420_8_SEMIPLANAR);
        let CameraSource::Csi(source) = &c.cameras[0].source else {
            panic!("not a CSI source");
        };
        assert!(source.colour);
        assert_eq!(source.white_balance, [Some(1.2), None]);

        for (keys, error) in [
            (format!("usb = \"any\"\n{colour}"), "needs csi_video"),
            (
                format!("{csi}\nwhite_balance_blue = 1.2"),
                "need pixel_format",
            ),
            (
                format!("{csi}\n{colour}\nwhite_balance_red = 0.0"),
                "0.1 to 8",
            ),
        ] {
            let e = format!("{:#}", parse(&keys).unwrap_err());
            assert!(e.contains(error), "{e}");
        }
    }
}
