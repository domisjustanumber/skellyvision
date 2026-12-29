//! The config file (spec section 9): the camera-to-channel mapping, the network interface,
//! the default mode, exposure and gain of each channel, and the device name strings.
//! Everything else is set live over GenICam.
//!
//! A problem in the file never stops the bridge (ADR-8F7C). The parser is strict for each setting
//! alone: it leaves out a setting that it does not know, turns off a camera whose block it cannot
//! use, and puts each problem in [`Config::problems`].

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use toml::{Table, Value};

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
    /// One for each channel, in the order of the channels.
    #[serde(skip)]
    pub cameras: Vec<CameraConfig>,
    /// What the bridge could not use in the file. `BridgeConfigProblems` reports it.
    #[serde(skip)]
    pub problems: Vec<String>,
}

/// The bridge takes 1 to 4 cameras (spec section 4).
const MAX_CAMERAS: usize = 4;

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
    /// The bridge cannot use the block of this camera. The channel stays, and does not open. The
    /// address is known when only another setting is bad. No other channel takes that camera.
    Off(Option<UvcAddress>),
}

impl CameraSource {
    /// Whether the bridge encodes the frames of this source to H.264.
    pub fn encodes(&self) -> bool {
        matches!(self, Self::Y8Replay { .. } | Self::Csi(_))
    }

    /// The USB camera that the entry names.
    pub fn usb_address(&self) -> Option<&UvcAddress> {
        match self {
            Self::Uvc(u) => Some(&u.address),
            Self::Off(address) => address.as_ref(),
            _ => None,
        }
    }
}

/// One camera of the config, checked at the load.
#[derive(Debug, Clone)]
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

/// The PFNC value of a format that the bridge knows.
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct PixelFormat(u32);

impl TryFrom<String> for PixelFormat {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        let value = pfnc::from_name(&name).ok_or_else(|| format!("unknown format {name:?}"))?;
        Ok(Self(value))
    }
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
    pixel_format: Option<PixelFormat>,
    /// The white-balance gains of a colour CSI camera.
    white_balance_red: Option<f64>,
    white_balance_blue: Option<f64>,
    /// Replay only: the frame rates that the replay source offers.
    replay_rates: Option<Vec<f64>>,
}

impl TryFrom<CameraEntry> for CameraConfig {
    type Error = anyhow::Error;

    fn try_from(c: CameraEntry) -> Result<Self> {
        let uvc = |address| {
            CameraSource::Uvc(UvcSource {
                address,
                model_offset_ns: c.model_offset_ns,
                fallback_latency_ns: c.fallback_latency_ns,
            })
        };
        if c.csi_subdev.is_some() && c.csi_video.is_none() {
            bail!("csi_subdev needs csi_video");
        }
        let encodes = c.csi_video.is_some() || c.y8_replay.is_some();
        let pixel_format = match c.pixel_format {
            Some(PixelFormat(value)) => value,
            None if encodes => pfnc::MONO8,
            None => pfnc::YCBCR422_8,
        };
        let colour = pixel_format == pfnc::YCBCR420_8_SEMIPLANAR;
        if colour && c.csi_video.is_none() {
            bail!("pixel_format {} needs csi_video", pfnc::name(pixel_format));
        }
        let white_balance = [c.white_balance_red, c.white_balance_blue];
        for gain in white_balance.into_iter().flatten() {
            if !colour {
                bail!(
                    "white_balance_red and white_balance_blue need pixel_format {}",
                    pfnc::name(pfnc::YCBCR420_8_SEMIPLANAR)
                );
            }
            if !(0.1..=8.0).contains(&gain) {
                bail!("a white-balance gain must be from 0.1 to 8");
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
                "set exactly one of usb, usb_port, device, camera_id, replay, y8_replay and csi_video"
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
            channel: c.channel,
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

impl CameraConfig {
    /// A channel whose block the bridge cannot use.
    fn off(channel: usize) -> Self {
        Self {
            channel,
            source: CameraSource::Off(None),
            encoder: None,
            encoder_settings: EncoderSettings::default(),
            width: None,
            height: None,
            fps: None,
            exposure_us: default_exposure(),
            gain: 0.0,
            exposure_auto: false,
            pixel_format: pfnc::YCBCR422_8,
        }
    }

    /// Reads the block of a channel.
    fn read(channel: usize, block: Table, problems: &mut Vec<String>) -> Self {
        let start = Table::from_iter([("channel".to_string(), Value::Integer(channel as i64))]);
        let (good, bad) = usable(block, start, |t| read_as::<CameraEntry>(t).map(drop));
        let mut off = false;
        for (key, e) in bad {
            problems.push(if is_unknown(&e) {
                format!("channel {channel}: unknown setting {key}, ignored")
            } else {
                off = true;
                format!("channel {channel}: the camera is off, because {key} is bad: {e}")
            });
        }
        let camera = read_as::<CameraEntry>(&good)
            .map_err(anyhow::Error::msg)
            .and_then(Self::try_from);
        match camera {
            Ok(c) if off => Self {
                source: CameraSource::Off(c.source.usb_address().cloned()),
                ..c
            },
            Ok(c) => c,
            Err(e) => {
                if !off {
                    problems.push(format!("channel {channel}: the camera is off: {e:#}"));
                }
                Self::off(channel)
            }
        }
    }
}

fn read_as<T: DeserializeOwned>(table: &Table) -> Result<T, String> {
    let read: Result<T, toml::de::Error> = table.clone().try_into();
    read.map_err(|e| e.message().to_string())
}

/// Whether the error of [`read_as`] says that the struct does not have this field.
fn is_unknown(error: &str) -> bool {
    error.starts_with("unknown field")
}

/// Adds the settings of `table` to `start`, one at a time. Leaves out each one that `check` refuses,
/// and gives it back with the error.
fn usable(
    table: Table,
    start: Table,
    check: impl Fn(&Table) -> Result<(), String>,
) -> (Table, Vec<(String, String)>) {
    let mut good = start;
    let mut bad = Vec::new();
    for (key, value) in table {
        good.insert(key.clone(), value);
        if let Err(e) = check(&good) {
            good.remove(&key);
            bad.push((key, e));
        }
    }
    (good, bad)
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
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        let mut c = Self::parse(&text);
        for p in &c.problems {
            log::warn!("{}: {p}", path.display());
        }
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

    /// Reads the text of a config file. What the bridge cannot use is in `problems`.
    pub fn parse(text: &str) -> Self {
        let mut problems = Vec::new();
        let mut root = text.parse::<Table>().unwrap_or_else(|e| {
            let at = e.span().map_or(0, |s| s.start);
            let line = text.bytes().take(at).filter(|b| *b == b'\n').count() + 1;
            problems.push(format!(
                "all cameras are off, because line {line} is not TOML: {}",
                e.message()
            ));
            // The network interface is necessary to reach the bridge. So use the lines above the first
            // table that are correct alone. A camera block is never used in part.
            let device: Vec<&str> = text
                .lines()
                .take_while(|l| !l.trim_start().starts_with('['))
                .filter(|l| l.parse::<Table>().is_ok())
                .collect();
            device.join("\n").parse().unwrap_or_default()
        });
        let readable = problems.is_empty();

        let mut blocks: BTreeMap<usize, Vec<Table>> = BTreeMap::new();
        match root.remove("camera") {
            Some(Value::Array(list)) => {
                for (i, block) in list.into_iter().enumerate() {
                    let mut block = match block {
                        Value::Table(t) => t,
                        _ => Table::new(),
                    };
                    let channel = block.remove("channel").and_then(|c| c.as_integer());
                    match channel.and_then(|c| usize::try_from(c).ok()) {
                        Some(c) if c < MAX_CAMERAS => blocks.entry(c).or_default().push(block),
                        _ => problems.push(format!(
                            "camera block {}: ignored, because its channel is not a number from 0 to {}",
                            i + 1,
                            MAX_CAMERAS - 1
                        )),
                    }
                }
            }
            Some(_) => problems.push("camera: ignored, because it is not [[camera]]".into()),
            None if readable => problems.push("the file has no [[camera]] block".into()),
            None => {}
        }
        // A receiver knows a camera by its channel, so each channel below the highest one stays.
        let count = blocks
            .last_key_value()
            .map_or(1, |(highest, _)| highest + 1);
        let any_block = !blocks.is_empty();
        let mut cameras: Vec<CameraConfig> = (0..count)
            .map(|channel| {
                let mut of_channel = blocks.remove(&channel).unwrap_or_default();
                match (of_channel.pop(), of_channel.is_empty()) {
                    (Some(block), true) => CameraConfig::read(channel, block, &mut problems),
                    (Some(_), false) => {
                        problems.push(format!(
                            "channel {channel}: the camera is off, because the file has more than one block for it"
                        ));
                        CameraConfig::off(channel)
                    }
                    (None, _) => {
                        if any_block {
                            problems.push(format!("channel {channel}: the file has no block for it"));
                        }
                        CameraConfig::off(channel)
                    }
                }
            })
            .collect();
        let names_a_node =
            |c: &CameraConfig| matches!(c.source.usb_address(), Some(UvcAddress::Device(_)));
        if cameras.iter().any(names_a_node) {
            // The bridge cannot tell which USB camera has the node, so "any" could take it.
            for c in &mut cameras {
                if c.source.usb_address() == Some(&UvcAddress::Any) {
                    problems.push(format!(
                        "channel {}: the camera is off, because usb = \"any\" does not work together with device: use usb_port for the other camera",
                        c.channel
                    ));
                    c.source = CameraSource::Off(None);
                }
            }
        }

        let mut ignore = |prefix: &str, bad: Vec<(String, String)>| {
            for (key, e) in bad {
                problems.push(if is_unknown(&e) {
                    format!("unknown setting {prefix}{key}, ignored")
                } else {
                    format!("{prefix}{key}: ignored, because it is bad: {e}")
                });
            }
        };
        if let Some(Value::Table(names)) = root.get_mut("device") {
            let (good, bad) = usable(std::mem::take(names), Table::new(), |t| {
                read_as::<DeviceNames>(t).map(drop)
            });
            *names = good;
            ignore("device.", bad);
        }
        let (root, bad) = usable(root, Table::new(), |t| {
            read_as::<Self>(t).and_then(|c| c.check())
        });
        ignore("", bad);
        let settings: Self = read_as(&root).expect("each setting was checked");
        Self {
            cameras,
            problems,
            ..settings
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.queue_frames == 0 || self.resend_frames == 0 {
            return Err("it must be at least 1".into());
        }
        let address = self.gvcp_bind.parse::<Ipv4Addr>();
        address.map_err(|_| "it is not an IPv4 address".to_string())?;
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
        );
        assert_eq!(c.problems, [""; 0]);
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
        let c = Config::parse(any);
        assert!(
            matches!(&c.cameras[0].source, CameraSource::Uvc(u) if u.address == UvcAddress::Any)
        );
        // The bridge cannot tell which camera has the node, so only that channel works.
        let c = Config::parse(&format!(
            "{any}[[camera]]\nchannel = 1\ndevice = \"/dev/video0\"\n"
        ));
        assert_eq!(c.cameras[0].source, CameraSource::Off(None));
        assert!(matches!(c.cameras[1].source, CameraSource::Uvc(_)));
        assert!(c.problems[0].starts_with("channel 0: the camera is off"));
    }

    #[test]
    fn the_example_config_parses() {
        let c = Config::parse(include_str!("../examples/bridge.toml"));
        assert_eq!(c.problems, [""; 0]);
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
        );
        assert_eq!(c.problems, [""; 0]);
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
    }

    /// Channel 0 is a good camera. `block` is the block of channel 1.
    fn with_channel_1(block: &str) -> Config {
        Config::parse(&format!(
            "interface = \"eth0\"\n[[camera]]\nchannel = 0\nreplay = \"a\"\n[[camera]]\nchannel = 1\n{block}\n"
        ))
    }

    #[test]
    fn an_unknown_setting_is_ignored_and_reported() {
        let c = with_channel_1("usb_port = \"1-1\"\nexposur_us = 5.0\ngain = 2.0");
        assert_eq!(
            c.problems,
            ["channel 1: unknown setting exposur_us, ignored"]
        );
        assert!(matches!(c.cameras[1].source, CameraSource::Uvc(_)));
        assert_eq!((c.cameras[1].gain, c.cameras[1].exposure_us), (2.0, 1000.0));

        let c = Config::parse(
            "colour = 1\nqueue_frames = 0\ngvcp_bind = \"x\"\ngvcp_port = 5000\n\
             [device]\nuser_name = \"left\"\nserial = 5\nplace = \"desk\"\n\
             [[camera]]\nchannel = 0\nusb = \"any\"\n",
        );
        assert_eq!((c.queue_frames, c.gvcp_port), (2, 5000));
        assert_eq!((&*c.gvcp_bind, &*c.device.user_name), ("0.0.0.0", "left"));
        assert_eq!(c.problems.len(), 5, "{:?}", c.problems);
        for text in [
            "unknown setting colour, ignored",
            "unknown setting device.place, ignored",
            "device.serial: ignored, because it is bad: invalid type",
            "queue_frames: ignored, because it is bad: it must be at least 1",
            "gvcp_bind: ignored, because it is bad",
        ] {
            assert!(
                c.problems.iter().any(|p| p.starts_with(text)),
                "{text} is not in {:?}",
                c.problems
            );
        }
    }

    #[test]
    fn a_camera_with_a_bad_value_is_off_and_the_others_work() {
        let port = || Some(UvcAddress::UsbPort("1-1".into()));
        for (block, address, text) in [
            // Another channel must not take the camera of a channel that is off.
            (
                "usb_port = \"1-1\"\nwidth = \"big\"",
                port(),
                "width is bad: invalid type",
            ),
            (
                "usb_port = \"1-1\"\npixel_format = \"RGB8\"",
                port(),
                "pixel_format is bad: unknown format \"RGB8\"",
            ),
            (
                "usb_port = \"1-1\"\ndevice = \"/dev/video0\"",
                None,
                "set exactly one of usb,",
            ),
            (
                "csi_subdev = \"/dev/v4l-subdev2\"",
                None,
                "csi_subdev needs csi_video",
            ),
            ("usb = \"1-2\"", None, "usb is bad: unknown variant"),
            ("", None, "set exactly one of usb,"),
        ] {
            let c = with_channel_1(block);
            assert_eq!(c.cameras[1].source, CameraSource::Off(address), "{block}");
            assert!(matches!(c.cameras[0].source, CameraSource::Replay { .. }));
            assert_eq!(c.problems.len(), 1, "{:?}", c.problems);
            let p = &c.problems[0];
            assert!(
                p.starts_with("channel 1: the camera is off") && p.contains(text),
                "{p}"
            );
        }
    }

    #[test]
    fn each_channel_keeps_its_number_when_a_block_is_bad() {
        let block = |channel: &str| format!("[[camera]]\nchannel = {channel}\nreplay = \"a\"\n");
        let off = |text: &str| {
            let c = Config::parse(text);
            let off = |c: &CameraConfig| matches!(c.source, CameraSource::Off(_));
            (c.cameras.iter().map(off).collect::<Vec<_>>(), c.problems)
        };
        // A gap, two blocks for one channel, and a channel that does not exist.
        let (cameras, problems) = off(&(block("0") + &block("2")));
        assert_eq!(cameras, [false, true, false]);
        assert_eq!(problems, ["channel 1: the file has no block for it"]);
        let (cameras, problems) = off(&(block("0") + &block("1") + &block("0")));
        assert_eq!((cameras, problems.len()), (vec![true, false], 1));
        for bad in ["4", "-1", "\"0\""] {
            let (cameras, problems) = off(&(block("0") + &block(bad)));
            assert_eq!(cameras, [false]);
            assert!(
                problems[0].starts_with("camera block 2: ignored"),
                "{problems:?}"
            );
        }
        for (text, problem) in [
            ("", "the file has no [[camera]] block"),
            (
                "[camera]\nchannel = 0\n",
                "camera: ignored, because it is not [[camera]]",
            ),
        ] {
            assert_eq!(off(text), (vec![true], vec![problem.to_string()]));
        }
    }

    #[test]
    fn a_file_that_is_not_toml_turns_all_cameras_off_and_keeps_the_interface() {
        let c = Config::parse(
            "interface = \"eth0\"\nptp = \"\n[[camera]]\nchannel = 0\nusb = \"any\"\n",
        );
        assert_eq!(c.interface.as_deref(), Some("eth0"));
        assert_eq!(c.cameras.len(), 1);
        assert_eq!(c.cameras[0].source, CameraSource::Off(None));
        assert_eq!(c.problems.len(), 1);
        assert!(
            c.problems[0].starts_with("all cameras are off, because line 2 is not TOML"),
            "{:?}",
            c.problems
        );
    }

    #[test]
    fn a_colour_csi_camera_has_its_pixel_format_and_white_balance() {
        let parse = |keys: &str| Config::parse(&format!("[[camera]]\nchannel = 0\n{keys}\n"));
        let colour = "pixel_format = \"YCbCr420_8_YY_CbCr_Semiplanar\"";
        let csi = "csi_video = \"/dev/csi1-isp\"";

        let c = parse(&format!("{csi}\n{colour}\nwhite_balance_red = 1.2"));
        assert_eq!(c.problems, [""; 0]);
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
            let c = parse(&keys);
            assert_eq!(c.cameras[0].source, CameraSource::Off(None));
            assert_eq!(c.problems.len(), 1);
            assert!(c.problems[0].contains(error), "{:?}", c.problems);
        }
    }
}
