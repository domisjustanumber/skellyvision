//! The state of the device under the GVCP mutex, and the reads and writes of its registers.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use super::map::*;
use super::source::{ModeEntry, SourceRegs, device_mode_list};
use crate::encode::{ENCODER_BUDGET_PX_PER_S, EncoderSettings};
use crate::frame::{CameraStatus, PayloadKind, SourceStats};
use crate::gev::consts::*;
use crate::gev::pacing::split_limit;
use crate::ptp::{DeviceClock, PtpReport, PtpState};
use crate::sensors::{BoardSensors, MAX_ANALOG_INPUTS};

/// What the device tells the rest of the bridge after a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    StartAcquisition(usize),
    StopAcquisition(usize),
    /// Exposure, gain or exposure auto changed.
    ApplyControls(usize),
    FireTestPacket(usize),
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
    pub sensors: BoardSensors,
    /// What the bridge could not use in the config file.
    pub config_problems: String,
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
            sensors: BoardSensors::default(),
            config_problems: String::new(),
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
        let strings: [(u32, u32, &str); 9] = [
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
            (
                feat::CONFIG_PROBLEMS,
                feat::CONFIG_PROBLEMS_LEN,
                &self.config_problems,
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
            a if a & !7 == feat::TEMPERATURE && self.sensors.has_temperature() => {
                sensor_word(self.sensors.temperature_c(), a)?
            }
            a if (feat::ANALOG_INPUT_BASE
                ..feat::ANALOG_INPUT_BASE
                    + MAX_ANALOG_INPUTS as u32 * feat::ANALOG_INPUT_STRIDE)
                .contains(&a) =>
            {
                let input = ((a - feat::ANALOG_INPUT_BASE) / feat::ANALOG_INPUT_STRIDE) as usize;
                if input >= self.sensors.analog_inputs() {
                    return Err(status::INVALID_ADDRESS);
                }
                sensor_word(self.sensors.analog_input_v(input), a)?
            }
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
                let status = self.camera_status[src].load(Ordering::Relaxed);
                self.sources[src].read(off, &self.stats[src], status, &self.mode_list)?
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

    /// Writes one 32-bit register. A known read-only register answers WRITE_PROTECT, an unknown
    /// one INVALID_ADDRESS.
    pub fn write_u32(&mut self, addr: u32, v: u32, monotonic_ns: u64) -> RegResult<Vec<Effect>> {
        match self.write_known(addr, v, monotonic_ns) {
            Err(status::INVALID_ADDRESS) if self.read_u32(addr).is_ok() => {
                Err(status::WRITE_PROTECT)
            }
            r => r,
        }
    }

    fn write_known(&mut self, addr: u32, v: u32, monotonic_ns: u64) -> RegResult<Vec<Effect>> {
        let n = self.n_channels() as u32;
        if (reg::USER_DEFINED_NAME..reg::USER_DEFINED_NAME + 16).contains(&addr) {
            self.write_string(addr, &v.to_be_bytes())?;
            return Ok(Vec::new());
        }
        match addr {
            reg::HEARTBEAT_TIMEOUT => {
                self.heartbeat_timeout_ms = v.clamp(MIN_HEARTBEAT_MS, MAX_HEARTBEAT_MS);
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
                Ok(vec![])
            }
            feat::THROUGHPUT_LIMIT_MODE => {
                self.throughput_limit_on = v != 0;
                Ok(vec![])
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
                let before = self.sources[src].clone();
                let effects = self.sources[src].write(src, off, v, &self.mode_list)?;
                // A write of the size alone can go over the budget: the rate comes after it.
                let starts = effects.contains(&Effect::StartAcquisition(src));
                let new_rate = off == feat::VIDEO_MODE || off == feat::FRAME_RATE + 4;
                if (starts || new_rate) && self.is_over_encoder_budget(src) {
                    self.sources[src] = before;
                    return Err(if starts {
                        status::ACCESS_DENIED
                    } else {
                        status::INVALID_PARAMETER
                    });
                }
                Ok(effects)
            }
            _ => Err(status::INVALID_ADDRESS),
        }
    }

    fn write_channel(&mut self, ch: usize, off: u32, v: u32) -> RegResult<Vec<Effect>> {
        let c = &mut self.channels[ch];
        match off {
            reg::SC_PORT => {
                c.host_port = (v & 0xFFFF) as u16;
                Ok(vec![])
            }
            reg::SC_PACKET_SIZE => {
                let size = (v & SCPS_SIZE_MASK).clamp(MIN_PACKET_SIZE, MAX_PACKET_SIZE);
                c.packet_size = size;
                c.do_not_fragment = v & SCPS_DO_NOT_FRAGMENT != 0;
                let mut e = vec![];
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
                Ok(vec![])
            }
            reg::SC_DEST_ADDRESS => {
                c.dest = Ipv4Addr::from(v);
                Ok(vec![])
            }
            reg::SC_CONFIGURATION => Ok(vec![]),
            reg::SC_SOURCE_PORT | reg::SC_CAPABILITY => Err(status::WRITE_PROTECT),
            _ => Err(status::INVALID_ADDRESS),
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
        for c in &mut self.channels {
            c.host_port = 0;
        }
        e
    }

    /// Takes the send rate for one frame of a source, in bytes per second. `need` is the rate that
    /// its frames need. The source holds the rate until [`Self::release_rate`].
    ///
    /// `None`: the other streams still use the part of this one, with the frames that they started
    /// before the need or the limit changed. The caller tries again.
    pub fn take_rate(&mut self, source: usize, need: u64) -> Option<u64> {
        self.sources[source].need_bytes_per_s = need;
        let rate = if self.throughput_limit_on {
            let limit = self.throughput_limit_bps as u64 / 8;
            // A receiver can start a channel whose camera is absent. That channel sends nothing.
            let needs: Vec<u64> = (0..self.sources.len())
                .map(|i| {
                    let s = &self.sources[i];
                    let sends = i == source || (s.acquiring && !self.is_silent(i));
                    if sends { s.need_bytes_per_s } else { 0 }
                })
                .collect();
            let part = split_limit(&needs, limit)[source];
            let others = self.sources.iter().enumerate();
            let used: u64 = others
                .filter(|(i, _)| *i != source)
                .map(|(_, s)| s.sending_bytes_per_s)
                .sum();
            let free = limit.saturating_sub(used);
            // At less than half of its part, a frame takes longer than the wait.
            if free < part.div_ceil(2) {
                return None;
            }
            part.min(free)
        } else {
            need
        };
        self.sources[source].sending_bytes_per_s = rate;
        Some(rate)
    }

    /// Gives back the rate of [`Self::take_rate`], when the frame is sent.
    pub fn release_rate(&mut self, source: usize) {
        self.sources[source].sending_bytes_per_s = 0;
    }

    /// A receiver can start a channel whose camera is absent or off. That channel sends nothing.
    fn is_silent(&self, source: usize) -> bool {
        let status = self.camera_status[source].load(Ordering::Relaxed);
        status == CameraStatus::Absent as u32 || status == CameraStatus::ConfigError as u32
    }

    /// The settings for the encoder of a source, with its bitrate not above an equal part of the
    /// throughput limit (spec phase2-csi.md, section 4). An encoder keeps its settings while it
    /// runs, and a receiver starts the streams one after the other. So the needs are not known yet,
    /// and with equal parts for all present cameras the H.264 streams always fit.
    pub fn encoder_settings(&self, source: usize) -> EncoderSettings {
        let mut e = self.sources[source].encoder;
        if self.throughput_limit_on {
            let present = (0..self.sources.len())
                .filter(|i| !self.is_silent(*i))
                .count()
                .max(1);
            e.max_bitrate_bps = e
                .max_bitrate_bps
                .min(self.throughput_limit_bps as u64 / present as u64);
        }
        e
    }

    /// Whether this source and the encoding sources that acquire need more pixels in each second
    /// than the encoder takes (spec phase2-csi.md, section 8).
    fn is_over_encoder_budget(&self, source: usize) -> bool {
        if self.sources[source].payload != PayloadKind::H264 {
            return false;
        }
        let needed: f64 = self
            .sources
            .iter()
            .enumerate()
            .filter(|(i, s)| *i == source || (s.acquiring && s.payload == PayloadKind::H264))
            .map(|(_, s)| s.width as f64 * s.height as f64 * s.fps)
            .sum();
        let over = needed > ENCODER_BUDGET_PX_PER_S;
        if over {
            log::warn!(
                "source {source}: refused, because the H.264 streams would need {:.0} million pixels in each second, and the encoder takes {:.0} million",
                needed / 1e6,
                ENCODER_BUDGET_PX_PER_S / 1e6
            );
        }
        over
    }
}

/// The high or the low word of a sensor value, which is an f64. Each word comes from a new read of the
/// sensor. The high word has the first 20 bits of the number, so a change between the two reads moves the
/// value by less than one part in a million.
fn sensor_word(value: Option<f64>, addr: u32) -> RegResult<u32> {
    let bits = value.ok_or(status::ERROR)?.to_bits();
    Ok(if addr & 4 == 0 {
        (bits >> 32) as u32
    } else {
        bits as u32
    })
}

/// The 32-bit word at byte `off` of a string register of `size` bytes, zero-padded.
pub(super) fn string_word(s: &str, size: u32, off: u32) -> u32 {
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
    use crate::frame::VideoMode;

    #[test]
    fn the_sensor_registers_have_the_values_of_the_board() {
        let mut st = sample_state(1);
        let input = |i| feat::ANALOG_INPUT_BASE + i * feat::ANALOG_INPUT_STRIDE;
        for addr in [feat::TEMPERATURE, input(0)] {
            assert_eq!(st.read_u32(addr), Err(status::INVALID_ADDRESS));
        }
        let sys = crate::sensors::tests::aura_sys();
        st.sensors = BoardSensors::find(sys.path());
        let read = |st: &DeviceState, addr| {
            st.read_mem(addr, 8)
                .map(|b| f64::from_be_bytes(b.try_into().unwrap()))
        };
        assert_eq!(read(&st, feat::TEMPERATURE), Ok(50.27));
        assert_eq!(read(&st, input(1)), Ok(0.1));
        assert_eq!(read(&st, input(2)), Err(status::INVALID_ADDRESS));
        let write = st.write_u32(feat::TEMPERATURE, 0, 0);
        assert_eq!(write, Err(status::WRITE_PROTECT));
        // A sensor that stops is an error, not a wrong value.
        std::fs::remove_dir_all(sys.path().join("class")).unwrap();
        assert_eq!(read(&st, feat::TEMPERATURE), Err(status::ERROR));
    }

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
    fn a_rate_or_a_start_over_the_encoder_budget_is_refused() {
        let mut s = sample_state(3);
        let reg = |i: u32, off: u32| feat::SOURCE_BASE + i * feat::SOURCE_STRIDE + off;
        let rate = |s: &mut DeviceState, i: u32, fps: f64| {
            s.write_mem(reg(i, feat::FRAME_RATE), &fps.to_be_bytes(), 0, &mut vec![])
        };
        for i in [0, 1] {
            s.sources[i].payload = PayloadKind::H264;
            s.write_u32(reg(i as u32, feat::WIDTH), 1920, 0).unwrap();
        }
        // 1920x1080 at 120 fps is 249 million pixels in each second: one stream fits, two do not.
        assert!(s.write_u32(reg(0, feat::ACQUISITION_START), 1, 0).is_ok());
        assert_eq!(
            s.write_u32(reg(1, feat::ACQUISITION_START), 1, 0),
            Err(status::ACCESS_DENIED)
        );
        assert!(!s.sources[1].acquiring);
        assert_eq!(rate(&mut s, 1, 60.0), Err(status::INVALID_PARAMETER));
        assert_eq!(s.sources[1].fps, 120.0);
        // Smaller sizes and rates fit. A JPEG source never uses the encoder.
        s.write_u32(reg(0, feat::ACQUISITION_STOP), 1, 0).unwrap();
        rate(&mut s, 0, 60.0).unwrap();
        assert!(s.write_u32(reg(0, feat::ACQUISITION_START), 1, 0).is_ok());
        s.write_u32(reg(1, feat::WIDTH), 1280, 0).unwrap();
        rate(&mut s, 1, 30.0).unwrap();
        assert!(s.write_u32(reg(1, feat::ACQUISITION_START), 1, 0).is_ok());
        assert!(s.write_u32(reg(2, feat::ACQUISITION_START), 1, 0).is_ok());
    }

    #[test]
    fn the_encoder_bitrate_is_not_above_the_share_of_the_stream() {
        let mut s = sample_state(4);
        assert_eq!(s.encoder_settings(0).max_bitrate_bps, 200_000_000);
        s.write_u32(feat::THROUGHPUT_LIMIT, 400_000_000, 0).unwrap();
        // Also for the first stream that starts.
        s.sources[0].acquiring = true;
        assert_eq!(s.encoder_settings(0).max_bitrate_bps, 100_000_000);
        s.camera_status[3].store(CameraStatus::Absent as u32, Ordering::Relaxed);
        s.camera_status[2].store(CameraStatus::Absent as u32, Ordering::Relaxed);
        assert_eq!(s.encoder_settings(0).max_bitrate_bps, 200_000_000);
        s.sources[1].encoder.max_bitrate_bps = 50_000_000;
        assert_eq!(s.encoder_settings(1).max_bitrate_bps, 50_000_000);
    }

    #[test]
    fn a_channel_whose_camera_is_absent_or_off_takes_no_part_of_the_limit() {
        let mut s = sample_state(3);
        s.write_u32(feat::THROUGHPUT_LIMIT, 80_000_000, 0).unwrap(); // 10 MB/s
        for source in &mut s.sources {
            source.acquiring = true;
            source.need_bytes_per_s = 10_000_000;
        }
        s.camera_status[2].store(CameraStatus::Absent as u32, Ordering::Relaxed);
        assert_eq!(s.take_rate(0, 10_000_000), Some(5_000_000));
        s.camera_status[1].store(CameraStatus::ConfigError as u32, Ordering::Relaxed);
        assert_eq!(s.take_rate(0, 10_000_000), Some(10_000_000));
        // A source that does not acquire has no part.
        s.camera_status[1].store(CameraStatus::Ready as u32, Ordering::Relaxed);
        s.sources[1].acquiring = false;
        assert_eq!(s.take_rate(0, 10_000_000), Some(10_000_000));
        s.throughput_limit_on = false;
        assert_eq!(s.take_rate(0, 90_000_000), Some(90_000_000));
    }

    #[test]
    fn a_stream_that_starts_waits_for_the_frame_of_the_other_stream() {
        let start = |i: u32| feat::SOURCE_BASE + i * feat::SOURCE_STRIDE + feat::ACQUISITION_START;
        let mut s = sample_state(2);
        s.write_u32(feat::THROUGHPUT_LIMIT, 80_000_000, 0).unwrap(); // 10 MB/s
        s.write_u32(start(0), 1, 0).unwrap();
        assert_eq!(s.take_rate(0, 12_000_000), Some(10_000_000));
        s.sources[1].need_bytes_per_s = 9_000_000; // from an earlier acquisition
        s.write_u32(start(1), 1, 0).unwrap();
        // With no frame yet, the new stream takes nothing from the running one.
        s.release_rate(0);
        assert_eq!(s.take_rate(0, 12_000_000), Some(10_000_000));
        // The running stream still has a frame on its way with the full limit.
        assert_eq!(s.take_rate(1, 2_000_000), None);
        s.release_rate(0);
        // Both fit at 10/14 of their needs, which is more than 0.7.
        assert_eq!(s.take_rate(1, 2_000_000), Some(1_428_571));
        assert_eq!(s.take_rate(0, 12_000_000), Some(8_571_428));
    }

    #[test]
    fn the_streams_together_never_send_above_the_limit() {
        let mut s = sample_state(4);
        for source in &mut s.sources {
            source.acquiring = true;
        }
        // A simple random sequence of starts and ends of frames, with needs and limits that jump.
        let mut x = 1u64;
        let mut next = |n: u64| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> 33) % n
        };
        let (mut taken, mut refused) = (0, 0);
        for step in 0..100_000 {
            let i = next(4) as usize;
            if s.sources[i].sending_bytes_per_s > 0 {
                s.release_rate(i);
            } else {
                let limit = s.throughput_limit_bps as u64 / 8;
                match s.take_rate(i, 125_000 + next(60_000_000)) {
                    Some(rate) => {
                        assert!(rate > 0);
                        let sum: u64 = s.sources.iter().map(|s| s.sending_bytes_per_s).sum();
                        assert!(sum <= limit, "{sum} above {limit}");
                        taken += 1;
                    }
                    None => refused += 1,
                }
            }
            if step % 50 == 0 {
                s.throughput_limit_bps = 100_000_000 + next(800_000_000) as u32;
            }
        }
        assert!(taken > 10_000 && refused > 100, "{taken} {refused}");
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
        s.write_u32(base1 + reg::SC_PORT, 50_000, 0).unwrap();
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
        assert_eq!(e, vec![]);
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
    fn a_source_that_encodes_refuses_automatic_exposure() {
        let mut s = sample_state(2);
        s.sources[1].payload = PayloadKind::H264;
        let auto = |i: u32| feat::SOURCE_BASE + i * feat::SOURCE_STRIDE + feat::EXPOSURE_AUTO;
        assert!(s.write_u32(auto(0), 2, 0).is_ok());
        assert_eq!(s.write_u32(auto(1), 2, 0), Err(status::INVALID_PARAMETER));
        assert!(s.write_u32(auto(1), 0, 0).is_ok());
        assert_eq!(
            (s.sources[0].exposure_auto, s.sources[1].exposure_auto),
            (true, false)
        );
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
