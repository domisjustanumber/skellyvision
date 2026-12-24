//! Builds the GenICam XML of the device at start-up (spec section 7).
//!
//! The XML follows the GenApi schema 1.1 and the SFNC feature names. Per-source features use a
//! `pIndex` on `SourceSelector`, and stream channel features a `pIndex` on
//! `GevStreamChannelSelector`. Volatile registers are `NoCache`.

use std::fmt::Write as _;

use super::consts::*;
use super::regs::{
    DeviceState, MAX_THROUGHPUT_BPS, MIN_THROUGHPUT_BPS, chunk, compression_value, feat,
};
use crate::frame::PayloadKind;

/// PFNC pixel format values (verify per camera).
pub mod pfnc {
    pub const MONO8: u32 = 0x0108_0001;
    pub const YCBCR422_8: u32 = 0x0210_003B;

    pub fn name(v: u32) -> &'static str {
        match v {
            MONO8 => "Mono8",
            YCBCR422_8 => "YCbCr422_8",
            _ => "Unknown",
        }
    }

    pub fn from_name(s: &str) -> Option<u32> {
        match s {
            "Mono8" => Some(MONO8),
            "YCbCr422_8" => Some(YCBCR422_8),
            _ => None,
        }
    }
}

/// The file name in the XML URL.
pub const XML_FILE_NAME: &str = "gige_bridge.xml";

struct Doc {
    s: String,
}

/// The common parts of a register node.
#[derive(Clone, Copy)]
enum Index {
    None,
    Source,
    Channel,
    Chunk,
}

#[derive(Clone, Copy, PartialEq)]
enum Access {
    Ro,
    Rw,
    Wo,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Access::Ro => "RO",
            Access::Rw => "RW",
            Access::Wo => "WO",
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Doc {
    fn line(&mut self, l: &str) {
        self.s.push_str("  ");
        self.s.push_str(l);
        self.s.push('\n');
    }

    fn category(&mut self, name: &str, tip: &str, features: &[&str]) {
        self.line(&format!(
            "<Category Name=\"{name}\" NameSpace=\"Standard\">"
        ));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        for f in features {
            self.line(&format!("  <pFeature>{f}</pFeature>"));
        }
        self.line("</Category>");
    }

    fn index_lines(&mut self, index: Index) {
        match index {
            Index::None => {}
            Index::Source => self.line(&format!(
                "  <pIndex Offset=\"{}\">SourceSelectorValue</pIndex>",
                feat::SOURCE_STRIDE
            )),
            Index::Channel => self.line(&format!(
                "  <pIndex Offset=\"{}\">GevStreamChannelSelector</pIndex>",
                reg::STREAM_CHANNEL_STRIDE
            )),
            Index::Chunk => self.line("  <pIndex Offset=\"4\">ChunkSelectorValue</pIndex>"),
        }
    }

    /// An `IntReg`. Every register in this device is big-endian and unsigned.
    #[allow(clippy::too_many_arguments)]
    fn int_reg(
        &mut self,
        name: &str,
        addr: u32,
        index: Index,
        len: u32,
        access: Access,
        cache: bool,
    ) {
        self.int_reg_with_sign(name, addr, index, len, access, cache, "Unsigned");
    }

    #[allow(clippy::too_many_arguments)]
    fn int_reg_with_sign(
        &mut self,
        name: &str,
        addr: u32,
        index: Index,
        len: u32,
        access: Access,
        cache: bool,
        sign: &str,
    ) {
        self.line(&format!("<IntReg Name=\"{name}\">"));
        self.line("  <Visibility>Invisible</Visibility>");
        self.line(&format!("  <Address>0x{addr:X}</Address>"));
        self.index_lines(index);
        self.line(&format!("  <Length>{len}</Length>"));
        self.line(&format!("  <AccessMode>{}</AccessMode>", access.as_str()));
        self.line("  <pPort>Device</pPort>");
        if !cache {
            self.line("  <Cachable>NoCache</Cachable>");
        }
        self.line(&format!("  <Sign>{sign}</Sign>"));
        self.line("  <Endianess>BigEndian</Endianess>");
        self.line("</IntReg>");
    }

    fn float_reg(&mut self, name: &str, addr: u32, index: Index, access: Access) {
        self.line(&format!("<FloatReg Name=\"{name}\">"));
        self.line("  <Visibility>Invisible</Visibility>");
        self.line(&format!("  <Address>0x{addr:X}</Address>"));
        self.index_lines(index);
        self.line("  <Length>8</Length>");
        self.line(&format!("  <AccessMode>{}</AccessMode>", access.as_str()));
        self.line("  <pPort>Device</pPort>");
        self.line("  <Cachable>NoCache</Cachable>");
        self.line("  <Endianess>BigEndian</Endianess>");
        self.line("</FloatReg>");
    }

    #[allow(clippy::too_many_arguments)]
    fn masked_reg(
        &mut self,
        name: &str,
        addr: u32,
        index: Index,
        access: Access,
        lsb: u32,
        msb: u32,
    ) {
        self.line(&format!("<MaskedIntReg Name=\"{name}\">"));
        self.line("  <Visibility>Invisible</Visibility>");
        self.line(&format!("  <Address>0x{addr:X}</Address>"));
        self.index_lines(index);
        self.line("  <Length>4</Length>");
        self.line(&format!("  <AccessMode>{}</AccessMode>", access.as_str()));
        self.line("  <pPort>Device</pPort>");
        self.line("  <Cachable>NoCache</Cachable>");
        if lsb == msb {
            self.line(&format!("  <Bit>{lsb}</Bit>"));
        } else {
            self.line(&format!("  <LSB>{lsb}</LSB>"));
            self.line(&format!("  <MSB>{msb}</MSB>"));
        }
        self.line("  <Sign>Unsigned</Sign>");
        self.line("  <Endianess>BigEndian</Endianess>");
        self.line("</MaskedIntReg>");
    }

    fn string_reg(&mut self, name: &str, tip: &str, addr: u32, len: u32, access: Access) {
        self.line(&format!(
            "<StringReg Name=\"{name}\" NameSpace=\"Standard\">"
        ));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line(&format!("  <Address>0x{addr:X}</Address>"));
        self.line(&format!("  <Length>{len}</Length>"));
        self.line(&format!("  <AccessMode>{}</AccessMode>", access.as_str()));
        self.line("  <pPort>Device</pPort>");
        if access != Access::Ro {
            self.line("  <Cachable>NoCache</Cachable>");
        }
        self.line("</StringReg>");
    }

    /// An `Integer` that points at a register. `ns` is "Standard" or "Custom".
    #[allow(clippy::too_many_arguments)]
    fn integer(
        &mut self,
        name: &str,
        ns: &str,
        tip: &str,
        value: &str,
        min: Option<&str>,
        max: Option<&str>,
        unit: Option<&str>,
        ro: bool,
    ) {
        self.line(&format!("<Integer Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        if ro {
            self.line("  <ImposedAccessMode>RO</ImposedAccessMode>");
        }
        self.line(&format!("  <pValue>{value}</pValue>"));
        if let Some(m) = min {
            self.line(&bound("Min", m));
        }
        if let Some(m) = max {
            self.line(&bound("Max", m));
        }
        if let Some(u) = unit {
            self.line(&format!("  <Unit>{u}</Unit>"));
        }
        self.line("</Integer>");
    }

    /// An `Integer` with its own value (a selector).
    fn variable(&mut self, name: &str, ns: &str, tip: &str, max: u32, visible: bool) {
        self.line(&format!("<Integer Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        if !visible {
            self.line("  <Visibility>Invisible</Visibility>");
        }
        self.line("  <Value>0</Value>");
        self.line("  <Min>0</Min>");
        self.line(&format!("  <Max>{max}</Max>"));
        self.line("</Integer>");
    }

    fn constant(&mut self, name: &str, ns: &str, tip: &str, value: u64) {
        self.line(&format!("<Integer Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line("  <ImposedAccessMode>RO</ImposedAccessMode>");
        self.line(&format!("  <Value>{value}</Value>"));
        self.line("</Integer>");
    }

    #[allow(clippy::too_many_arguments)]
    fn float(
        &mut self,
        name: &str,
        ns: &str,
        tip: &str,
        value: &str,
        min: &str,
        max: &str,
        unit: Option<&str>,
    ) {
        self.line(&format!("<Float Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line(&format!("  <pValue>{value}</pValue>"));
        self.line(&bound("Min", min));
        self.line(&bound("Max", max));
        if let Some(u) = unit {
            self.line(&format!("  <Unit>{u}</Unit>"));
        }
        self.line("</Float>");
    }

    fn enumeration(
        &mut self,
        name: &str,
        ns: &str,
        tip: &str,
        entries: &[(&str, u64)],
        value: &str,
        ro: bool,
    ) {
        self.line(&format!("<Enumeration Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        if ro {
            self.line("  <ImposedAccessMode>RO</ImposedAccessMode>");
        }
        for (e, v) in entries {
            self.line(&format!("  <EnumEntry Name=\"{e}\">"));
            self.line(&format!("    <Value>{v}</Value>"));
            self.line("  </EnumEntry>");
        }
        self.line(&format!("  <pValue>{value}</pValue>"));
        self.line("</Enumeration>");
    }

    fn command(&mut self, name: &str, ns: &str, tip: &str, value: &str, command_value: u32) {
        self.line(&format!("<Command Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line(&format!("  <pValue>{value}</pValue>"));
        self.line(&format!("  <CommandValue>{command_value}</CommandValue>"));
        self.line("</Command>");
    }

    fn boolean(&mut self, name: &str, ns: &str, tip: &str, value: &str) {
        self.line(&format!("<Boolean Name=\"{name}\" NameSpace=\"{ns}\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line(&format!("  <pValue>{value}</pValue>"));
        self.line("  <OnValue>1</OnValue>");
        self.line("  <OffValue>0</OffValue>");
        self.line("</Boolean>");
    }

    fn chunk_port(&mut self, name: &str, id: u32) {
        self.line(&format!("<Port Name=\"{name}\">"));
        self.line("  <Visibility>Invisible</Visibility>");
        self.line(&format!("  <ChunkID>{id:08X}</ChunkID>"));
        self.line("</Port>");
    }

    fn chunk_int(&mut self, name: &str, tip: &str, port: &str, addr: u32, len: u32) {
        self.line(&format!("<IntReg Name=\"{name}\" NameSpace=\"Standard\">"));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line(&format!("  <Address>0x{addr:X}</Address>"));
        self.line(&format!("  <Length>{len}</Length>"));
        self.line("  <AccessMode>RO</AccessMode>");
        self.line(&format!("  <pPort>{port}</pPort>"));
        self.line("  <Cachable>NoCache</Cachable>");
        self.line("  <Sign>Unsigned</Sign>");
        self.line("  <Endianess>BigEndian</Endianess>");
        self.line("</IntReg>");
    }

    fn chunk_float(&mut self, name: &str, tip: &str, port: &str) {
        self.line(&format!(
            "<FloatReg Name=\"{name}\" NameSpace=\"Standard\">"
        ));
        self.line(&format!("  <ToolTip>{}</ToolTip>", esc(tip)));
        self.line("  <Address>0x0</Address>");
        self.line("  <Length>8</Length>");
        self.line("  <AccessMode>RO</AccessMode>");
        self.line(&format!("  <pPort>{port}</pPort>"));
        self.line("  <Cachable>NoCache</Cachable>");
        self.line("  <Endianess>BigEndian</Endianess>");
        self.line("</FloatReg>");
    }
}

fn bound(tag: &str, v: &str) -> String {
    if v.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        format!("  <p{tag}>{v}</p{tag}>")
    } else {
        format!("  <{tag}>{v}</{tag}>")
    }
}

/// Builds the XML for the device as it is now.
pub fn generate(state: &DeviceState) -> String {
    let n = state.n_channels().max(1) as u32;
    let id = &state.identity;
    let mut d = Doc { s: String::new() };
    let sb = feat::SOURCE_BASE;

    // An encoding source (spec `phase2-csi.md`, section 6) adds the H264 compression mode and
    // the encoder features.
    let has_h264 = state.sources.iter().any(|s| s.payload == PayloadKind::H264);

    // Root and categories.
    let mut root = vec![
        "DeviceControl",
        "SourceControl",
        "ImageFormatControl",
        "AcquisitionControl",
        "TransportLayerControl",
        "ChunkDataControl",
        "BridgeStatistics",
    ];
    if has_h264 {
        root.push("BridgeEncoderControl");
    }
    if state.ptp.clock_id.is_some() {
        root.push("PtpControl");
    }
    d.category("Root", "The features of the bridge.", &root);
    d.category(
        "DeviceControl",
        "Device identity, time and throughput.",
        &[
            "DeviceVendorName",
            "DeviceModelName",
            "DeviceVersion",
            "DeviceManufacturerInfo",
            "DeviceSerialNumber",
            "DeviceUserID",
            "DeviceFirmwareVersion",
            "DeviceLinkThroughputLimitMode",
            "DeviceLinkThroughputLimit",
            "TimestampLatch",
            "TimestampReset",
            "TimestampLatchValue",
        ],
    );
    d.category(
        "SourceControl",
        "The camera that the per-source features address.",
        &["SourceSelector", "SourceCount", "BridgeCameraStatus"],
    );
    d.category(
        "ImageFormatControl",
        "The video mode of the selected source.",
        &[
            "Width",
            "Height",
            "WidthMax",
            "HeightMax",
            "PixelFormat",
            "ImageCompressionMode",
            "BridgeVideoMode",
            "BridgeModeList",
        ],
    );
    d.category(
        "AcquisitionControl",
        "Acquisition, exposure and gain of the selected source.",
        &[
            "AcquisitionMode",
            "AcquisitionStart",
            "AcquisitionStop",
            "AcquisitionFrameRate",
            "ExposureAuto",
            "ExposureTime",
            "Gain",
            "PayloadSize",
        ],
    );
    d.category(
        "TransportLayerControl",
        "GigE Vision transport features.",
        &[
            "GevStreamChannelCount",
            "GevStreamChannelSelector",
            "GevSCPHostPort",
            "GevSCDA",
            "GevSCSP",
            "GevSCPSPacketSize",
            "GevSCPSFireTestPacket",
            "GevSCPSDoNotFragment",
            "GevSCPD",
            "GevHeartbeatTimeout",
            "GevTimestampTickFrequency",
            "GevTimestampControlLatch",
            "GevTimestampControlReset",
            "GevTimestampValue",
        ],
    );
    d.category(
        "ChunkDataControl",
        "Chunk data in each block.",
        &[
            "ChunkModeActive",
            "ChunkSelector",
            "ChunkEnable",
            "ChunkTimestamp",
            "ChunkExposureTime",
            "ChunkGain",
            "ChunkBridgeTimestampSource",
            "ChunkBridgeUvcPts",
            "ChunkBridgeUvcScrStc",
            "ChunkBridgeUvcScrSof",
        ],
    );
    d.category(
        "BridgeStatistics",
        "Counters of the selected source.",
        &[
            "BridgeFramesCaptured",
            "BridgeFramesSent",
            "BridgeFramesDropped",
            "BridgeTimestampFallbacks",
            "BridgeMeasuredBitrate",
            "BridgeAcquisitionActive",
        ],
    );

    // Device control.
    d.string_reg(
        "DeviceVendorName",
        "The maker of the device.",
        reg::MANUFACTURER_NAME,
        32,
        Access::Ro,
    );
    d.string_reg(
        "DeviceModelName",
        "The model of the device.",
        reg::MODEL_NAME,
        32,
        Access::Ro,
    );
    d.string_reg(
        "DeviceVersion",
        "The version of the device.",
        reg::DEVICE_VERSION,
        32,
        Access::Ro,
    );
    d.string_reg(
        "DeviceManufacturerInfo",
        "More information from the maker.",
        reg::MANUFACTURER_INFO,
        48,
        Access::Ro,
    );
    d.string_reg(
        "DeviceSerialNumber",
        "The serial number of the device.",
        reg::SERIAL_NUMBER,
        16,
        Access::Ro,
    );
    d.string_reg(
        "DeviceUserID",
        "A name that the user sets.",
        reg::USER_DEFINED_NAME,
        16,
        Access::Rw,
    );
    d.string_reg(
        "DeviceFirmwareVersion",
        "The version of the bridge software.",
        feat::FIRMWARE_VERSION,
        feat::FIRMWARE_VERSION_LEN,
        Access::Ro,
    );
    d.int_reg(
        "DeviceLinkThroughputLimitModeReg",
        feat::THROUGHPUT_LIMIT_MODE,
        Index::None,
        4,
        Access::Rw,
        false,
    );
    d.enumeration(
        "DeviceLinkThroughputLimitMode",
        "Standard",
        "Whether the throughput limit applies.",
        &[("Off", 0), ("On", 1)],
        "DeviceLinkThroughputLimitModeReg",
        false,
    );
    d.int_reg(
        "DeviceLinkThroughputLimitReg",
        feat::THROUGHPUT_LIMIT,
        Index::None,
        4,
        Access::Rw,
        false,
    );
    d.integer(
        "DeviceLinkThroughputLimit",
        "Standard",
        "The bandwidth that all streams share, in bits per second.",
        "DeviceLinkThroughputLimitReg",
        Some(&MIN_THROUGHPUT_BPS.to_string()),
        Some(&MAX_THROUGHPUT_BPS.to_string()),
        Some("bps"),
        false,
    );
    d.int_reg(
        "TimestampControlReg",
        reg::TIMESTAMP_CONTROL,
        Index::None,
        4,
        Access::Wo,
        false,
    );
    d.int_reg(
        "TimestampValueReg",
        reg::TIMESTAMP_VALUE_HIGH,
        Index::None,
        8,
        Access::Ro,
        false,
    );
    d.command(
        "TimestampLatch",
        "Standard",
        "Latches the device time into TimestampLatchValue.",
        "TimestampControlReg",
        TIMESTAMP_CONTROL_LATCH,
    );
    d.command(
        "TimestampReset",
        "Standard",
        "Sets the device time to zero.",
        "TimestampControlReg",
        TIMESTAMP_CONTROL_RESET,
    );
    d.integer(
        "TimestampLatchValue",
        "Standard",
        "The latched device time, in ticks.",
        "TimestampValueReg",
        None,
        None,
        None,
        true,
    );

    if state.ptp.clock_id.is_some() {
        ptp_features(&mut d);
    }

    // Source selection.
    let src_entries: Vec<(String, u64)> =
        (0..n).map(|i| (format!("Source{i}"), i as u64)).collect();
    let src_refs: Vec<(&str, u64)> = src_entries.iter().map(|(s, v)| (s.as_str(), *v)).collect();
    d.variable(
        "SourceSelectorValue",
        "Custom",
        "The value of SourceSelector.",
        n - 1,
        false,
    );
    d.enumeration(
        "SourceSelector",
        "Standard",
        "The camera that the per-source features address. Source i streams on channel i.",
        &src_refs,
        "SourceSelectorValue",
        false,
    );
    d.constant(
        "SourceCount",
        "Standard",
        "The number of cameras.",
        n as u64,
    );
    d.int_reg(
        "BridgeCameraStatusReg",
        sb + feat::CAMERA_STATUS,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.enumeration(
        "BridgeCameraStatus",
        "Custom",
        "The state of the camera of the selected source.",
        &[
            ("Absent", 0),
            ("Ready", 1),
            ("Streaming", 2),
            ("WrongModel", 3),
            ("Error", 4),
        ],
        "BridgeCameraStatusReg",
        true,
    );

    // Image format.
    let min_w = state
        .sources
        .iter()
        .flat_map(|s| s.modes.iter().map(|m| m.width))
        .min()
        .unwrap_or(1);
    let min_h = state
        .sources
        .iter()
        .flat_map(|s| s.modes.iter().map(|m| m.height))
        .min()
        .unwrap_or(1);
    d.int_reg(
        "WidthReg",
        sb + feat::WIDTH,
        Index::Source,
        4,
        Access::Rw,
        false,
    );
    d.int_reg(
        "WidthMaxReg",
        sb + feat::WIDTH_MAX,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.integer(
        "Width",
        "Standard",
        "The image width. Only the advertised modes are accepted.",
        "WidthReg",
        Some(&min_w.to_string()),
        Some("WidthMaxReg"),
        None,
        false,
    );
    d.integer(
        "WidthMax",
        "Standard",
        "The largest width of the camera.",
        "WidthMaxReg",
        None,
        None,
        None,
        true,
    );
    d.int_reg(
        "HeightReg",
        sb + feat::HEIGHT,
        Index::Source,
        4,
        Access::Rw,
        false,
    );
    d.int_reg(
        "HeightMaxReg",
        sb + feat::HEIGHT_MAX,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.integer(
        "Height",
        "Standard",
        "The image height. Only the advertised modes are accepted.",
        "HeightReg",
        Some(&min_h.to_string()),
        Some("HeightMaxReg"),
        None,
        false,
    );
    d.integer(
        "HeightMax",
        "Standard",
        "The largest height of the camera.",
        "HeightMaxReg",
        None,
        None,
        None,
        true,
    );
    let mut formats: Vec<u32> = state.sources.iter().map(|s| s.pixel_format).collect();
    formats.sort();
    formats.dedup();
    let fmt_entries: Vec<(&str, u64)> = formats
        .iter()
        .map(|f| (pfnc::name(*f), *f as u64))
        .collect();
    d.int_reg(
        "PixelFormatReg",
        sb + feat::PIXEL_FORMAT,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.enumeration(
        "PixelFormat",
        "Standard",
        "The colour format of the decoded JPEG. The bridge does not decode.",
        &fmt_entries,
        "PixelFormatReg",
        true,
    );
    d.int_reg(
        "ImageCompressionModeReg",
        sb + feat::COMPRESSION_MODE,
        Index::Source,
        4,
        Access::Ro,
        true,
    );
    let mut modes: Vec<(&str, u64)> = vec![("JPEG", compression_value(PayloadKind::Jpeg) as u64)];
    if has_h264 {
        modes.push(("H264", compression_value(PayloadKind::H264) as u64));
    }
    d.enumeration(
        "ImageCompressionMode",
        "Standard",
        "The compression of the payload: JPEG from a UVC camera, H264 from a CSI camera or a Y8 replay.",
        &modes,
        "ImageCompressionModeReg",
        true,
    );
    if has_h264 {
        d.category(
            "BridgeEncoderControl",
            "The H.264 encoder of the selected source. Change it only while the source does not acquire.",
            &[
                "BridgeEncoderGopLength",
                "BridgeEncoderQpMin",
                "BridgeEncoderQpMax",
                "BridgeEncoderMaxBitrate",
            ],
        );
        for (name, addr, tip, min, max, unit) in [
            (
                "BridgeEncoderGopLength",
                feat::ENCODER_GOP,
                "Frames from one IDR frame to the next. 1 makes each frame an IDR frame.",
                "1",
                "1000",
                None,
            ),
            (
                "BridgeEncoderQpMin",
                feat::ENCODER_QP_MIN,
                "The lowest QP of the rate control.",
                "1",
                "51",
                None,
            ),
            (
                "BridgeEncoderQpMax",
                feat::ENCODER_QP_MAX,
                "The highest QP of the rate control.",
                "1",
                "51",
                None,
            ),
            (
                "BridgeEncoderMaxBitrate",
                feat::ENCODER_MAX_BITRATE,
                "The highest bitrate of the encoder.",
                "1000000",
                "200000000",
                Some("bps"),
            ),
        ] {
            let reg = format!("{name}Reg");
            d.int_reg(&reg, sb + addr, Index::Source, 4, Access::Rw, false);
            d.integer(name, "Custom", tip, &reg, Some(min), Some(max), unit, false);
        }
    }
    let mode_names: Vec<(String, u64)> = state
        .mode_list
        .iter()
        .enumerate()
        .map(|(i, m)| (m.name(), i as u64))
        .collect();
    let mode_refs: Vec<(&str, u64)> = mode_names.iter().map(|(s, v)| (s.as_str(), *v)).collect();
    d.int_reg(
        "BridgeVideoModeReg",
        sb + feat::VIDEO_MODE,
        Index::Source,
        4,
        Access::Rw,
        false,
    );
    d.enumeration(
        "BridgeVideoMode",
        "Custom",
        "Width, height and frame rate in one step. A mode the camera does not offer is rejected.",
        &mode_refs,
        "BridgeVideoModeReg",
        false,
    );
    d.line("<StringReg Name=\"BridgeModeList\" NameSpace=\"Custom\">");
    d.line("  <ToolTip>The modes of the camera, as WxH@fps,fps;WxH@fps.</ToolTip>");
    d.line(&format!(
        "  <Address>0x{:X}</Address>",
        sb + feat::MODE_LIST
    ));
    d.index_lines(Index::Source);
    d.line(&format!("  <Length>{}</Length>", feat::MODE_LIST_LEN));
    d.line("  <AccessMode>RO</AccessMode>");
    d.line("  <pPort>Device</pPort>");
    d.line("  <Cachable>NoCache</Cachable>");
    d.line("</StringReg>");

    // Acquisition.
    d.int_reg(
        "AcquisitionModeReg",
        sb + feat::ACQUISITION_MODE,
        Index::Source,
        4,
        Access::Rw,
        false,
    );
    d.enumeration(
        "AcquisitionMode",
        "Standard",
        "Only continuous acquisition.",
        &[("Continuous", 0)],
        "AcquisitionModeReg",
        false,
    );
    d.int_reg(
        "AcquisitionStartReg",
        sb + feat::ACQUISITION_START,
        Index::Source,
        4,
        Access::Wo,
        false,
    );
    d.command(
        "AcquisitionStart",
        "Standard",
        "Starts the stream of the selected source.",
        "AcquisitionStartReg",
        1,
    );
    d.int_reg(
        "AcquisitionStopReg",
        sb + feat::ACQUISITION_STOP,
        Index::Source,
        4,
        Access::Wo,
        false,
    );
    d.command(
        "AcquisitionStop",
        "Standard",
        "Stops the stream of the selected source.",
        "AcquisitionStopReg",
        1,
    );
    d.float_reg(
        "AcquisitionFrameRateReg",
        sb + feat::FRAME_RATE,
        Index::Source,
        Access::Rw,
    );
    d.float(
        "AcquisitionFrameRate",
        "Standard",
        "The frame rate. Only the advertised rates of the current size are accepted.",
        "AcquisitionFrameRateReg",
        "1.0",
        "1000.0",
        Some("Hz"),
    );
    d.int_reg(
        "ExposureAutoReg",
        sb + feat::EXPOSURE_AUTO,
        Index::Source,
        4,
        Access::Rw,
        false,
    );
    d.enumeration(
        "ExposureAuto",
        "Standard",
        "Automatic exposure. Off by default.",
        &[("Off", 0), ("Continuous", 2)],
        "ExposureAutoReg",
        false,
    );
    d.float_reg(
        "ExposureTimeReg",
        sb + feat::EXPOSURE_TIME,
        Index::Source,
        Access::Rw,
    );
    d.float_reg(
        "ExposureTimeMinReg",
        sb + feat::EXPOSURE_MIN,
        Index::Source,
        Access::Ro,
    );
    d.float_reg(
        "ExposureTimeMaxReg",
        sb + feat::EXPOSURE_MAX,
        Index::Source,
        Access::Ro,
    );
    d.float(
        "ExposureTime",
        "Standard",
        "The exposure time in microseconds.",
        "ExposureTimeReg",
        "ExposureTimeMinReg",
        "ExposureTimeMaxReg",
        Some("us"),
    );
    d.float_reg("GainReg", sb + feat::GAIN, Index::Source, Access::Rw);
    d.float_reg("GainMinReg", sb + feat::GAIN_MIN, Index::Source, Access::Ro);
    d.float_reg("GainMaxReg", sb + feat::GAIN_MAX, Index::Source, Access::Ro);
    d.float(
        "Gain",
        "Standard",
        "The gain, in the units of the camera.",
        "GainReg",
        "GainMinReg",
        "GainMaxReg",
        None,
    );
    d.int_reg(
        "PayloadSizeReg",
        sb + feat::PAYLOAD_SIZE,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.integer(
        "PayloadSize",
        "Standard",
        "The largest payload of one block, in bytes.",
        "PayloadSizeReg",
        None,
        None,
        Some("B"),
        true,
    );

    // Transport.
    d.int_reg(
        "GevStreamChannelCountReg",
        reg::NUM_STREAM_CHANNELS,
        Index::None,
        4,
        Access::Ro,
        true,
    );
    d.integer(
        "GevStreamChannelCount",
        "Standard",
        "The number of stream channels, one for each camera.",
        "GevStreamChannelCountReg",
        None,
        None,
        None,
        true,
    );
    d.variable(
        "GevStreamChannelSelector",
        "Standard",
        "The stream channel that the GevSC features address.",
        n - 1,
        true,
    );
    let ch = reg::STREAM_CHANNEL_BASE;
    d.masked_reg(
        "GevSCPHostPortReg",
        ch + reg::SC_PORT,
        Index::Channel,
        Access::Rw,
        31,
        16,
    );
    d.integer(
        "GevSCPHostPort",
        "Standard",
        "The UDP port of the receiver of the stream.",
        "GevSCPHostPortReg",
        None,
        None,
        None,
        false,
    );
    d.int_reg(
        "GevSCDAReg",
        ch + reg::SC_DEST_ADDRESS,
        Index::Channel,
        4,
        Access::Rw,
        false,
    );
    d.integer(
        "GevSCDA",
        "Standard",
        "The IPv4 address of the receiver of the stream.",
        "GevSCDAReg",
        None,
        None,
        None,
        false,
    );
    d.int_reg(
        "GevSCSPReg",
        ch + reg::SC_SOURCE_PORT,
        Index::Channel,
        4,
        Access::Ro,
        false,
    );
    d.integer(
        "GevSCSP",
        "Standard",
        "The UDP source port of the stream.",
        "GevSCSPReg",
        None,
        None,
        None,
        true,
    );
    d.masked_reg(
        "GevSCPSPacketSizeReg",
        ch + reg::SC_PACKET_SIZE,
        Index::Channel,
        Access::Rw,
        31,
        16,
    );
    d.integer(
        "GevSCPSPacketSize",
        "Standard",
        "The stream packet size in bytes, with the IP and UDP headers.",
        "GevSCPSPacketSizeReg",
        Some(&MIN_PACKET_SIZE.to_string()),
        Some(&MAX_PACKET_SIZE.to_string()),
        Some("B"),
        false,
    );
    d.masked_reg(
        "GevSCPSFireTestPacketReg",
        ch + reg::SC_PACKET_SIZE,
        Index::Channel,
        Access::Rw,
        0,
        0,
    );
    d.boolean(
        "GevSCPSFireTestPacket",
        "Standard",
        "Sends one test packet of the packet size.",
        "GevSCPSFireTestPacketReg",
    );
    d.masked_reg(
        "GevSCPSDoNotFragmentReg",
        ch + reg::SC_PACKET_SIZE,
        Index::Channel,
        Access::Rw,
        1,
        1,
    );
    d.boolean(
        "GevSCPSDoNotFragment",
        "Standard",
        "Sets the do-not-fragment bit on stream packets.",
        "GevSCPSDoNotFragmentReg",
    );
    d.int_reg(
        "GevSCPDReg",
        ch + reg::SC_PACKET_DELAY,
        Index::Channel,
        4,
        Access::Rw,
        false,
    );
    d.integer(
        "GevSCPD",
        "Standard",
        "An extra gap between stream packets, in timestamp ticks.",
        "GevSCPDReg",
        None,
        None,
        None,
        false,
    );
    d.int_reg(
        "GevHeartbeatTimeoutReg",
        reg::HEARTBEAT_TIMEOUT,
        Index::None,
        4,
        Access::Rw,
        false,
    );
    d.integer(
        "GevHeartbeatTimeout",
        "Standard",
        "The heartbeat timeout in milliseconds.",
        "GevHeartbeatTimeoutReg",
        Some("500"),
        Some("600000"),
        Some("ms"),
        false,
    );
    d.int_reg(
        "GevTimestampTickFrequencyReg",
        reg::TICK_FREQUENCY_HIGH,
        Index::None,
        8,
        Access::Ro,
        true,
    );
    d.integer(
        "GevTimestampTickFrequency",
        "Standard",
        "The tick frequency of the device clock, in Hz.",
        "GevTimestampTickFrequencyReg",
        None,
        None,
        Some("Hz"),
        true,
    );
    d.command(
        "GevTimestampControlLatch",
        "Standard",
        "Latches the device time into GevTimestampValue.",
        "TimestampControlReg",
        TIMESTAMP_CONTROL_LATCH,
    );
    d.command(
        "GevTimestampControlReset",
        "Standard",
        "Sets the device time to zero.",
        "TimestampControlReg",
        TIMESTAMP_CONTROL_RESET,
    );
    d.integer(
        "GevTimestampValue",
        "Standard",
        "The latched device time, in ticks.",
        "TimestampValueReg",
        None,
        None,
        None,
        true,
    );

    // Chunks.
    d.int_reg(
        "ChunkModeActiveReg",
        feat::CHUNK_MODE_ACTIVE,
        Index::None,
        4,
        Access::Rw,
        false,
    );
    d.boolean(
        "ChunkModeActive",
        "Standard",
        "Adds chunk data to each block.",
        "ChunkModeActiveReg",
    );
    d.variable(
        "ChunkSelectorValue",
        "Custom",
        "The value of ChunkSelector.",
        chunk::COUNT as u32 - 1,
        false,
    );
    d.enumeration(
        "ChunkSelector",
        "Standard",
        "The chunk that ChunkEnable addresses.",
        &[
            ("Timestamp", chunk::SEL_TIMESTAMP as u64),
            ("ExposureTime", chunk::SEL_EXPOSURE_TIME as u64),
            ("Gain", chunk::SEL_GAIN as u64),
            ("BridgeTimestampSource", chunk::SEL_TIMESTAMP_SOURCE as u64),
            ("BridgeUvcDebug", chunk::SEL_UVC_DEBUG as u64),
        ],
        "ChunkSelectorValue",
        false,
    );
    d.int_reg(
        "ChunkEnableReg",
        feat::CHUNK_ENABLE_BASE,
        Index::Chunk,
        4,
        Access::Rw,
        false,
    );
    d.boolean(
        "ChunkEnable",
        "Standard",
        "Adds the selected chunk to each block.",
        "ChunkEnableReg",
    );
    d.chunk_port("ChunkTimestampPort", chunk::ID_TIMESTAMP);
    d.chunk_int(
        "ChunkTimestamp",
        "Start of exposure, in device ticks. The leader has the same value.",
        "ChunkTimestampPort",
        0,
        8,
    );
    d.chunk_port("ChunkExposureTimePort", chunk::ID_EXPOSURE_TIME);
    d.chunk_float(
        "ChunkExposureTime",
        "The exposure of the frame in microseconds. Under auto exposure, the last commanded value.",
        "ChunkExposureTimePort",
    );
    d.chunk_port("ChunkGainPort", chunk::ID_GAIN);
    d.chunk_float("ChunkGain", "The gain of the frame.", "ChunkGainPort");
    d.chunk_port("ChunkBridgeTimestampSourcePort", chunk::ID_TIMESTAMP_SOURCE);
    d.chunk_int(
        "ChunkBridgeTimestampSource",
        "0 = recovered from the camera clock, 1 = first-packet fallback, 2 = auto exposure, 3 = CSI frame start.",
        "ChunkBridgeTimestampSourcePort",
        0,
        4,
    );
    d.chunk_port("ChunkBridgeUvcDebugPort", chunk::ID_UVC_DEBUG);
    d.chunk_int(
        "ChunkBridgeUvcPts",
        "The raw UVC PTS of the frame.",
        "ChunkBridgeUvcDebugPort",
        0,
        4,
    );
    d.chunk_int(
        "ChunkBridgeUvcScrStc",
        "The raw UVC SCR source time clock of the frame.",
        "ChunkBridgeUvcDebugPort",
        4,
        4,
    );
    d.chunk_int(
        "ChunkBridgeUvcScrSof",
        "The raw UVC SCR frame counter of the frame.",
        "ChunkBridgeUvcDebugPort",
        8,
        4,
    );

    // Statistics.
    for (name, off, tip) in [
        (
            "BridgeFramesCaptured",
            feat::FRAMES_CAPTURED,
            "Frames that the camera sent to the bridge.",
        ),
        (
            "BridgeFramesSent",
            feat::FRAMES_SENT,
            "Frames that the bridge sent on the network.",
        ),
        (
            "BridgeFramesDropped",
            feat::FRAMES_DROPPED,
            "Frames that the bridge dropped from a full send queue.",
        ),
        (
            "BridgeTimestampFallbacks",
            feat::TIMESTAMP_FALLBACKS,
            "Frames with a fallback timestamp.",
        ),
        (
            "BridgeMeasuredBitrate",
            feat::MEASURED_BITRATE,
            "The send bitrate of the stream, in bits per second.",
        ),
    ] {
        let reg_name = format!("{name}Reg");
        d.int_reg(&reg_name, sb + off, Index::Source, 8, Access::Ro, false);
        d.integer(name, "Custom", tip, &reg_name, None, None, None, true);
    }
    d.int_reg(
        "BridgeAcquisitionActiveReg",
        sb + feat::ACQUISITION_STATUS,
        Index::Source,
        4,
        Access::Ro,
        false,
    );
    d.boolean(
        "BridgeAcquisitionActive",
        "Custom",
        "Whether the selected source acquires.",
        "BridgeAcquisitionActiveReg",
    );

    d.line("<Port Name=\"Device\" NameSpace=\"Standard\">");
    d.line("  <ToolTip>The register space of the device.</ToolTip>");
    d.line("</Port>");

    let mut out = String::new();
    let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"utf-8\"?>");
    let _ = writeln!(
        out,
        "<RegisterDescription ModelName=\"{}\" VendorName=\"{}\" ToolTip=\"USB to GigE Vision camera bridge\" StandardNameSpace=\"GEV\" SchemaMajorVersion=\"1\" SchemaMinorVersion=\"1\" SchemaSubMinorVersion=\"0\" MajorVersion=\"{}\" MinorVersion=\"{}\" SubMinorVersion=\"{}\" ProductGuid=\"6b1e6f2a-6c1d-4b8e-9f0e-2b6f3f9b6a01\" VersionGuid=\"6b1e6f2a-6c1d-4b8e-9f0e-2b6f3f9b6a02\" xmlns=\"http://www.genicam.org/GenApi/Version_1_1\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://www.genicam.org/GenApi/Version_1_1 http://www.genicam.org/GenApi/GenApiSchema_Version_1_1.xsd\">",
        esc(&xml_name(&id.model)),
        esc(&xml_name(&id.manufacturer)),
        version_part(&id.firmware_version, 0),
        version_part(&id.firmware_version, 1),
        version_part(&id.firmware_version, 2),
    );
    out.push_str(&d.s);
    out.push_str("</RegisterDescription>\n");
    out
}

/// GenApi names allow letters, digits and underscores only.
fn xml_name(s: &str) -> String {
    let n: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if n.is_empty() { "Bridge".into() } else { n }
}

fn version_part(v: &str, i: usize) -> u32 {
    v.split('.')
        .nth(i)
        .and_then(|p| p.parse().ok())
        .unwrap_or(0)
}

/// The PTP features, with the names of the SFNC. All values are those of the last
/// PtpDataSetLatch.
fn ptp_features(d: &mut Doc) {
    d.category(
        "PtpControl",
        "The Precision Time Protocol, IEEE 1588.",
        &[
            "PtpEnable",
            "PtpDataSetLatch",
            "PtpStatus",
            "PtpServoStatus",
            "PtpOffsetFromMaster",
            "PtpClockID",
            "PtpGrandmasterClockID",
        ],
    );
    let mut reg = |name: &str, addr, len, access, sign| {
        d.int_reg_with_sign(name, addr, Index::None, len, access, false, sign);
    };
    reg("PtpEnableReg", feat::PTP_ENABLE, 4, Access::Rw, "Unsigned");
    reg(
        "PtpDataSetLatchReg",
        feat::PTP_DATA_SET_LATCH,
        4,
        Access::Wo,
        "Unsigned",
    );
    reg("PtpStatusReg", feat::PTP_STATUS, 4, Access::Ro, "Unsigned");
    reg(
        "PtpServoStatusReg",
        feat::PTP_SERVO_STATUS,
        4,
        Access::Ro,
        "Unsigned",
    );
    reg(
        "PtpOffsetFromMasterReg",
        feat::PTP_OFFSET,
        8,
        Access::Ro,
        "Signed",
    );
    reg(
        "PtpClockIDReg",
        feat::PTP_CLOCK_ID,
        8,
        Access::Ro,
        "Unsigned",
    );
    reg(
        "PtpGrandmasterClockIDReg",
        feat::PTP_GRANDMASTER_ID,
        8,
        Access::Ro,
        "Unsigned",
    );
    d.boolean(
        "PtpEnable",
        "Standard",
        "Turns PTP on. It cannot change while a source acquires.",
        "PtpEnableReg",
    );
    d.command(
        "PtpDataSetLatch",
        "Standard",
        "Latches the PTP values.",
        "PtpDataSetLatchReg",
        1,
    );
    d.enumeration(
        "PtpStatus",
        "Standard",
        "The latched state of the PTP port.",
        &[
            ("Initializing", 1),
            ("Faulty", 2),
            ("Disabled", 3),
            ("Listening", 4),
            ("PreMaster", 5),
            ("Master", 6),
            ("Passive", 7),
            ("Uncalibrated", 8),
            ("Slave", 9),
        ],
        "PtpStatusReg",
        true,
    );
    d.enumeration(
        "PtpServoStatus",
        "Standard",
        "Locked: the device time follows the PTP time.",
        &[("Unknown", 0), ("Locked", 1)],
        "PtpServoStatusReg",
        true,
    );
    let ints = [
        (
            "PtpOffsetFromMaster",
            "The latched offset from the PTP master.",
            Some("ns"),
        ),
        ("PtpClockID", "The PTP clock identity of this device.", None),
        (
            "PtpGrandmasterClockID",
            "The latched clock identity of the PTP grandmaster.",
            None,
        ),
    ];
    for (name, tip, unit) in ints {
        d.integer(
            name,
            "Standard",
            tip,
            &format!("{name}Reg"),
            None,
            None,
            unit,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gev::regs::tests::sample_state;
    use quick_xml::Reader;
    use quick_xml::events::Event;
    use std::collections::{HashMap, HashSet};

    /// Parses the XML and returns each named node with its element type and the names it
    /// refers to.
    fn nodes(xml: &str) -> (HashMap<String, String>, Vec<String>) {
        let mut r = Reader::from_str(xml);
        let mut names = HashMap::new();
        let mut refs = Vec::new();
        let mut stack: Vec<String> = Vec::new();
        let mut current_tag = String::new();
        loop {
            match r.read_event().expect("well-formed XML") {
                Event::Start(e) => {
                    let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    for a in e.attributes() {
                        let a = a.unwrap();
                        if a.key.as_ref() == b"Name" && tag != "EnumEntry" {
                            let v = String::from_utf8_lossy(&a.value).into_owned();
                            assert!(
                                names.insert(v.clone(), tag.clone()).is_none(),
                                "duplicate node {v}"
                            );
                        }
                    }
                    stack.push(tag.clone());
                    current_tag = tag;
                }
                Event::End(_) => {
                    stack.pop();
                }
                Event::Text(t) => {
                    if current_tag.starts_with('p') && stack.last() == Some(&current_tag) {
                        refs.push(t.unescape().unwrap().trim().to_string());
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        (names, refs)
    }

    #[test]
    fn xml_is_well_formed_and_every_reference_resolves() {
        let state = sample_state(3);
        let xml = generate(&state);
        let (names, refs) = nodes(&xml);
        for r in &refs {
            assert!(names.contains_key(r), "unresolved reference {r}");
        }
        // The features of spec section 7.
        for f in [
            "DeviceVendorName",
            "DeviceModelName",
            "DeviceVersion",
            "DeviceSerialNumber",
            "DeviceUserID",
            "DeviceFirmwareVersion",
            "SourceSelector",
            "SourceCount",
            "Width",
            "Height",
            "AcquisitionFrameRate",
            "ImageCompressionMode",
            "PixelFormat",
            "PayloadSize",
            "ExposureAuto",
            "ExposureTime",
            "Gain",
            "AcquisitionMode",
            "AcquisitionStart",
            "AcquisitionStop",
            "GevStreamChannelSelector",
            "GevSCPSPacketSize",
            "GevSCPD",
            "GevSCPHostPort",
            "GevSCDA",
            "GevHeartbeatTimeout",
            "GevTimestampTickFrequency",
            "TimestampLatch",
            "TimestampLatchValue",
            "TimestampReset",
            "GevTimestampControlLatch",
            "GevTimestampValue",
            "DeviceLinkThroughputLimit",
            "DeviceLinkThroughputLimitMode",
            "ChunkModeActive",
            "ChunkSelector",
            "ChunkEnable",
            "ChunkTimestamp",
            "ChunkExposureTime",
            "ChunkGain",
            "ChunkBridgeTimestampSource",
            "BridgeFramesCaptured",
            "BridgeFramesSent",
            "BridgeFramesDropped",
            "BridgeTimestampFallbacks",
            "BridgeMeasuredBitrate",
            "Device",
        ] {
            assert!(names.contains_key(f), "missing feature {f}");
        }
        // Every category entry exists.
        let cats: HashSet<&String> = names
            .iter()
            .filter(|(_, t)| t.as_str() == "Category")
            .map(|(n, _)| n)
            .collect();
        assert!(cats.contains(&"Root".to_string()));
        assert!(xml.contains("<EnumEntry Name=\"Source2\">"));
        assert!(!xml.contains("<EnumEntry Name=\"Source3\">"));
    }

    #[test]
    fn registers_in_the_xml_are_readable() {
        // Each IntReg, FloatReg, MaskedIntReg and StringReg address on the Device port must
        // answer a read, so a GenApi client never sees INVALID_ADDRESS.
        let mut state = sample_state(2);
        let xml = generate(&state);
        state.set_xml(xml.clone().into_bytes(), XML_FILE_NAME);
        let mut r = Reader::from_str(&xml);
        let mut in_reg = false;
        let mut chunk_port = false;
        let mut write_only = false;
        let mut tag = String::new();
        let mut addr = None;
        let mut len = 4u32;
        let mut checked = 0;
        loop {
            match r.read_event().unwrap() {
                Event::Start(e) => {
                    let t = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    if t.ends_with("Reg") && t != "pIndex" {
                        in_reg = true;
                        chunk_port = false;
                        write_only = false;
                        addr = None;
                        len = 4;
                    }
                    tag = t;
                }
                Event::Text(txt) if in_reg => {
                    let v = txt.unescape().unwrap().trim().to_string();
                    if v.is_empty() {
                        continue;
                    }
                    match tag.as_str() {
                        "Address" => addr = Some(u32::from_str_radix(&v[2..], 16).unwrap()),
                        "Length" => len = v.parse().unwrap(),
                        "pPort" => chunk_port = v != "Device",
                        "AccessMode" => write_only = v == "WO",
                        _ => {}
                    }
                }
                Event::End(e) => {
                    let t = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    if in_reg && t.ends_with("Reg") {
                        in_reg = false;
                        if let (Some(a), false, false) = (addr, chunk_port, write_only) {
                            for idx in 0..2u32 {
                                for stride in [0, feat::SOURCE_STRIDE, reg::STREAM_CHANNEL_STRIDE] {
                                    let at = a + idx * stride;
                                    let ok = state.read_mem(at, len as usize).is_ok();
                                    if idx == 0 {
                                        assert!(ok, "register 0x{a:X} len {len} unreadable");
                                    }
                                }
                            }
                            checked += 1;
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        assert!(checked > 40);
    }

    #[test]
    fn only_a_device_with_a_ptp_clock_has_the_ptp_features() {
        let mut st = sample_state(1);
        assert!(!nodes(&generate(&st)).0.keys().any(|n| n.starts_with("Ptp")));
        st.ptp.clock_id = Some(1);
        let xml = generate(&st);
        let (names, refs) = nodes(&xml);
        assert_eq!(names["PtpEnable"], "Boolean");
        assert_eq!(names["PtpStatus"], "Enumeration");
        assert!(refs.iter().all(|r| names.contains_key(r)), "{refs:?}");
        assert_eq!(xml.matches("<Sign>Signed</Sign>").count(), 1);
    }
}
