//! GigE Vision vocabulary: GVCP opcodes, status codes, bootstrap register addresses and GVSP
//! constants.
//!
//! The values come from the Wireshark GVCP and GVSP dissectors and from the Aravis source
//! (spec section 5). They are not checked against the GigE Vision standard text: verify.

/// The UDP port of GVCP. IANA lists `gvcp` on 3956, and Aravis uses 3956.
pub const GVCP_PORT: u16 = 3956;

/// The first byte of each GVCP command.
pub const GVCP_KEY: u8 = 0x42;
/// Flag bit of a command header: the sender wants an acknowledge.
pub const FLAG_ACK_REQUIRED: u8 = 0x01;
/// Flag bit of DISCOVERY: the device can answer by broadcast.
pub const FLAG_DISCOVERY_BROADCAST_ACK: u8 = 0x10;
/// Flag bit of PACKETRESEND: the request uses extended ids.
pub const FLAG_RESEND_EXTENDED_IDS: u8 = 0x10;

pub mod cmd {
    pub const DISCOVERY: u16 = 0x0002;
    pub const DISCOVERY_ACK: u16 = 0x0003;
    pub const FORCEIP: u16 = 0x0004;
    pub const PACKETRESEND: u16 = 0x0040;
    pub const READREG: u16 = 0x0080;
    pub const READREG_ACK: u16 = 0x0081;
    pub const WRITEREG: u16 = 0x0082;
    pub const WRITEREG_ACK: u16 = 0x0083;
    pub const READMEM: u16 = 0x0084;
    pub const READMEM_ACK: u16 = 0x0085;
    pub const WRITEMEM: u16 = 0x0086;
    pub const WRITEMEM_ACK: u16 = 0x0087;
    pub const EVENT: u16 = 0x00C0;
    pub const EVENTDATA: u16 = 0x00C2;
    pub const ACTION: u16 = 0x0100;
}

pub mod status {
    pub const SUCCESS: u16 = 0x0000;
    pub const NOT_IMPLEMENTED: u16 = 0x8001;
    pub const INVALID_PARAMETER: u16 = 0x8002;
    pub const INVALID_ADDRESS: u16 = 0x8003;
    pub const WRITE_PROTECT: u16 = 0x8004;
    pub const BAD_ALIGNMENT: u16 = 0x8005;
    pub const ACCESS_DENIED: u16 = 0x8006;
    pub const BUSY: u16 = 0x8007;
    pub const PACKET_UNAVAILABLE: u16 = 0x800C;
    pub const ERROR: u16 = 0x8FFF;
}

/// Bootstrap register addresses.
pub mod reg {
    pub const VERSION: u32 = 0x0000;
    pub const DEVICE_MODE: u32 = 0x0004;
    pub const MAC_HIGH: u32 = 0x0008;
    pub const MAC_LOW: u32 = 0x000C;
    pub const SUPPORTED_IP_CONFIG: u32 = 0x0010;
    pub const CURRENT_IP_CONFIG: u32 = 0x0014;
    pub const CURRENT_IP: u32 = 0x0024;
    pub const CURRENT_SUBNET: u32 = 0x0034;
    pub const CURRENT_GATEWAY: u32 = 0x0044;
    pub const MANUFACTURER_NAME: u32 = 0x0048;
    pub const MODEL_NAME: u32 = 0x0068;
    pub const DEVICE_VERSION: u32 = 0x0088;
    pub const MANUFACTURER_INFO: u32 = 0x00A8;
    pub const SERIAL_NUMBER: u32 = 0x00D8;
    pub const USER_DEFINED_NAME: u32 = 0x00E8;
    /// The end of the bootstrap block that a DISCOVERY_ACK copies.
    pub const DISCOVERY_DATA_END: u32 = 0x00F8;
    pub const XML_URL_0: u32 = 0x0200;
    pub const XML_URL_1: u32 = 0x0400;
    pub const XML_URL_SIZE: u32 = 512;
    pub const NUM_NETWORK_INTERFACES: u32 = 0x0600;
    pub const PERSISTENT_IP: u32 = 0x064C;
    pub const PERSISTENT_SUBNET: u32 = 0x065C;
    pub const PERSISTENT_GATEWAY: u32 = 0x066C;
    pub const LINK_SPEED: u32 = 0x0670;
    pub const NUM_MESSAGE_CHANNELS: u32 = 0x0900;
    pub const NUM_STREAM_CHANNELS: u32 = 0x0904;
    pub const NUM_ACTION_SIGNALS: u32 = 0x0908;
    /// Phase 2: action device key. Kept free (spec section 5).
    pub const ACTION_DEVICE_KEY: u32 = 0x090C;
    pub const GVCP_CAPABILITY: u32 = 0x0934;
    pub const HEARTBEAT_TIMEOUT: u32 = 0x0938;
    pub const TICK_FREQUENCY_HIGH: u32 = 0x093C;
    pub const TICK_FREQUENCY_LOW: u32 = 0x0940;
    pub const TIMESTAMP_CONTROL: u32 = 0x0944;
    pub const TIMESTAMP_VALUE_HIGH: u32 = 0x0948;
    pub const TIMESTAMP_VALUE_LOW: u32 = 0x094C;
    pub const DISCOVERY_ACK_DELAY: u32 = 0x0950;
    pub const GVCP_CONFIGURATION: u32 = 0x0954;
    pub const CCP: u32 = 0x0A00;
    pub const PRIMARY_APP_PORT: u32 = 0x0A04;
    pub const PRIMARY_APP_IP: u32 = 0x0A14;
    pub const MCP: u32 = 0x0B00;
    /// The first stream channel block. Channel `i` starts at `STREAM_CHANNEL_BASE + i * 0x40`.
    pub const STREAM_CHANNEL_BASE: u32 = 0x0D00;
    pub const STREAM_CHANNEL_STRIDE: u32 = 0x40;
    /// Offsets inside a stream channel block.
    pub const SC_PORT: u32 = 0x00;
    pub const SC_PACKET_SIZE: u32 = 0x04;
    pub const SC_PACKET_DELAY: u32 = 0x08;
    pub const SC_DEST_ADDRESS: u32 = 0x18;
    pub const SC_SOURCE_PORT: u32 = 0x1C;
    pub const SC_CAPABILITY: u32 = 0x20;
    pub const SC_CONFIGURATION: u32 = 0x24;
    /// Phase 2: action group key and mask registers, `0x9800 + 0x10 * i`. Kept free.
    pub const ACTION_GROUP_BASE: u32 = 0x9800;
}

/// Bits of the timestamp control register.
pub const TIMESTAMP_CONTROL_RESET: u32 = 0x1;
pub const TIMESTAMP_CONTROL_LATCH: u32 = 0x2;

/// Bits of the control channel privilege register.
pub const CCP_EXCLUSIVE: u32 = 0x1;
pub const CCP_CONTROL: u32 = 0x2;
pub const CCP_SWITCHOVER: u32 = 0x4;

/// Bits of the GVCP capability register (`0x0934`).
pub mod capability {
    pub const NAME_REGISTER: u32 = 1 << 31;
    pub const SERIAL_NUMBER: u32 = 1 << 30;
    pub const CCP_APPLICATION_SOCKET: u32 = 1 << 27;
    pub const WRITE_MEMORY: u32 = 1 << 1;
    pub const PACKET_RESEND: u32 = 1 << 2;
}

/// Bits of `GevSCPSx`.
pub const SCPS_FIRE_TEST_PACKET: u32 = 1 << 31;
pub const SCPS_DO_NOT_FRAGMENT: u32 = 1 << 30;
pub const SCPS_BIG_ENDIAN: u32 = 1 << 29;
pub const SCPS_SIZE_MASK: u32 = 0xFFFF;

/// GVSP payload type JPEG (GEV 2.0).
pub const PAYLOAD_TYPE_JPEG: u16 = 0x0006;
/// GVSP payload type H.264 (GEV 2.0). Verify against the standard.
pub const PAYLOAD_TYPE_H264: u16 = 0x0008;
/// Bit 14 of the payload type: extended chunk mode.
pub const PAYLOAD_TYPE_EXTENDED_CHUNK: u16 = 0x4000;

/// GVSP packet formats.
pub const GVSP_FORMAT_LEADER: u8 = 0x01;
pub const GVSP_FORMAT_TRAILER: u8 = 0x02;
pub const GVSP_FORMAT_PAYLOAD: u8 = 0x03;
/// Bit 7 of the packet format byte: extended ids.
pub const GVSP_EXTENDED_ID_FLAG: u8 = 0x80;

/// Bytes of the IPv4 and UDP headers. `GevSCPSPacketSize` counts them.
pub const IP_UDP_OVERHEAD: usize = 28;
/// The standard GVSP header.
pub const GVSP_HEADER_LEN: usize = 8;
/// The extended-id GVSP header.
pub const GVSP_EXTENDED_HEADER_LEN: usize = 20;

/// The packet sizes the bridge accepts (spec section 5: default 1500, up to 9000).
pub const MIN_PACKET_SIZE: u32 = 576;
pub const MAX_PACKET_SIZE: u32 = 9000;
pub const DEFAULT_PACKET_SIZE: u32 = 1500;

/// The device clock ticks in nanoseconds (spec section 6).
pub const TICK_FREQUENCY_HZ: u64 = 1_000_000_000;
