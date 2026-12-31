//! The feature table of the device: each GenICam feature in one place, with its register, its
//! access, its limits, its tip and its category. [`super::xml`] writes the XML from it. A test
//! compares it with the registers of [`super::regs`].

use super::consts::*;
use super::regs::*;
use super::xml::pfnc;
use crate::encode::{MAX_ENCODER_BITRATE_BPS, MAX_GOP, MAX_QP, MIN_ENCODER_BITRATE_BPS};
use crate::frame::PayloadKind;

/// The selector that moves the address of a register.
#[derive(Clone, Copy)]
pub enum Index {
    None,
    Source,
    Channel,
    Chunk,
    AnalogInput,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Ro,
    Rw,
    Wo,
}

/// The register of a feature. The default is a read-write register of 4 bytes that can change at
/// any time.
#[derive(Clone)]
pub struct Reg {
    /// The name of the node. `None`: the name of the feature and "Reg".
    pub name: Option<&'static str>,
    pub addr: u32,
    pub index: Index,
    pub len: u32,
    pub access: Access,
    /// The value cannot change, so a client can keep it.
    pub fixed: bool,
    pub signed: bool,
    /// The first and the last bit, when the feature is a part of the register.
    pub bits: Option<(u32, u32)>,
}

impl Reg {
    fn at(addr: u32, index: Index) -> Self {
        Self {
            name: None,
            addr,
            index,
            len: 4,
            access: Access::Rw,
            fixed: false,
            signed: false,
            bits: None,
        }
    }

    fn named(self, name: &'static str) -> Self {
        let name = Some(name);
        Self { name, ..self }
    }

    fn len(self, len: u32) -> Self {
        Self { len, ..self }
    }

    fn ro(self) -> Self {
        let access = Access::Ro;
        Self { access, ..self }
    }

    fn wo(self) -> Self {
        let access = Access::Wo;
        Self { access, ..self }
    }

    fn fixed(self) -> Self {
        let fixed = true;
        Self { fixed, ..self }
    }

    fn signed(self) -> Self {
        let signed = true;
        Self { signed, ..self }
    }

    fn bits(self, first: u32, last: u32) -> Self {
        let bits = Some((first, last));
        Self { bits, ..self }
    }
}

/// A register of the whole device.
fn device(addr: u32) -> Reg {
    Reg::at(addr, Index::None)
}

/// A register of the selected source.
fn source(off: u32) -> Reg {
    Reg::at(feat::SOURCE_BASE + off, Index::Source)
}

/// A register of the selected stream channel.
fn channel(off: u32) -> Reg {
    Reg::at(reg::STREAM_CHANNEL_BASE + off, Index::Channel)
}

/// The names and values of an enumeration.
pub type Entries = Vec<(String, u64)>;

fn entries(e: &[(&str, u64)]) -> Entries {
    e.iter().map(|(n, v)| (n.to_string(), *v)).collect()
}

pub enum Kind {
    Text(Reg),
    Integer(Reg),
    /// An f64 of 8 bytes.
    Float(Reg),
    Boolean(Reg),
    Enumeration(Reg, Entries),
    /// The value starts the command.
    Command(Reg, u32),
    /// An f64 register that only gives a limit of the feature before it.
    Limit(Reg),
    /// A value of the client, not of the device: it moves the address of other registers.
    Selector(Entries),
    /// A selector with the numbers from 0 to this one.
    NumberSelector(u32),
    Constant(u64),
    /// A part of the chunk with this id: its port, its first byte and its length.
    ChunkInteger(&'static str, u32, u32, u32),
    ChunkFloat(&'static str, u32),
}

pub struct Feature {
    pub category: &'static str,
    pub name: &'static str,
    pub tip: &'static str,
    pub kind: Kind,
    /// A number, or the name of the register that has it.
    pub min: Option<String>,
    pub max: Option<String>,
    pub unit: Option<&'static str>,
}

impl Feature {
    fn range(&mut self, min: impl ToString, max: impl ToString) -> &mut Self {
        self.min = Some(min.to_string());
        self.max = Some(max.to_string());
        self
    }

    fn unit(&mut self, unit: &'static str) -> &mut Self {
        self.unit = Some(unit);
        self
    }

    /// The register of the feature, if it has one.
    pub fn reg(&self) -> Option<&Reg> {
        match &self.kind {
            Kind::Text(r)
            | Kind::Integer(r)
            | Kind::Float(r)
            | Kind::Boolean(r)
            | Kind::Enumeration(r, _)
            | Kind::Command(r, _)
            | Kind::Limit(r) => Some(r),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Table {
    /// The name and the tip of each category, in the order of the XML.
    pub categories: Vec<(&'static str, &'static str)>,
    /// The features, in the order of their category.
    pub features: Vec<Feature>,
}

impl Table {
    /// Starts a category. The features that follow are in it.
    fn category(&mut self, name: &'static str, tip: &'static str) {
        self.categories.push((name, tip));
    }

    fn add(&mut self, name: &'static str, tip: &'static str, kind: Kind) -> &mut Feature {
        self.features.push(Feature {
            category: self.categories.last().expect("a category").0,
            name,
            tip,
            kind,
            min: None,
            max: None,
            unit: None,
        });
        self.features.last_mut().unwrap()
    }
}

/// The features of the device as it is now.
#[rustfmt::skip]
pub fn table(state: &DeviceState) -> Table {
    use Kind::*;
    let last = state.n_channels().max(1) as u32 - 1;
    let has_h264 = state.sources.iter().any(|s| s.payload == PayloadKind::H264);
    let mut t = Table::default();

    t.category("DeviceControl", "Device identity, time and throughput.");
    let text = |addr, len| Text(device(addr).len(len).ro().fixed());
    t.add("DeviceVendorName", "The maker of the device.", text(reg::MANUFACTURER_NAME, 32));
    t.add("DeviceModelName", "The model of the device.", text(reg::MODEL_NAME, 32));
    t.add("DeviceVersion", "The version of the device.", text(reg::DEVICE_VERSION, 32));
    t.add("DeviceManufacturerInfo", "More information from the maker.", text(reg::MANUFACTURER_INFO, 48));
    t.add("DeviceSerialNumber", "The serial number of the device.", text(reg::SERIAL_NUMBER, 16));
    t.add("DeviceUserID", "A name that the user sets.", Text(device(reg::USER_DEFINED_NAME).len(16)));
    t.add("DeviceFirmwareVersion", "The version of the bridge software.", text(feat::FIRMWARE_VERSION, feat::FIRMWARE_VERSION_LEN));
    t.add("BridgeConfigProblems", "What the bridge could not use in its config file. It is empty when there is no problem.",
        text(feat::CONFIG_PROBLEMS, feat::CONFIG_PROBLEMS_LEN));
    t.add("DeviceLinkThroughputLimitMode", "Whether the throughput limit applies.",
        Enumeration(device(feat::THROUGHPUT_LIMIT_MODE), entries(&[("Off", 0), ("On", 1)])));
    t.add("DeviceLinkThroughputLimit", "The bandwidth that all streams share, in bits per second.", Integer(device(feat::THROUGHPUT_LIMIT)))
        .range(MIN_THROUGHPUT_BPS, MAX_THROUGHPUT_BPS).unit("bps");
    t.add("BridgeThroughputSplitByNeed", "1: the bridge splits DeviceLinkThroughputLimit by the rate that each stream needs. A bridge without this feature gives each stream an equal part.", Constant(1));
    // The SFNC and the GEV names of the device time use the same registers.
    let control = device(reg::TIMESTAMP_CONTROL).wo().named("TimestampControlReg");
    let latched = device(reg::TIMESTAMP_VALUE_HIGH).len(8).ro().named("TimestampValueReg");
    if state.sensors.has_temperature() {
        t.add("DeviceTemperature", "The temperature of the main chip of the device.", Float(device(feat::TEMPERATURE).len(8).ro())).unit("C");
    }
    t.add("TimestampLatch", "Latches the device time into TimestampLatchValue.", Command(control.clone(), TIMESTAMP_CONTROL_LATCH));
    t.add("TimestampReset", "Sets the device time to zero.", Command(control.clone(), TIMESTAMP_CONTROL_RESET));
    t.add("TimestampLatchValue", "The latched device time, in ticks.", Integer(latched.clone()));

    let inputs = state.sensors.analog_inputs() as u32;
    if inputs > 0 {
        t.category("BridgeAnalogInputs", "The analogue inputs of the board.");
        t.add("BridgeAnalogInputSelector", "The analogue input that BridgeAnalogInputVoltage reads.", NumberSelector(inputs - 1));
        t.add("BridgeAnalogInputVoltage", "The voltage at the selected analogue input. An input with no wire has no useful value.",
            Float(Reg::at(feat::ANALOG_INPUT_BASE, Index::AnalogInput).len(8).ro())).unit("V");
    }

    t.category("SourceControl", "The camera that the per-source features address.");
    t.add("SourceSelector", "The camera that the per-source features address. Source i streams on channel i.",
        Selector((0..=last).map(|i| (format!("Source{i}"), i as u64)).collect()));
    t.add("SourceCount", "The number of cameras.", Constant(last as u64 + 1));
    t.add("BridgeCameraStatus", "The state of the camera of the selected source.",
        Enumeration(source(feat::CAMERA_STATUS).ro(), entries(&[("Absent", 0), ("Ready", 1), ("Streaming", 2), ("WrongModel", 3), ("Error", 4), ("ConfigError", 5)])));

    t.category("ImageFormatControl", "The video mode of the selected source.");
    let modes = || state.sources.iter().flat_map(|s| &s.modes);
    t.add("Width", "The image width. Only the advertised modes are accepted.", Integer(source(feat::WIDTH)))
        .range(modes().map(|m| m.width).min().unwrap_or(1), "WidthMaxReg");
    t.add("Height", "The image height. Only the advertised modes are accepted.", Integer(source(feat::HEIGHT)))
        .range(modes().map(|m| m.height).min().unwrap_or(1), "HeightMaxReg");
    t.add("WidthMax", "The largest width of the camera.", Integer(source(feat::WIDTH_MAX).ro()));
    t.add("HeightMax", "The largest height of the camera.", Integer(source(feat::HEIGHT_MAX).ro()));
    let mut formats: Vec<u32> = state.sources.iter().map(|s| s.pixel_format).collect();
    formats.sort();
    formats.dedup();
    t.add("PixelFormat", "The colour format of the decoded JPEG. The bridge does not decode.",
        Enumeration(source(feat::PIXEL_FORMAT).ro(), formats.iter().map(|f| (pfnc::name(*f).to_string(), *f as u64)).collect()));
    let mut payloads = vec![("JPEG", compression_value(PayloadKind::Jpeg) as u64)];
    if has_h264 {
        payloads.push(("H264", compression_value(PayloadKind::H264) as u64));
    }
    t.add("ImageCompressionMode", "The compression of the payload: JPEG from a UVC camera, H264 from a CSI camera or a Y8 replay.",
        Enumeration(source(feat::COMPRESSION_MODE).ro().fixed(), entries(&payloads)));
    t.add("BridgeVideoMode", "Width, height and frame rate in one step. A mode the camera does not offer is rejected.",
        Enumeration(source(feat::VIDEO_MODE), state.mode_list.iter().enumerate().map(|(i, m)| (m.name(), i as u64)).collect()));
    t.add("BridgeModeList", "The modes of the camera, as WxH@fps,fps;WxH@fps.", Text(source(feat::MODE_LIST).len(feat::MODE_LIST_LEN).ro()));

    t.category("AcquisitionControl", "Acquisition, exposure and gain of the selected source.");
    t.add("AcquisitionMode", "Only continuous acquisition.", Enumeration(source(feat::ACQUISITION_MODE), entries(&[("Continuous", 0)])));
    t.add("AcquisitionStart", "Starts the stream of the selected source.", Command(source(feat::ACQUISITION_START).wo(), 1));
    t.add("AcquisitionStop", "Stops the stream of the selected source.", Command(source(feat::ACQUISITION_STOP).wo(), 1));
    t.add("AcquisitionFrameRate", "The frame rate. Only the advertised rates of the current size are accepted.", Float(source(feat::FRAME_RATE).len(8)))
        .range("1.0", "1000.0").unit("Hz");
    t.add("ExposureAuto", "Automatic exposure. Off by default.", Enumeration(source(feat::EXPOSURE_AUTO), entries(&[("Off", 0), ("Continuous", 2)])));
    t.add("ExposureTime", "The exposure time in microseconds.", Float(source(feat::EXPOSURE_TIME).len(8)))
        .range("ExposureTimeMinReg", "ExposureTimeMaxReg").unit("us");
    t.add("ExposureTimeMin", "", Limit(source(feat::EXPOSURE_MIN).len(8).ro()));
    t.add("ExposureTimeMax", "", Limit(source(feat::EXPOSURE_MAX).len(8).ro()));
    t.add("Gain", "The gain, in the units of the camera.", Float(source(feat::GAIN).len(8))).range("GainMinReg", "GainMaxReg");
    t.add("GainMin", "", Limit(source(feat::GAIN_MIN).len(8).ro()));
    t.add("GainMax", "", Limit(source(feat::GAIN_MAX).len(8).ro()));
    t.add("PayloadSize", "The largest payload of one block, in bytes.", Integer(source(feat::PAYLOAD_SIZE).ro())).unit("B");

    t.category("TransportLayerControl", "GigE Vision transport features.");
    t.add("GevStreamChannelCount", "The number of stream channels, one for each camera.", Integer(device(reg::NUM_STREAM_CHANNELS).ro().fixed()));
    t.add("GevStreamChannelSelector", "The stream channel that the GevSC features address.", NumberSelector(last));
    t.add("GevSCPHostPort", "The UDP port of the receiver of the stream.", Integer(channel(reg::SC_PORT).bits(31, 16)));
    t.add("GevSCDA", "The IPv4 address of the receiver of the stream.", Integer(channel(reg::SC_DEST_ADDRESS)));
    t.add("GevSCSP", "The UDP source port of the stream.", Integer(channel(reg::SC_SOURCE_PORT).ro()));
    t.add("GevSCPSPacketSize", "The stream packet size in bytes, with the IP and UDP headers.", Integer(channel(reg::SC_PACKET_SIZE).bits(31, 16)))
        .range(MIN_PACKET_SIZE, MAX_PACKET_SIZE).unit("B");
    t.add("GevSCPSFireTestPacket", "Sends one test packet of the packet size.", Boolean(channel(reg::SC_PACKET_SIZE).bits(0, 0)));
    t.add("GevSCPSDoNotFragment", "Sets the do-not-fragment bit on stream packets.", Boolean(channel(reg::SC_PACKET_SIZE).bits(1, 1)));
    t.add("GevSCPD", "An extra gap between stream packets, in timestamp ticks.", Integer(channel(reg::SC_PACKET_DELAY)));
    t.add("GevHeartbeatTimeout", "The heartbeat timeout in milliseconds.", Integer(device(reg::HEARTBEAT_TIMEOUT)))
        .range(MIN_HEARTBEAT_MS, MAX_HEARTBEAT_MS).unit("ms");
    t.add("GevTimestampTickFrequency", "The tick frequency of the device clock, in Hz.", Integer(device(reg::TICK_FREQUENCY_HIGH).len(8).ro().fixed())).unit("Hz");
    t.add("GevTimestampControlLatch", "Latches the device time into GevTimestampValue.", Command(control.clone(), TIMESTAMP_CONTROL_LATCH));
    t.add("GevTimestampControlReset", "Sets the device time to zero.", Command(control, TIMESTAMP_CONTROL_RESET));
    t.add("GevTimestampValue", "The latched device time, in ticks.", Integer(latched));

    t.category("ChunkDataControl", "Chunk data in each block.");
    t.add("ChunkModeActive", "Adds chunk data to each block.", Boolean(device(feat::CHUNK_MODE_ACTIVE)));
    t.add("ChunkSelector", "The chunk that ChunkEnable addresses.", Selector(entries(&[
        ("Timestamp", chunk::SEL_TIMESTAMP as u64),
        ("ExposureTime", chunk::SEL_EXPOSURE_TIME as u64),
        ("Gain", chunk::SEL_GAIN as u64),
        ("BridgeTimestampSource", chunk::SEL_TIMESTAMP_SOURCE as u64),
        ("BridgeUvcDebug", chunk::SEL_UVC_DEBUG as u64),
    ])));
    t.add("ChunkEnable", "Adds the selected chunk to each block.", Boolean(Reg::at(feat::CHUNK_ENABLE_BASE, Index::Chunk)));
    t.add("ChunkTimestamp", "Start of exposure, in device ticks. The leader has the same value.",
        ChunkInteger("ChunkTimestampPort", chunk::ID_TIMESTAMP, 0, 8));
    t.add("ChunkExposureTime", "The exposure of the frame in microseconds. Under auto exposure, the last commanded value.",
        ChunkFloat("ChunkExposureTimePort", chunk::ID_EXPOSURE_TIME));
    t.add("ChunkGain", "The gain of the frame.", ChunkFloat("ChunkGainPort", chunk::ID_GAIN));
    t.add("ChunkBridgeTimestampSource", "0 = recovered from the camera clock, 1 = first-packet fallback, 2 = auto exposure, 3 = CSI frame start.",
        ChunkInteger("ChunkBridgeTimestampSourcePort", chunk::ID_TIMESTAMP_SOURCE, 0, 4));
    t.add("ChunkBridgeUvcPts", "The raw UVC PTS of the frame.", ChunkInteger("ChunkBridgeUvcDebugPort", chunk::ID_UVC_DEBUG, 0, 4));
    t.add("ChunkBridgeUvcScrStc", "The raw UVC SCR source time clock of the frame.", ChunkInteger("ChunkBridgeUvcDebugPort", chunk::ID_UVC_DEBUG, 4, 4));
    t.add("ChunkBridgeUvcScrSof", "The raw UVC SCR frame counter of the frame.", ChunkInteger("ChunkBridgeUvcDebugPort", chunk::ID_UVC_DEBUG, 8, 4));

    t.category("BridgeStatistics", "Counters of the selected source.");
    let counter = |off| Integer(source(off).len(8).ro());
    t.add("BridgeFramesCaptured", "Frames that the camera sent to the bridge.", counter(feat::FRAMES_CAPTURED));
    t.add("BridgeFramesSent", "Frames that the bridge sent on the network.", counter(feat::FRAMES_SENT));
    t.add("BridgeFramesDropped", "Frames that the bridge dropped from a full send queue.", counter(feat::FRAMES_DROPPED));
    t.add("BridgeTimestampFallbacks", "Frames with a fallback timestamp.", counter(feat::TIMESTAMP_FALLBACKS));
    t.add("BridgeMeasuredBitrate", "The send bitrate of the stream, in bits per second.", counter(feat::MEASURED_BITRATE));
    t.add("BridgeAcquisitionActive", "Whether the selected source acquires.", Boolean(source(feat::ACQUISITION_STATUS).ro()));

    // An encoding source (spec `phase2-csi.md`, section 6) has the encoder features.
    if has_h264 {
        t.category("BridgeEncoderControl", "The H.264 encoder of the selected source. Change it only while the source does not acquire.");
        t.add("BridgeEncoderGopLength", "Frames from one IDR frame to the next. 1 makes each frame an IDR frame.", Integer(source(feat::ENCODER_GOP))).range(1, MAX_GOP);
        t.add("BridgeEncoderQpMin", "The lowest QP of the rate control.", Integer(source(feat::ENCODER_QP_MIN))).range(1, MAX_QP);
        t.add("BridgeEncoderQpMax", "The highest QP of the rate control.", Integer(source(feat::ENCODER_QP_MAX))).range(1, MAX_QP);
        t.add("BridgeEncoderMaxBitrate", "The highest bitrate of the encoder.", Integer(source(feat::ENCODER_MAX_BITRATE)))
            .range(MIN_ENCODER_BITRATE_BPS, MAX_ENCODER_BITRATE_BPS).unit("bps");
    }

    // The names of the SFNC. All values are those of the last PtpDataSetLatch.
    if state.ptp.clock_id.is_some() {
        t.category("PtpControl", "The Precision Time Protocol, IEEE 1588.");
        t.add("PtpEnable", "Turns PTP on. It cannot change while a source acquires.", Boolean(device(feat::PTP_ENABLE)));
        t.add("PtpDataSetLatch", "Latches the PTP values.", Command(device(feat::PTP_DATA_SET_LATCH).wo(), 1));
        t.add("PtpStatus", "The latched state of the PTP port.", Enumeration(device(feat::PTP_STATUS).ro(), entries(&[
            ("Initializing", 1), ("Faulty", 2), ("Disabled", 3), ("Listening", 4), ("PreMaster", 5),
            ("Master", 6), ("Passive", 7), ("Uncalibrated", 8), ("Slave", 9),
        ])));
        t.add("PtpServoStatus", "Locked: the device time follows the PTP time.",
            Enumeration(device(feat::PTP_SERVO_STATUS).ro(), entries(&[("Unknown", 0), ("Locked", 1)])));
        t.add("PtpOffsetFromMaster", "The latched offset from the PTP master.", Integer(device(feat::PTP_OFFSET).len(8).ro().signed())).unit("ns");
        t.add("PtpClockID", "The PTP clock identity of this device.", Integer(device(feat::PTP_CLOCK_ID).len(8).ro()));
        t.add("PtpGrandmasterClockID", "The latched clock identity of the PTP grandmaster.", Integer(device(feat::PTP_GRANDMASTER_ID).len(8).ro()));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gev::regs::tests::sample_state;

    #[test]
    fn the_registers_have_the_access_and_the_limits_of_the_table() {
        let mut st = sample_state(2);
        st.sources[0].payload = PayloadKind::H264;
        // QP min can take its whole range only when QP max is at its limit.
        st.sources[0].encoder.qp_max = MAX_QP;
        st.ptp.clock_id = Some(1);
        let sys = crate::sensors::tests::aura_sys();
        st.sensors = crate::sensors::BoardSensors::find(sys.path());
        for f in table(&st).features {
            let Some(r) = f.reg() else { continue };
            let last = r.addr + r.len - 4;
            for addr in [r.addr, last] {
                assert!(
                    r.access == Access::Wo || st.read_u32(addr).is_ok(),
                    "{}",
                    f.name
                );
                let write = st.write_u32(addr, 0, 0);
                let refused = write == Err(status::WRITE_PROTECT);
                assert_eq!(refused, r.access == Access::Ro, "{}: {write:?}", f.name);
                assert_ne!(write, Err(status::INVALID_ADDRESS), "{}", f.name);
            }
            // A value outside the limits is refused, or it moves to the limit.
            let limits = (f.min.as_deref(), f.max.as_deref());
            let (Some(min), Some(max)) = limits else {
                continue;
            };
            let (Ok(min), Ok(max)) = (min.parse::<u32>(), max.parse::<u32>()) else {
                continue;
            };
            for (value, limit) in [(min, min), (max, max), (min - 1, min), (max + 1, max)] {
                let write = st.write_u32(r.addr, value, 0);
                let now = st.read_u32(r.addr).unwrap();
                let in_range = value == limit;
                assert!(
                    now == limit || (!in_range && write == Err(status::INVALID_PARAMETER)),
                    "{} = {value}: {write:?}, reads {now}",
                    f.name
                );
            }
        }
    }
}
