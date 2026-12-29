//! The address map of the feature registers, and the ids and selectors of the chunks. The
//! bootstrap registers are in [`crate::gev::consts::reg`].

/// The range of DeviceLinkThroughputLimit, in bits per second. The register has 32 bits.
pub const MIN_THROUGHPUT_BPS: u32 = 1_000_000;
pub const MAX_THROUGHPUT_BPS: u32 = 4_000_000_000;

/// The range of GevHeartbeatTimeout, in milliseconds.
pub const MIN_HEARTBEAT_MS: u32 = 500;
pub const MAX_HEARTBEAT_MS: u32 = 600_000;

/// The device-level feature registers.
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

    /// DeviceTemperature in degrees Celsius, a big-endian f64. Only a device with this sensor has it.
    pub const TEMPERATURE: u32 = 0x0001_00B0;
    /// BridgeAnalogInputVoltage of input `i`, a big-endian f64, is at `ANALOG_INPUT_BASE + 8 * i`.
    pub const ANALOG_INPUT_BASE: u32 = 0x0001_0100;
    pub const ANALOG_INPUT_STRIDE: u32 = 8;

    /// BridgeConfigProblems, a string. It is empty when the bridge uses all of the config file.
    pub const CONFIG_PROBLEMS: u32 = 0x0001_0400;
    pub const CONFIG_PROBLEMS_LEN: u32 = 1024;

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
    /// BridgeCameraStatus: see [`crate::frame::CameraStatus`].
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
    pub const MODE_LIST_END: u32 = MODE_LIST + MODE_LIST_LEN;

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
