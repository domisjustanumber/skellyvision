//! The register map of the device: the bootstrap registers, one stream channel block for each
//! camera, the feature registers of the GenICam XML, and the XML file in device memory.
//!
//! The GVCP server calls [`DeviceState::read_mem`] and [`DeviceState::write_u32`] and friends
//! under one mutex. A write can return [`Effect`]s. The server does them after it releases the
//! lock, for example a start of acquisition or a test packet.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use super::consts::*;
use crate::encode::EncoderSettings;
use crate::frame::{PayloadKind, SourceStats, VideoMode, mode_is_valid, nearest_rate};
use crate::ptp::{DeviceClock, PtpReport, PtpState};

/// The device-level feature registers.
/// The range of DeviceLinkThroughputLimit, in bits per second. The register has 32 bits.
pub const MIN_THROUGHPUT_BPS: u32 = 1_000_000;
pub const MAX_THROUGHPUT_BPS: u32 = 4_000_000_000;

pub mod feat {
    /// DeviceFirmwareVersion, a 32-byte string.
    pub const FIRMWARE_VERSION: u32 = 0x0001_0000;
    pub const FIRMWARE_VERSION_LEN: u32 = 32;
    pub const SOURCE_COUNT: u32 = 0x0001_0040;
    /// DeviceLinkThroughputLimit, in bits per second.
    pub const THROUGHPUT_LIMIT: u32 = 0x0001_0044;
    /// DeviceLinkThroughputLimitMode: 0 = Off, 1 = On.
    pub const THROUGHPUT_LIMIT_MODE: u32 = 0x0001_0048;
    pub const CHUNK_MODE_ACTIVE: u32 = 0x0001_004C;
    /// ChunkEnable of chunk selector `s` is at `CHUNK_ENABLE_BASE + 4 * s`.
    pub const CHUNK_ENABLE_BASE: u32 = 0x0001_0050;

    /// The PTP features (spec section 6). Only a device with a PTP clock has them.
    pub const PTP_ENABLE: u32 = 0x0001_0080;
    pub const PTP_DATA_SET_LATCH: u32 = 0x0001_0084;
    /// PtpStatus: see [`crate::ptp::PortState`]. This and the next three are latched values.
    pub const PTP_STATUS: u32 = 0x0001_0088;
    /// PtpServoStatus: 0 = Unknown, 1 = Locked.
    pub const PTP_SERVO_STATUS: u32 = 0x0001_008C;
    /// PtpOffsetFromMaster in nanoseconds, a signed 64-bit number.
    pub const PTP_OFFSET: u32 = 0x0001_0090;
    pub const PTP_GRANDMASTER_ID: u32 = 0x0001_0098;
    pub const PTP_CLOCK_ID: u32 = 0x0001_00A0;
    pub const PTP_CLOCK_ID_END: u32 = 0x0001_00A7;

    /// The first per-source block. Source `i` starts at `SOURCE_BASE + i * SOURCE_STRIDE`.
    pub const SOURCE_BASE: u32 = 0x0002_0000;
    pub const SOURCE_STRIDE: u32 = 0x0000_1000;

    /// Offsets inside a source block.
    pub const WIDTH: u32 = 0x00;
    pub const HEIGHT: u32 = 0x04;
    /// AcquisitionFrameRate, a big-endian f64.
    pub const FRAME_RATE: u32 = 0x08;
    /// ExposureTime in microseconds, a big-endian f64.
    pub const EXPOSURE_TIME: u32 = 0x10;
    /// Gain, a big-endian f64.
    pub const GAIN: u32 = 0x18;
    /// ExposureAuto: 0 = Off, 2 = Continuous.
    pub const EXPOSURE_AUTO: u32 = 0x20;
    pub const PIXEL_FORMAT: u32 = 0x24;
    pub const PAYLOAD_SIZE: u32 = 0x28;
    /// AcquisitionMode: only 0 = Continuous.
    pub const ACQUISITION_MODE: u32 = 0x2C;
    pub const ACQUISITION_START: u32 = 0x30;
    pub const ACQUISITION_STOP: u32 = 0x34;
    /// ImageCompressionMode: 1 = JPEG (a UVC camera), 2 = H264 (an encoding source).
    pub const COMPRESSION_MODE: u32 = 0x38;
    /// BridgeCameraStatus: see [`super::CameraStatus`].
    pub const CAMERA_STATUS: u32 = 0x3C;
    pub const FRAMES_CAPTURED: u32 = 0x40;
    pub const FRAMES_SENT: u32 = 0x48;
    pub const FRAMES_DROPPED: u32 = 0x50;
    pub const TIMESTAMP_FALLBACKS: u32 = 0x58;
    pub const MEASURED_BITRATE: u32 = 0x60;
    /// BridgeVideoMode: an index into the mode list of the whole device.
    pub const VIDEO_MODE: u32 = 0x68;
    /// AcquisitionStatus: 1 while the source acquires.
    pub const ACQUISITION_STATUS: u32 = 0x6C;
    pub const EXPOSURE_MIN: u32 = 0x70;
    pub const EXPOSURE_MAX: u32 = 0x78;
    pub const GAIN_MIN: u32 = 0x80;
    pub const GAIN_MAX: u32 = 0x88;
    pub const WIDTH_MAX: u32 = 0x90;
    pub const HEIGHT_MAX: u32 = 0x94;
    /// The encoder features of an encoding source (spec `phase2-csi.md`, section 6). They can
    /// change only while the source does not acquire.
    /// BridgeEncoderGopLength: frames from one IDR frame to the next.
    pub const ENCODER_GOP: u32 = 0x98;
    /// BridgeEncoderQpMin and BridgeEncoderQpMax.
    pub const ENCODER_QP_MIN: u32 = 0x9C;
    pub const ENCODER_QP_MAX: u32 = 0xA0;
    /// BridgeEncoderMaxBitrate, in bits per second.
    pub const ENCODER_MAX_BITRATE: u32 = 0xA4;
    /// BridgeModeList, a 1024-byte string: "1280x720@120,60;1920x1080@60".
    pub const MODE_LIST: u32 = 0x400;
    pub const MODE_LIST_LEN: u32 = 1024;

    /// Where the XML file is in device memory.
    pub const XML_ADDRESS: u32 = 0x0010_0000;
}

/// The chunk selectors, in the order of the ChunkSelector enumeration.
pub mod chunk {
    pub const SEL_TIMESTAMP: usize = 0;
    pub const SEL_EXPOSURE_TIME: usize = 1;
    pub const SEL_GAIN: usize = 2;
    pub const SEL_TIMESTAMP_SOURCE: usize = 3;
    pub const SEL_UVC_DEBUG: usize = 4;
    pub const COUNT: usize = 5;

    /// The chunk ids on the wire.
    pub const ID_JPEG: u32 = 0xB000_0001;
    pub const ID_TIMESTAMP: u32 = 0xB000_0002;
    pub const ID_EXPOSURE_TIME: u32 = 0xB000_0003;
    pub const ID_GAIN: u32 = 0xB000_0004;
    pub const ID_TIMESTAMP_SOURCE: u32 = 0xB000_0005;
    pub const ID_UVC_DEBUG: u32 = 0xB000_0006;
    /// The H.264 access unit of a frame from an encoding source (spec `phase2-csi.md`).
    pub const ID_H264: u32 = 0xB000_0007;
}

/// The state of the camera of a source, as `BridgeCameraStatus` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CameraStatus {
    Absent = 0,
    Ready = 1,
    Streaming = 2,
    /// A different camera model is on the port. It stays an error until restart.
    WrongModel = 3,
    Error = 4,
}

/// What the device tells the rest of the bridge after a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    StartAcquisition(usize),
    StopAcquisition(usize),
    /// Exposure, gain or exposure auto changed.
    ApplyControls(usize),
    /// Width, height or frame rate changed.
    ModeChanged(usize),
    FireTestPacket(usize),
    /// The destination, port, packet size or delay of a stream channel changed.
    ChannelChanged(usize),
    /// The controller lost control. Each stream stops.
    ControlReleased,
}

/// The identity strings of the device.
#[derive(Debug, Clone)]
pub struct Identity {
    pub manufacturer: String,
    pub model: String,
    pub device_version: String,
    pub manufacturer_info: String,
    pub serial: String,
    pub user_name: String,
    pub firmware_version: String,
}

/// The network settings that the bootstrap registers report.
#[derive(Debug, Clone, Copy)]
pub struct NetworkInfo {
    pub ip: Ipv4Addr,
    pub subnet: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub mac: [u8; 6],
    pub link_speed_mbps: u32,
}

/// The registers of one stream channel.
#[derive(Debug, Clone)]
pub struct ChannelRegs {
    pub host_port: u16,
    pub packet_size: u32,
    pub do_not_fragment: bool,
    /// GevSCPD, in timestamp ticks (ns).
    pub packet_delay: u32,
    pub dest: Ipv4Addr,
    pub source_port: u16,
}

impl ChannelRegs {
    pub fn destination(&self) -> Option<SocketAddrV4> {
        if self.host_port == 0 || self.dest.is_unspecified() {
            None
        } else {
            Some(SocketAddrV4::new(self.dest, self.host_port))
        }
    }
}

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
}

fn format_rate(f: f64) -> String {
    if (f - f.round()).abs() < 1e-6 {
        format!("{}", f.round() as i64)
    } else {
        format!("{f:.3}")
    }
}

/// PayloadSize: a worst-case JPEG size. A JPEG of a camera image is far below 2 bytes per pixel,
/// so the bridge uses width x height x 2 plus room for the chunks.
/// The value of ImageCompressionMode for a kind of payload.
pub fn compression_value(p: PayloadKind) -> u32 {
    match p {
        PayloadKind::Jpeg => 1,
        PayloadKind::H264 => 2,
    }
}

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

/// The whole state of the device under the GVCP mutex.
pub struct DeviceState {
    pub identity: Identity,
    pub network: NetworkInfo,
    pub heartbeat_timeout_ms: u32,
    pub gvcp_configuration: u32,
    /// The application that holds control, and whether the access is exclusive.
    pub controller: Option<(SocketAddrV4, bool)>,
    pub last_controller_packet: Instant,
    pub latched_timestamp: u64,
    /// The device clock. TimestampReset sets it to zero, and PTP moves it.
    pub clock: DeviceClock,
    pub ptp: PtpState,
    pub channels: Vec<ChannelRegs>,
    pub sources: Vec<SourceRegs>,
    pub chunk_mode_active: bool,
    pub chunk_enable: [bool; chunk::COUNT],
    pub throughput_limit_bps: u32,
    pub throughput_limit_on: bool,
    pub stats: Vec<Arc<SourceStats>>,
    pub camera_status: Vec<Arc<AtomicU32>>,
    pub mode_list: Vec<ModeEntry>,
    pub xml: Vec<u8>,
    pub xml_url: String,
    pub packet_resend: bool,
    pub primary_app: Option<SocketAddrV4>,
}

/// The result of a register access: a value, or a GVCP status code.
pub type RegResult<T> = Result<T, u16>;

impl DeviceState {
    pub fn new(
        identity: Identity,
        network: NetworkInfo,
        sources: Vec<SourceRegs>,
        stats: Vec<Arc<SourceStats>>,
        camera_status: Vec<Arc<AtomicU32>>,
        throughput_limit_bps: u32,
    ) -> Self {
        let n = sources.len();
        let mode_list = device_mode_list(&sources);
        Self {
            identity,
            network,
            heartbeat_timeout_ms: 3000,
            gvcp_configuration: 0,
            controller: None,
            last_controller_packet: Instant::now(),
            latched_timestamp: 0,
            clock: DeviceClock::monotonic_from(0),
            ptp: PtpState::default(),
            channels: (0..n)
                .map(|_| ChannelRegs {
                    host_port: 0,
                    packet_size: DEFAULT_PACKET_SIZE,
                    do_not_fragment: false,
                    packet_delay: 0,
                    dest: Ipv4Addr::UNSPECIFIED,
                    source_port: 0,
                })
                .collect(),
            sources,
            chunk_mode_active: false,
            chunk_enable: [true, true, true, true, false],
            throughput_limit_bps,
            throughput_limit_on: true,
            stats,
            camera_status,
            mode_list,
            xml: Vec::new(),
            xml_url: String::new(),
            packet_resend: true,
            primary_app: None,
        }
    }

    /// Stores the XML file and its URL.
    pub fn set_xml(&mut self, xml: Vec<u8>, file_name: &str) {
        self.xml_url = format!(
            "Local:{};{:x};{:x}",
            file_name,
            feat::XML_ADDRESS,
            xml.len()
        );
        self.xml = xml;
    }

    pub fn n_channels(&self) -> usize {
        self.channels.len()
    }

    /// The device time now, in ticks.
    pub fn device_time(&self, monotonic_ns: u64) -> u64 {
        self.clock.at(monotonic_ns)
    }

    pub fn capability(&self) -> u32 {
        let mut c = capability::NAME_REGISTER
            | capability::SERIAL_NUMBER
            | capability::CCP_APPLICATION_SOCKET
            | capability::WRITE_MEMORY;
        if self.packet_resend {
            c |= capability::PACKET_RESEND;
        }
        c
    }

    /// The bytes of a DISCOVERY_ACK: bootstrap 0x0000 to 0x00F8.
    pub fn discovery_data(&self) -> Vec<u8> {
        self.read_mem(0, reg::DISCOVERY_DATA_END as usize)
            .unwrap_or_default()
    }

    /// Whether `who` holds control.
    pub fn is_controller(&self, who: SocketAddrV4) -> bool {
        matches!(self.controller, Some((c, _)) if c == who)
    }

    /// Whether `who` can read: anyone, unless another application holds exclusive access.
    pub fn may_read(&self, who: SocketAddrV4) -> bool {
        match self.controller {
            Some((c, true)) => c == who,
            _ => true,
        }
    }

    /// Whether `who` can write: the controller, or anyone when no application holds control.
    /// A write to CCP is checked by its own rule.
    pub fn may_write(&self, who: SocketAddrV4) -> bool {
        match self.controller {
            Some((c, _)) => c == who,
            None => true,
        }
    }

    /// Reads `len` bytes at `addr`. `addr` and `len` must be multiples of 4, except in the
    /// XML region.
    pub fn read_mem(&self, addr: u32, len: usize) -> RegResult<Vec<u8>> {
        let xml_end = feat::XML_ADDRESS as u64 + self.xml.len().next_multiple_of(4) as u64;
        if addr >= feat::XML_ADDRESS && (addr as u64) < xml_end.max(feat::XML_ADDRESS as u64 + 1) {
            let start = (addr - feat::XML_ADDRESS) as usize;
            if start + len > self.xml.len().next_multiple_of(4) {
                return Err(status::INVALID_ADDRESS);
            }
            let mut out = vec![0u8; len];
            let avail = self.xml.len().saturating_sub(start).min(len);
            out[..avail].copy_from_slice(&self.xml[start..start + avail]);
            return Ok(out);
        }
        if addr % 4 != 0 || len % 4 != 0 {
            return Err(status::BAD_ALIGNMENT);
        }
        let mut out = Vec::with_capacity(len);
        for i in 0..len / 4 {
            let v = self.read_u32(addr + 4 * i as u32)?;
            out.extend_from_slice(&v.to_be_bytes());
        }
        Ok(out)
    }

    /// Reads one 32-bit register.
    pub fn read_u32(&self, addr: u32) -> RegResult<u32> {
        let n = self.n_channels() as u32;
        // Strings of the bootstrap block and of the feature block.
        let strings: [(u32, u32, &str); 8] = [
            (reg::MANUFACTURER_NAME, 32, &self.identity.manufacturer),
            (reg::MODEL_NAME, 32, &self.identity.model),
            (reg::DEVICE_VERSION, 32, &self.identity.device_version),
            (reg::MANUFACTURER_INFO, 48, &self.identity.manufacturer_info),
            (reg::SERIAL_NUMBER, 16, &self.identity.serial),
            (reg::USER_DEFINED_NAME, 16, &self.identity.user_name),
            (
                feat::FIRMWARE_VERSION,
                feat::FIRMWARE_VERSION_LEN,
                &self.identity.firmware_version,
            ),
            (reg::XML_URL_0, reg::XML_URL_SIZE, &self.xml_url),
        ];
        for (base, size, s) in strings {
            if addr >= base && addr < base + size {
                return Ok(string_word(s, size, addr - base));
            }
        }
        if (reg::XML_URL_1..reg::XML_URL_1 + reg::XML_URL_SIZE).contains(&addr) {
            return Ok(0);
        }

        let net = &self.network;
        let v = match addr {
            reg::VERSION => 0x0002_0000,
            // Big endian, device class transmitter, character set UTF-8.
            reg::DEVICE_MODE => 0x8000_0001,
            reg::MAC_HIGH => u32::from_be_bytes([0, 0, net.mac[0], net.mac[1]]),
            reg::MAC_LOW => u32::from_be_bytes([net.mac[2], net.mac[3], net.mac[4], net.mac[5]]),
            // The OS sets the address (spec section 1). Report DHCP and LLA as the options.
            reg::SUPPORTED_IP_CONFIG => 0x0000_0006,
            reg::CURRENT_IP_CONFIG => 0x0000_0006,
            0x0018 | 0x001C | 0x0020 | 0x0028 | 0x002C | 0x0030 | 0x0038 | 0x003C | 0x0040 => 0,
            reg::CURRENT_IP => u32::from(net.ip),
            reg::CURRENT_SUBNET => u32::from(net.subnet),
            reg::CURRENT_GATEWAY => u32::from(net.gateway),
            reg::NUM_NETWORK_INTERFACES => 1,
            reg::PERSISTENT_IP | reg::PERSISTENT_SUBNET | reg::PERSISTENT_GATEWAY => 0,
            reg::LINK_SPEED => net.link_speed_mbps,
            reg::NUM_MESSAGE_CHANNELS => 0,
            reg::NUM_STREAM_CHANNELS => n,
            reg::NUM_ACTION_SIGNALS => 0,
            reg::GVCP_CAPABILITY => self.capability(),
            reg::HEARTBEAT_TIMEOUT => self.heartbeat_timeout_ms,
            reg::TICK_FREQUENCY_HIGH => (TICK_FREQUENCY_HZ >> 32) as u32,
            reg::TICK_FREQUENCY_LOW => TICK_FREQUENCY_HZ as u32,
            reg::TIMESTAMP_VALUE_HIGH => (self.latched_timestamp >> 32) as u32,
            reg::TIMESTAMP_VALUE_LOW => self.latched_timestamp as u32,
            reg::DISCOVERY_ACK_DELAY => 0,
            reg::GVCP_CONFIGURATION => self.gvcp_configuration,
            reg::CCP => match self.controller {
                Some((_, true)) => CCP_CONTROL | CCP_EXCLUSIVE,
                Some((_, false)) => CCP_CONTROL,
                None => 0,
            },
            reg::PRIMARY_APP_PORT => self.primary_app.map(|a| a.port() as u32).unwrap_or(0),
            reg::PRIMARY_APP_IP => self.primary_app.map(|a| u32::from(*a.ip())).unwrap_or(0),
            feat::SOURCE_COUNT => n,
            feat::THROUGHPUT_LIMIT => self.throughput_limit_bps,
            feat::THROUGHPUT_LIMIT_MODE => self.throughput_limit_on as u32,
            feat::CHUNK_MODE_ACTIVE => self.chunk_mode_active as u32,
            feat::PTP_ENABLE..=feat::PTP_CLOCK_ID_END => self.read_ptp(addr)?,
            a if (feat::CHUNK_ENABLE_BASE..feat::CHUNK_ENABLE_BASE + 4 * chunk::COUNT as u32)
                .contains(&a)
                && a % 4 == 0 =>
            {
                self.chunk_enable[((a - feat::CHUNK_ENABLE_BASE) / 4) as usize] as u32
            }
            a if a >= reg::STREAM_CHANNEL_BASE
                && a < reg::STREAM_CHANNEL_BASE + n * reg::STREAM_CHANNEL_STRIDE =>
            {
                let ch = ((a - reg::STREAM_CHANNEL_BASE) / reg::STREAM_CHANNEL_STRIDE) as usize;
                let off = (a - reg::STREAM_CHANNEL_BASE) % reg::STREAM_CHANNEL_STRIDE;
                self.read_channel(ch, off)?
            }
            a if a >= feat::SOURCE_BASE && a < feat::SOURCE_BASE + n * feat::SOURCE_STRIDE => {
                let src = ((a - feat::SOURCE_BASE) / feat::SOURCE_STRIDE) as usize;
                let off = (a - feat::SOURCE_BASE) % feat::SOURCE_STRIDE;
                self.read_source(src, off)?
            }
            _ => return Err(status::INVALID_ADDRESS),
        };
        Ok(v)
    }

    /// Turns PTP on or off. Off gives the monotonic clock again. No stream can be active.
    pub fn set_ptp(&mut self, on: bool) {
        self.ptp.enabled = on;
        self.ptp.live = PtpReport::default();
        self.ptp.latched = PtpReport::default();
        self.clock = DeviceClock::monotonic_from(0);
    }

    fn read_ptp(&self, addr: u32) -> RegResult<u32> {
        let id = self.ptp.clock_id.ok_or(status::INVALID_ADDRESS)?;
        let r = &self.ptp.latched;
        let v = match addr & !7 {
            feat::PTP_ENABLE => (self.ptp.enabled as u64) << 32,
            feat::PTP_STATUS => (r.state as u64) << 32 | r.locked as u64,
            feat::PTP_OFFSET => r.offset_ns as u64,
            feat::PTP_GRANDMASTER_ID => r.grandmaster,
            feat::PTP_CLOCK_ID => id,
            _ => return Err(status::INVALID_ADDRESS),
        };
        Ok(if addr & 4 == 0 {
            (v >> 32) as u32
        } else {
            v as u32
        })
    }

    fn read_channel(&self, ch: usize, off: u32) -> RegResult<u32> {
        let c = &self.channels[ch];
        Ok(match off {
            reg::SC_PORT => c.host_port as u32,
            reg::SC_PACKET_SIZE => {
                c.packet_size
                    | if c.do_not_fragment {
                        SCPS_DO_NOT_FRAGMENT
                    } else {
                        0
                    }
            }
            reg::SC_PACKET_DELAY => c.packet_delay,
            reg::SC_DEST_ADDRESS => u32::from(c.dest),
            reg::SC_SOURCE_PORT => c.source_port as u32,
            // Bit 0: SCSPx is supported. Verify the other bits against the standard.
            reg::SC_CAPABILITY => 0x0000_0001,
            reg::SC_CONFIGURATION => 0,
            _ => return Err(status::INVALID_ADDRESS),
        })
    }

    fn read_source(&self, src: usize, off: u32) -> RegResult<u32> {
        let s = &self.sources[src];
        let st = &self.stats[src];
        let hi_lo = |v: u64, low: bool| if low { v as u32 } else { (v >> 32) as u32 };
        if (feat::MODE_LIST..feat::MODE_LIST + feat::MODE_LIST_LEN).contains(&off) {
            return Ok(string_word(
                &s.mode_list_text(),
                feat::MODE_LIST_LEN,
                off - feat::MODE_LIST,
            ));
        }
        let f64_at = |base: u32, v: f64| -> Option<u32> {
            if off == base {
                Some((v.to_bits() >> 32) as u32)
            } else if off == base + 4 {
                Some(v.to_bits() as u32)
            } else {
                None
            }
        };
        for (base, v) in [
            (feat::FRAME_RATE, s.fps),
            (feat::EXPOSURE_TIME, s.exposure_us),
            (feat::GAIN, s.gain),
            (feat::EXPOSURE_MIN, s.exposure_range.0),
            (feat::EXPOSURE_MAX, s.exposure_range.1),
            (feat::GAIN_MIN, s.gain_range.0),
            (feat::GAIN_MAX, s.gain_range.1),
        ] {
            if let Some(w) = f64_at(base, v) {
                return Ok(w);
            }
        }
        for (base, counter) in [
            (feat::FRAMES_CAPTURED, &st.frames_captured),
            (feat::FRAMES_SENT, &st.frames_sent),
            (feat::FRAMES_DROPPED, &st.frames_dropped),
            (feat::TIMESTAMP_FALLBACKS, &st.timestamp_fallbacks),
            (feat::MEASURED_BITRATE, &st.bitrate_bps),
        ] {
            if off == base || off == base + 4 {
                return Ok(hi_lo(counter.load(Ordering::Relaxed), off == base + 4));
            }
        }
        Ok(match off {
            feat::WIDTH => s.width,
            feat::HEIGHT => s.height,
            feat::EXPOSURE_AUTO => {
                if s.exposure_auto {
                    2
                } else {
                    0
                }
            }
            feat::PIXEL_FORMAT => s.pixel_format,
            feat::PAYLOAD_SIZE => s.payload_size,
            feat::ACQUISITION_MODE => 0,
            feat::ACQUISITION_START | feat::ACQUISITION_STOP => 0,
            feat::COMPRESSION_MODE => compression_value(s.payload),
            feat::ENCODER_GOP => s.encoder.gop,
            feat::ENCODER_QP_MIN => s.encoder.qp_min,
            feat::ENCODER_QP_MAX => s.encoder.qp_max,
            feat::ENCODER_MAX_BITRATE => s.encoder.max_bitrate_bps.min(u32::MAX as u64) as u32,
            feat::CAMERA_STATUS => self.camera_status[src].load(Ordering::Relaxed),
            feat::VIDEO_MODE => self
                .mode_list
                .iter()
                .position(|e| {
                    e.width == s.width && e.height == s.height && (e.fps - s.fps).abs() < 0.01
                })
                .unwrap_or(0) as u32,
            feat::ACQUISITION_STATUS => s.acquiring as u32,
            feat::WIDTH_MAX => s.modes.iter().map(|m| m.width).max().unwrap_or(0),
            feat::HEIGHT_MAX => s.modes.iter().map(|m| m.height).max().unwrap_or(0),
            _ => return Err(status::INVALID_ADDRESS),
        })
    }

    /// Writes `data` at `addr`, one 32-bit register at a time. An error stops the write, and the
    /// registers before it keep their new values. So `effects` also gets their effects then.
    pub fn write_mem(
        &mut self,
        addr: u32,
        data: &[u8],
        monotonic_ns: u64,
        effects: &mut Vec<Effect>,
    ) -> RegResult<()> {
        if addr % 4 != 0 || data.len() % 4 != 0 {
            return Err(status::BAD_ALIGNMENT);
        }
        // A string register takes the bytes as they are.
        if self.write_string(addr, data)?.is_some() {
            return Ok(());
        }
        for (i, w) in data.chunks(4).enumerate() {
            let v = u32::from_be_bytes(w.try_into().unwrap());
            for e in self.write_u32(addr + 4 * i as u32, v, monotonic_ns)? {
                if !effects.contains(&e) {
                    effects.push(e);
                }
            }
        }
        Ok(())
    }

    fn write_string(&mut self, addr: u32, data: &[u8]) -> RegResult<Option<Vec<Effect>>> {
        if (reg::USER_DEFINED_NAME..reg::USER_DEFINED_NAME + 16).contains(&addr) {
            let off = (addr - reg::USER_DEFINED_NAME) as usize;
            if off + data.len() > 16 {
                return Err(status::INVALID_PARAMETER);
            }
            let mut buf = [0u8; 16];
            let cur = self.identity.user_name.as_bytes();
            buf[..cur.len().min(16)].copy_from_slice(&cur[..cur.len().min(16)]);
            buf[off..off + data.len()].copy_from_slice(data);
            let end = buf.iter().position(|b| *b == 0).unwrap_or(16);
            self.identity.user_name = String::from_utf8_lossy(&buf[..end]).into_owned();
            return Ok(Some(Vec::new()));
        }
        Ok(None)
    }

    /// Writes one 32-bit register.
    pub fn write_u32(&mut self, addr: u32, v: u32, monotonic_ns: u64) -> RegResult<Vec<Effect>> {
        let n = self.n_channels() as u32;
        if (reg::USER_DEFINED_NAME..reg::USER_DEFINED_NAME + 16).contains(&addr) {
            self.write_string(addr, &v.to_be_bytes())?;
            return Ok(Vec::new());
        }
        match addr {
            reg::HEARTBEAT_TIMEOUT => {
                self.heartbeat_timeout_ms = v.clamp(500, 600_000);
                Ok(vec![])
            }
            reg::TIMESTAMP_CONTROL => {
                if v & TIMESTAMP_CONTROL_RESET != 0 {
                    // The PTP time is shared with other devices.
                    if self.ptp.enabled {
                        return Err(status::ACCESS_DENIED);
                    }
                    self.clock = DeviceClock::monotonic_from(monotonic_ns);
                }
                if v & TIMESTAMP_CONTROL_LATCH != 0 {
                    self.latched_timestamp = self.device_time(monotonic_ns);
                }
                Ok(vec![])
            }
            reg::GVCP_CONFIGURATION => {
                // Heartbeat disable, PENDING_ACK and the other options are not offered.
                self.gvcp_configuration = 0;
                Ok(vec![])
            }
            reg::CCP => unreachable!("the GVCP server handles CCP"),
            feat::THROUGHPUT_LIMIT => {
                self.throughput_limit_bps = v.clamp(MIN_THROUGHPUT_BPS, MAX_THROUGHPUT_BPS);
                Ok((0..self.n_channels()).map(Effect::ChannelChanged).collect())
            }
            feat::THROUGHPUT_LIMIT_MODE => {
                self.throughput_limit_on = v != 0;
                Ok((0..self.n_channels()).map(Effect::ChannelChanged).collect())
            }
            feat::PTP_ENABLE if self.ptp.clock_id.is_some() => {
                let on = v != 0;
                if on != self.ptp.enabled {
                    // The timestamps of a stream must not jump.
                    if self.sources.iter().any(|s| s.acquiring) {
                        return Err(status::ACCESS_DENIED);
                    }
                    self.set_ptp(on);
                }
                Ok(vec![])
            }
            feat::PTP_DATA_SET_LATCH if self.ptp.clock_id.is_some() => {
                self.ptp.latched = self.ptp.live;
                Ok(vec![])
            }
            feat::CHUNK_MODE_ACTIVE => {
                self.chunk_mode_active = v != 0;
                Ok(vec![])
            }
            a if (feat::CHUNK_ENABLE_BASE..feat::CHUNK_ENABLE_BASE + 4 * chunk::COUNT as u32)
                .contains(&a)
                && a % 4 == 0 =>
            {
                self.chunk_enable[((a - feat::CHUNK_ENABLE_BASE) / 4) as usize] = v != 0;
                Ok(vec![])
            }
            a if a >= reg::STREAM_CHANNEL_BASE
                && a < reg::STREAM_CHANNEL_BASE + n * reg::STREAM_CHANNEL_STRIDE =>
            {
                let ch = ((a - reg::STREAM_CHANNEL_BASE) / reg::STREAM_CHANNEL_STRIDE) as usize;
                let off = (a - reg::STREAM_CHANNEL_BASE) % reg::STREAM_CHANNEL_STRIDE;
                self.write_channel(ch, off, v)
            }
            a if a >= feat::SOURCE_BASE && a < feat::SOURCE_BASE + n * feat::SOURCE_STRIDE => {
                let src = ((a - feat::SOURCE_BASE) / feat::SOURCE_STRIDE) as usize;
                let off = (a - feat::SOURCE_BASE) % feat::SOURCE_STRIDE;
                self.write_source(src, off, v)
            }
            _ => {
                // A known read-only register answers WRITE_PROTECT, an unknown one
                // INVALID_ADDRESS.
                if self.read_u32(addr).is_ok() {
                    Err(status::WRITE_PROTECT)
                } else {
                    Err(status::INVALID_ADDRESS)
                }
            }
        }
    }

    fn write_channel(&mut self, ch: usize, off: u32, v: u32) -> RegResult<Vec<Effect>> {
        let c = &mut self.channels[ch];
        match off {
            reg::SC_PORT => {
                c.host_port = (v & 0xFFFF) as u16;
                Ok(vec![Effect::ChannelChanged(ch)])
            }
            reg::SC_PACKET_SIZE => {
                let size = (v & SCPS_SIZE_MASK).clamp(MIN_PACKET_SIZE, MAX_PACKET_SIZE);
                c.packet_size = size;
                c.do_not_fragment = v & SCPS_DO_NOT_FRAGMENT != 0;
                let mut e = vec![Effect::ChannelChanged(ch)];
                if v & SCPS_FIRE_TEST_PACKET != 0 {
                    // The test packet uses the size that was asked for, so a receiver that asks
                    // for more than the bridge allows sees the test fail.
                    let asked = v & SCPS_SIZE_MASK;
                    if asked == size {
                        e.push(Effect::FireTestPacket(ch));
                    }
                }
                Ok(e)
            }
            reg::SC_PACKET_DELAY => {
                c.packet_delay = v;
                Ok(vec![Effect::ChannelChanged(ch)])
            }
            reg::SC_DEST_ADDRESS => {
                c.dest = Ipv4Addr::from(v);
                Ok(vec![Effect::ChannelChanged(ch)])
            }
            reg::SC_CONFIGURATION => Ok(vec![]),
            reg::SC_SOURCE_PORT | reg::SC_CAPABILITY => Err(status::WRITE_PROTECT),
            _ => Err(status::INVALID_ADDRESS),
        }
    }

    fn write_source(&mut self, src: usize, off: u32, v: u32) -> RegResult<Vec<Effect>> {
        let mode_list = self.mode_list.clone();
        let s = &mut self.sources[src];
        // The f64 registers: the high word waits for the low word.
        for base in [feat::FRAME_RATE, feat::EXPOSURE_TIME, feat::GAIN] {
            if off == base {
                s.pending_high = Some((base, v));
                return Ok(vec![]);
            }
            if off == base + 4 {
                let high = match s.pending_high.take() {
                    Some((b, h)) if b == base => h,
                    _ => {
                        let cur = match base {
                            feat::FRAME_RATE => s.fps,
                            feat::EXPOSURE_TIME => s.exposure_us,
                            _ => s.gain,
                        };
                        (cur.to_bits() >> 32) as u32
                    }
                };
                let value = f64::from_bits(((high as u64) << 32) | v as u64);
                return set_source_f64(s, src, base, value);
            }
        }
        match off {
            feat::WIDTH => {
                if s.acquiring {
                    return Err(status::ACCESS_DENIED);
                }
                if !s.modes.iter().any(|m| m.width == v) {
                    return Err(status::INVALID_PARAMETER);
                }
                s.width = v;
                if !s.modes.iter().any(|m| m.width == v && m.height == s.height) {
                    s.height = s.modes.iter().find(|m| m.width == v).unwrap().height;
                }
                fix_rate(s);
                Ok(vec![Effect::ModeChanged(src)])
            }
            feat::HEIGHT => {
                if s.acquiring {
                    return Err(status::ACCESS_DENIED);
                }
                if !s.modes.iter().any(|m| m.width == s.width && m.height == v) {
                    return Err(status::INVALID_PARAMETER);
                }
                s.height = v;
                fix_rate(s);
                Ok(vec![Effect::ModeChanged(src)])
            }
            feat::VIDEO_MODE => {
                if s.acquiring {
                    return Err(status::ACCESS_DENIED);
                }
                let e = mode_list.get(v as usize).ok_or(status::INVALID_PARAMETER)?;
                if !mode_is_valid(&s.modes, e.width, e.height, e.fps) {
                    return Err(status::INVALID_PARAMETER);
                }
                s.width = e.width;
                s.height = e.height;
                s.fps = e.fps;
                s.payload_size = worst_case_jpeg_size(s.width, s.height);
                Ok(vec![Effect::ModeChanged(src)])
            }
            feat::ENCODER_GOP
            | feat::ENCODER_QP_MIN
            | feat::ENCODER_QP_MAX
            | feat::ENCODER_MAX_BITRATE => {
                if s.payload != PayloadKind::H264 {
                    return Err(status::WRITE_PROTECT);
                }
                if s.acquiring {
                    return Err(status::ACCESS_DENIED);
                }
                let mut e = s.encoder;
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
                s.encoder = c;
                Ok(vec![])
            }
            feat::EXPOSURE_AUTO => {
                s.exposure_auto = match v {
                    0 => false,
                    2 => true,
                    _ => return Err(status::INVALID_PARAMETER),
                };
                Ok(vec![Effect::ApplyControls(src)])
            }
            feat::ACQUISITION_MODE => {
                if v == 0 {
                    Ok(vec![])
                } else {
                    Err(status::INVALID_PARAMETER)
                }
            }
            feat::ACQUISITION_START => {
                if v == 0 {
                    return Ok(vec![]);
                }
                s.acquiring = true;
                Ok(vec![Effect::StartAcquisition(src)])
            }
            feat::ACQUISITION_STOP => {
                if v == 0 {
                    return Ok(vec![]);
                }
                s.acquiring = false;
                Ok(vec![Effect::StopAcquisition(src)])
            }
            _ => {
                if self.read_source(src, off).is_ok() {
                    Err(status::WRITE_PROTECT)
                } else {
                    Err(status::INVALID_ADDRESS)
                }
            }
        }
    }

    /// Releases control: the controller is gone, each acquisition stops, each stream channel
    /// closes.
    pub fn release_control(&mut self) -> Vec<Effect> {
        self.controller = None;
        self.primary_app = None;
        let mut e = vec![Effect::ControlReleased];
        for (i, s) in self.sources.iter_mut().enumerate() {
            if s.acquiring {
                s.acquiring = false;
                e.push(Effect::StopAcquisition(i));
            }
        }
        for (i, c) in self.channels.iter_mut().enumerate() {
            c.host_port = 0;
            e.push(Effect::ChannelChanged(i));
        }
        e
    }

    /// The share of the throughput limit for one stream, in bytes per second, or `None` when
    /// the limit is off.
    pub fn stream_share_bytes_per_s(&self) -> Option<u64> {
        if !self.throughput_limit_on {
            return None;
        }
        // A receiver can start a channel whose camera is absent. That channel sends nothing.
        let active = self
            .sources
            .iter()
            .zip(&self.camera_status)
            .filter(|(s, status)| {
                s.acquiring && status.load(Ordering::Relaxed) != CameraStatus::Absent as u32
            })
            .count()
            .max(1);
        Some(self.throughput_limit_bps as u64 / 8 / active as u64)
    }
}

fn fix_rate(s: &mut SourceRegs) {
    if let Some(r) = nearest_rate(&s.modes, s.width, s.height, s.fps) {
        s.fps = r;
    }
    s.payload_size = worst_case_jpeg_size(s.width, s.height);
}

fn set_source_f64(s: &mut SourceRegs, src: usize, base: u32, value: f64) -> RegResult<Vec<Effect>> {
    if !value.is_finite() {
        return Err(status::INVALID_PARAMETER);
    }
    match base {
        feat::FRAME_RATE => {
            if s.acquiring {
                return Err(status::ACCESS_DENIED);
            }
            if !mode_is_valid(&s.modes, s.width, s.height, value) {
                return Err(status::INVALID_PARAMETER);
            }
            s.fps = nearest_rate(&s.modes, s.width, s.height, value).unwrap_or(value);
            Ok(vec![Effect::ModeChanged(src)])
        }
        feat::EXPOSURE_TIME => {
            if value < s.exposure_range.0 || value > s.exposure_range.1 {
                return Err(status::INVALID_PARAMETER);
            }
            s.exposure_us = crate::camera::snap_to_steps(&s.exposure_steps, value);
            Ok(vec![Effect::ApplyControls(src)])
        }
        _ => {
            if value < s.gain_range.0 || value > s.gain_range.1 {
                return Err(status::INVALID_PARAMETER);
            }
            s.gain = value;
            Ok(vec![Effect::ApplyControls(src)])
        }
    }
}

/// The 32-bit word at byte `off` of a string register of `size` bytes, zero-padded.
fn string_word(s: &str, size: u32, off: u32) -> u32 {
    let bytes = s.as_bytes();
    let mut w = [0u8; 4];
    for (i, b) in w.iter_mut().enumerate() {
        let at = (off as usize) + i;
        // Keep the last byte of the register a terminator.
        if at < bytes.len() && at < size as usize - 1 {
            *b = bytes[at];
        }
    }
    u32::from_be_bytes(w)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_device_with_no_ptp_clock_has_no_ptp_registers() {
        let mut st = sample_state(1);
        assert_eq!(st.read_u32(feat::PTP_ENABLE), Err(status::INVALID_ADDRESS));
        assert_eq!(
            st.write_u32(feat::PTP_ENABLE, 1, 0),
            Err(status::INVALID_ADDRESS)
        );
    }

    #[test]
    fn ptp_changes_only_while_no_stream_is_active() {
        let mut st = sample_state(2);
        st.ptp.clock_id = Some(0x0102_0304_0506_0708);
        st.sources[1].acquiring = true;
        assert_eq!(
            st.write_u32(feat::PTP_ENABLE, 1, 0),
            Err(status::ACCESS_DENIED)
        );
        // The value that it has already is not a change.
        assert_eq!(st.write_u32(feat::PTP_ENABLE, 0, 0), Ok(vec![]));
        st.sources[1].acquiring = false;
        assert_eq!(st.write_u32(feat::PTP_ENABLE, 1, 0), Ok(vec![]));
        assert_eq!(st.read_u32(feat::PTP_ENABLE), Ok(1));
        assert_eq!(
            st.write_u32(reg::TIMESTAMP_CONTROL, TIMESTAMP_CONTROL_RESET, 5),
            Err(status::ACCESS_DENIED)
        );
        st.sources[0].acquiring = true;
        assert_eq!(
            st.write_u32(feat::PTP_ENABLE, 0, 0),
            Err(status::ACCESS_DENIED)
        );
    }

    #[test]
    fn the_ptp_values_are_those_of_the_latch() {
        let mut st = sample_state(1);
        st.ptp.clock_id = Some(0x0102_0304_0506_0708);
        st.set_ptp(true);
        st.ptp.live = PtpReport {
            state: crate::ptp::PortState::Slave,
            locked: true,
            offset_ns: -2,
            grandmaster: 0x1112_1314_1516_1718,
        };
        assert_eq!(st.read_u32(feat::PTP_STATUS), Ok(3));
        st.write_u32(feat::PTP_DATA_SET_LATCH, 1, 0).unwrap();
        assert_eq!(st.read_u32(feat::PTP_STATUS), Ok(9));
        assert_eq!(st.read_u32(feat::PTP_SERVO_STATUS), Ok(1));
        let offset = st.read_mem(feat::PTP_OFFSET, 8).unwrap();
        assert_eq!(i64::from_be_bytes(offset.try_into().unwrap()), -2);
        assert_eq!(st.read_u32(feat::PTP_GRANDMASTER_ID), Ok(0x1112_1314));
        assert_eq!(st.read_u32(feat::PTP_CLOCK_ID + 4), Ok(0x0506_0708));
        assert_eq!(
            st.write_u32(feat::PTP_STATUS, 1, 0),
            Err(status::WRITE_PROTECT)
        );
    }

    pub fn sample_state(n: usize) -> DeviceState {
        let modes = vec![
            VideoMode {
                width: 1920,
                height: 1080,
                fps: vec![120.0, 60.0],
            },
            VideoMode {
                width: 1280,
                height: 720,
                fps: vec![120.0, 60.0, 30.0],
            },
        ];
        let sources: Vec<SourceRegs> = (0..n)
            .map(|_| {
                SourceRegs::new(
                    modes.clone(),
                    1280,
                    720,
                    120.0,
                    1000.0,
                    0.0,
                    (100.0, 100_000.0),
                    (0.0, 100.0),
                    0x0210_0032,
                )
            })
            .collect();
        DeviceState::new(
            Identity {
                manufacturer: "FreeMoCap".into(),
                model: "USB GigE Vision bridge".into(),
                device_version: "0.1.0".into(),
                manufacturer_info: "".into(),
                serial: "SN0001".into(),
                user_name: "bench".into(),
                firmware_version: "0.1.0".into(),
            },
            NetworkInfo {
                ip: Ipv4Addr::new(127, 0, 0, 1),
                subnet: Ipv4Addr::new(255, 0, 0, 0),
                gateway: Ipv4Addr::UNSPECIFIED,
                mac: [0x02, 0, 0, 0, 0, 1],
                link_speed_mbps: 1000,
            },
            sources,
            (0..n).map(|_| Arc::new(SourceStats::default())).collect(),
            (0..n).map(|_| Arc::new(AtomicU32::new(1))).collect(),
            900_000_000,
        )
    }

    #[test]
    fn a_channel_with_an_absent_camera_takes_no_share_of_the_limit() {
        let mut s = sample_state(4);
        for source in &mut s.sources {
            source.acquiring = true;
        }
        assert_eq!(s.stream_share_bytes_per_s(), Some(900_000_000 / 8 / 4));
        for status in &s.camera_status[2..] {
            status.store(CameraStatus::Absent as u32, Ordering::Relaxed);
        }
        assert_eq!(s.stream_share_bytes_per_s(), Some(900_000_000 / 8 / 2));
        for status in &s.camera_status {
            status.store(CameraStatus::Absent as u32, Ordering::Relaxed);
        }
        assert_eq!(s.stream_share_bytes_per_s(), Some(900_000_000 / 8));
    }

    #[test]
    fn bootstrap_reports_identity_and_channels() {
        let s = sample_state(3);
        assert_eq!(s.read_u32(reg::NUM_STREAM_CHANNELS), Ok(3));
        assert_eq!(s.read_u32(reg::VERSION), Ok(0x0002_0000));
        let model = s.read_mem(reg::MODEL_NAME, 32).unwrap();
        assert!(model.starts_with(b"USB GigE Vision bridge\0"));
        assert_eq!(s.read_u32(reg::CURRENT_IP), Ok(0x7F00_0001));
        assert_eq!(s.discovery_data().len(), 0xF8);
        assert_eq!(s.read_u32(reg::TICK_FREQUENCY_LOW), Ok(1_000_000_000));
        assert_eq!(
            s.read_u32(reg::ACTION_DEVICE_KEY),
            Err(status::INVALID_ADDRESS)
        );
    }

    #[test]
    fn stream_channel_registers_follow_the_stride() {
        let mut s = sample_state(2);
        let base1 = reg::STREAM_CHANNEL_BASE + reg::STREAM_CHANNEL_STRIDE;
        s.write_u32(base1 + reg::SC_DEST_ADDRESS, 0xC000_0202, 0)
            .unwrap();
        let e = s.write_u32(base1 + reg::SC_PORT, 50_000, 0).unwrap();
        assert_eq!(e, vec![Effect::ChannelChanged(1)]);
        assert_eq!(
            s.channels[1].destination(),
            Some("192.0.2.2:50000".parse().unwrap())
        );
        assert!(s.channels[0].destination().is_none());
        // A test packet at an allowed size fires; a size above 9000 is clamped and does not.
        let e = s
            .write_u32(
                base1 + reg::SC_PACKET_SIZE,
                SCPS_FIRE_TEST_PACKET | SCPS_DO_NOT_FRAGMENT | 8000,
                0,
            )
            .unwrap();
        assert!(e.contains(&Effect::FireTestPacket(1)));
        assert_eq!(
            s.read_u32(base1 + reg::SC_PACKET_SIZE),
            Ok(SCPS_DO_NOT_FRAGMENT | 8000)
        );
        let e = s
            .write_u32(
                base1 + reg::SC_PACKET_SIZE,
                SCPS_FIRE_TEST_PACKET | 16000,
                0,
            )
            .unwrap();
        assert!(!e.contains(&Effect::FireTestPacket(1)));
        assert_eq!(s.channels[1].packet_size, 9000);
    }

    #[test]
    fn width_and_height_accept_only_advertised_modes() {
        let mut s = sample_state(1);
        let b = feat::SOURCE_BASE;
        assert_eq!(
            s.write_u32(b + feat::WIDTH, 1000, 0),
            Err(status::INVALID_PARAMETER)
        );
        s.write_u32(b + feat::WIDTH, 1920, 0).unwrap();
        // The height follows to a valid one.
        assert_eq!(s.sources[0].height, 1080);
        assert_eq!(
            s.write_u32(b + feat::HEIGHT, 720, 0),
            Err(status::INVALID_PARAMETER)
        );
        // 30 fps is not offered at 1080p.
        let bits = 30.0f64.to_bits();
        s.write_u32(b + feat::FRAME_RATE, (bits >> 32) as u32, 0)
            .unwrap();
        assert_eq!(
            s.write_u32(b + feat::FRAME_RATE + 4, bits as u32, 0),
            Err(status::INVALID_PARAMETER)
        );
        let bits = 60.0f64.to_bits();
        let mut data = (bits >> 32).to_be_bytes()[4..].to_vec();
        data.extend_from_slice(&(bits as u32).to_be_bytes());
        let mut e = Vec::new();
        s.write_mem(b + feat::FRAME_RATE, &data, 0, &mut e).unwrap();
        assert_eq!(e, vec![Effect::ModeChanged(0)]);
        assert_eq!(s.sources[0].fps, 60.0);
        assert_eq!(
            s.read_u32(b + feat::PAYLOAD_SIZE),
            Ok(1920 * 1080 * 2 + 4096)
        );
    }

    #[test]
    fn the_throughput_limit_takes_each_value_of_its_range() {
        let mut s = sample_state(1);
        for (write, read) in [
            (2_500_000_000, 2_500_000_000),
            (u32::MAX, MAX_THROUGHPUT_BPS),
            (0, MIN_THROUGHPUT_BPS),
        ] {
            s.write_u32(feat::THROUGHPUT_LIMIT, write, 0).unwrap();
            assert_eq!(s.read_u32(feat::THROUGHPUT_LIMIT), Ok(read));
        }
    }

    #[test]
    fn the_mode_cannot_change_while_acquiring() {
        let mut s = sample_state(1);
        let b = feat::SOURCE_BASE;
        let e = s.write_u32(b + feat::ACQUISITION_START, 1, 0).unwrap();
        assert_eq!(e, vec![Effect::StartAcquisition(0)]);
        assert_eq!(
            s.write_u32(b + feat::WIDTH, 1920, 0),
            Err(status::ACCESS_DENIED)
        );
        // Exposure can change live.
        let bits = 2000.0f64.to_bits();
        s.write_u32(b + feat::EXPOSURE_TIME, (bits >> 32) as u32, 0)
            .unwrap();
        let e = s
            .write_u32(b + feat::EXPOSURE_TIME + 4, bits as u32, 0)
            .unwrap();
        assert_eq!(e, vec![Effect::ApplyControls(0)]);
        let e = s.release_control();
        assert!(e.contains(&Effect::StopAcquisition(0)));
        assert!(!s.sources[0].acquiring);
    }

    #[test]
    fn exposure_moves_to_the_nearest_step_of_the_camera() {
        let mut s = sample_state(1);
        // Windows cameras set exposure in powers of 2 seconds.
        s.sources[0].exposure_steps = vec![1_953.125, 3_906.25, 7_812.5];
        let b = feat::SOURCE_BASE;
        let bits = 5000.0f64.to_bits();
        s.write_u32(b + feat::EXPOSURE_TIME, (bits >> 32) as u32, 0)
            .unwrap();
        s.write_u32(b + feat::EXPOSURE_TIME + 4, bits as u32, 0)
            .unwrap();
        assert_eq!(s.sources[0].exposure_us, 3_906.25);
    }

    #[test]
    fn latch_and_reset_use_the_given_clock() {
        let mut s = sample_state(1);
        s.write_u32(
            reg::TIMESTAMP_CONTROL,
            TIMESTAMP_CONTROL_LATCH,
            5_000_000_123,
        )
        .unwrap();
        assert_eq!(s.read_u32(reg::TIMESTAMP_VALUE_HIGH), Ok(1));
        assert_eq!(
            s.read_u32(reg::TIMESTAMP_VALUE_LOW),
            Ok((5_000_000_123u64 & 0xFFFF_FFFF) as u32)
        );
        s.write_u32(
            reg::TIMESTAMP_CONTROL,
            TIMESTAMP_CONTROL_RESET,
            6_000_000_000,
        )
        .unwrap();
        s.write_u32(
            reg::TIMESTAMP_CONTROL,
            TIMESTAMP_CONTROL_LATCH,
            6_000_000_500,
        )
        .unwrap();
        assert_eq!(s.latched_timestamp, 500);
    }

    #[test]
    fn xml_memory_reads_back() {
        let mut s = sample_state(1);
        s.set_xml(b"<RegisterDescription/>".to_vec(), "bridge.xml");
        assert!(s.xml_url.starts_with("Local:bridge.xml;100000;16"));
        let url = s.read_mem(reg::XML_URL_0, 32).unwrap();
        assert!(url.starts_with(b"Local:bridge.xml;"));
        let xml = s.read_mem(feat::XML_ADDRESS, 24).unwrap();
        assert_eq!(&xml[..22], b"<RegisterDescription/>");
        assert_eq!(&xml[22..], &[0, 0]);
    }

    #[test]
    fn mode_list_text_reads_as_string() {
        let s = sample_state(1);
        assert_eq!(
            s.sources[0].mode_list_text(),
            "1920x1080@120,60;1280x720@120,60,30"
        );
        let words = s.read_mem(feat::SOURCE_BASE + feat::MODE_LIST, 16).unwrap();
        assert_eq!(&words, b"1920x1080@120,60");
    }
}
