//! Builds the GenICam XML of the device at start-up (spec section 7).
//!
//! The XML follows the GenApi schema 1.1 and the SFNC feature names. Per-source features use a
//! `pIndex` on `SourceSelector`, and stream channel features a `pIndex` on
//! `GevStreamChannelSelector`. Volatile registers are `NoCache`.

use std::collections::HashSet;
use std::fmt::{Display, Write as _};

use super::consts::*;
use super::features::{self, Access, Feature, Index, Kind, Reg};
use super::regs::{DeviceState, feat};

/// PFNC pixel format values (verify per camera).
pub mod pfnc {
    pub const MONO8: u32 = 0x0108_0001;
    pub const YCBCR422_8: u32 = 0x0210_003B;
    /// NV12 with real chroma: a colour CSI camera.
    pub const YCBCR420_8_SEMIPLANAR: u32 = 0x020C_0112;

    pub fn name(v: u32) -> &'static str {
        match v {
            MONO8 => "Mono8",
            YCBCR422_8 => "YCbCr422_8",
            YCBCR420_8_SEMIPLANAR => "YCbCr420_8_YY_CbCr_Semiplanar",
            _ => "Unknown",
        }
    }

    pub fn from_name(s: &str) -> Option<u32> {
        match s {
            "Mono8" => Some(MONO8),
            "YCbCr422_8" => Some(YCBCR422_8),
            "YCbCr420_8_YY_CbCr_Semiplanar" => Some(YCBCR420_8_SEMIPLANAR),
            _ => None,
        }
    }
}

/// The file name in the XML URL.
pub const XML_FILE_NAME: &str = "gige_bridge.xml";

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

/// The SFNC defines the standard features. The bridge adds those that start with "Bridge".
fn name_space(name: &str) -> &'static str {
    if name.starts_with("Bridge") {
        "Custom"
    } else {
        "Standard"
    }
}

#[derive(Default)]
struct Doc {
    s: String,
    /// The registers and ports in the file. Two features can use the same one.
    shared: HashSet<String>,
}

impl Doc {
    fn line(&mut self, l: &str) {
        self.s.push_str("  ");
        self.s.push_str(l);
        self.s.push('\n');
    }

    /// Writes `<name>value</name>` in a node.
    fn tag(&mut self, name: &str, value: impl Display) {
        self.line(&format!("  <{name}>{value}</{name}>"));
    }

    /// Starts the node of a feature: its name, its name space and its tip.
    fn open(&mut self, node: &str, name: &str, name_space: &str, tip: &str) {
        self.line(&format!(
            "<{node} Name=\"{name}\" NameSpace=\"{name_space}\">"
        ));
        self.tag("ToolTip", esc(tip));
    }

    fn close(&mut self, node: &str) {
        self.line(&format!("</{node}>"));
    }

    fn category(&mut self, name: &str, tip: &str, features: impl Iterator<Item = &'static str>) {
        self.open("Category", name, "Standard", tip);
        for f in features {
            self.tag("pFeature", f);
        }
        self.close("Category");
    }

    /// The address, the length, the access and the port of a register.
    fn place(&mut self, r: &Reg) {
        self.tag("Address", format!("0x{:X}", r.addr));
        let selector = match r.index {
            Index::None => None,
            Index::Source => Some((feat::SOURCE_STRIDE, "SourceSelectorValue")),
            Index::Channel => Some((reg::STREAM_CHANNEL_STRIDE, "GevStreamChannelSelector")),
            Index::Chunk => Some((4, "ChunkSelectorValue")),
            Index::AnalogInput => Some((feat::ANALOG_INPUT_STRIDE, "BridgeAnalogInputSelector")),
        };
        if let Some((stride, name)) = selector {
            self.line(&format!("  <pIndex Offset=\"{stride}\">{name}</pIndex>"));
        }
        self.tag("Length", r.len);
        self.tag("AccessMode", r.access.as_str());
        self.tag("pPort", "Device");
        if !r.fixed {
            self.tag("Cachable", "NoCache");
        }
    }

    /// Writes the register node of a feature, if it is not there yet, and returns its name.
    fn register(&mut self, f: &Feature, r: &Reg, float: bool) -> String {
        let name = r
            .name
            .map_or_else(|| format!("{}Reg", f.name), str::to_string);
        if !self.shared.insert(name.clone()) {
            return name;
        }
        let node = match r.bits {
            _ if float => "FloatReg",
            Some(_) => "MaskedIntReg",
            None => "IntReg",
        };
        self.line(&format!("<{node} Name=\"{name}\">"));
        self.tag("Visibility", "Invisible");
        self.place(r);
        match r.bits {
            Some((bit, last)) if bit == last => self.tag("Bit", bit),
            Some((first, last)) => {
                self.tag("LSB", first);
                self.tag("MSB", last);
            }
            None => {}
        }
        if !float {
            self.tag("Sign", if r.signed { "Signed" } else { "Unsigned" });
        }
        self.tag("Endianess", "BigEndian");
        self.close(node);
        name
    }

    fn chunk_port(&mut self, name: &str, id: u32) {
        if self.shared.insert(name.to_string()) {
            self.line(&format!("<Port Name=\"{name}\">"));
            self.tag("Visibility", "Invisible");
            self.tag("ChunkID", format!("{id:08X}"));
            self.close("Port");
        }
    }

    fn limit(&mut self, tag: &str, v: &Option<String>) {
        match v {
            Some(v) if v.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                self.tag(&format!("p{tag}"), v)
            }
            Some(v) => self.tag(tag, v),
            None => {}
        }
    }

    /// The limits and the unit, which end the node of a number.
    fn limits(&mut self, f: &Feature) {
        self.limit("Min", &f.min);
        self.limit("Max", &f.max);
        if let Some(u) = f.unit {
            self.tag("Unit", u);
        }
    }

    /// An `Integer` with its own value: a selector from 0 to `max`.
    fn variable(&mut self, name: &str, name_space: &str, tip: &str, max: u64, visible: bool) {
        self.open("Integer", name, name_space, tip);
        if !visible {
            self.tag("Visibility", "Invisible");
        }
        self.tag("Value", 0);
        self.tag("Min", 0);
        self.tag("Max", max);
        self.close("Integer");
    }

    fn enumeration(&mut self, f: &Feature, entries: &[(String, u64)], value: &str, ro: bool) {
        self.open("Enumeration", f.name, name_space(f.name), f.tip);
        if ro {
            self.tag("ImposedAccessMode", "RO");
        }
        for (name, v) in entries {
            self.line(&format!("  <EnumEntry Name=\"{name}\">"));
            self.line(&format!("    <Value>{v}</Value>"));
            self.line("  </EnumEntry>");
        }
        self.tag("pValue", value);
        self.close("Enumeration");
    }

    /// Writes the nodes of one feature.
    fn feature(&mut self, f: &Feature) {
        let ns = name_space(f.name);
        match &f.kind {
            Kind::Text(r) => {
                self.open("StringReg", f.name, ns, f.tip);
                self.place(r);
                self.close("StringReg");
            }
            Kind::Integer(r) => {
                let value = self.register(f, r, false);
                self.open("Integer", f.name, ns, f.tip);
                if r.access == Access::Ro {
                    self.tag("ImposedAccessMode", "RO");
                }
                self.tag("pValue", value);
                self.limits(f);
                self.close("Integer");
            }
            Kind::Float(r) => {
                let value = self.register(f, r, true);
                self.open("Float", f.name, ns, f.tip);
                self.tag("pValue", value);
                self.limits(f);
                self.close("Float");
            }
            Kind::Limit(r) => {
                self.register(f, r, true);
            }
            Kind::Boolean(r) => {
                let value = self.register(f, r, false);
                self.open("Boolean", f.name, ns, f.tip);
                self.tag("pValue", value);
                self.tag("OnValue", 1);
                self.tag("OffValue", 0);
                self.close("Boolean");
            }
            Kind::Enumeration(r, entries) => {
                let value = self.register(f, r, false);
                self.enumeration(f, entries, &value, r.access == Access::Ro);
            }
            Kind::Command(r, command) => {
                let value = self.register(f, r, false);
                self.open("Command", f.name, ns, f.tip);
                self.tag("pValue", value);
                self.tag("CommandValue", command);
                self.close("Command");
            }
            Kind::Selector(entries) => {
                let value = format!("{}Value", f.name);
                let tip = format!("The value of {}.", f.name);
                self.variable(&value, "Custom", &tip, entries.len() as u64 - 1, false);
                self.enumeration(f, entries, &value, false);
            }
            Kind::NumberSelector(max) => self.variable(f.name, ns, f.tip, *max as u64, true),
            Kind::Constant(v) => {
                self.open("Integer", f.name, ns, f.tip);
                self.tag("ImposedAccessMode", "RO");
                self.tag("Value", v);
                self.close("Integer");
            }
            Kind::ChunkInteger(port, id, addr, len) => {
                self.chunk_port(port, *id);
                self.chunk(f, "IntReg", port, *addr, *len);
            }
            Kind::ChunkFloat(port, id) => {
                self.chunk_port(port, *id);
                self.chunk(f, "FloatReg", port, 0, 8);
            }
        }
    }

    fn chunk(&mut self, f: &Feature, node: &str, port: &str, addr: u32, len: u32) {
        self.open(node, f.name, name_space(f.name), f.tip);
        self.tag("Address", format!("0x{addr:X}"));
        self.tag("Length", len);
        self.tag("AccessMode", "RO");
        self.tag("pPort", port);
        self.tag("Cachable", "NoCache");
        if node == "IntReg" {
            self.tag("Sign", "Unsigned");
        }
        self.tag("Endianess", "BigEndian");
        self.close(node);
    }
}

/// Builds the XML for the device as it is now.
pub fn generate(state: &DeviceState) -> String {
    let id = &state.identity;
    let table = features::table(state);
    let mut d = Doc::default();
    let names = table.categories.iter().map(|(name, _)| *name);
    d.category("Root", "The features of the bridge.", names);
    for (name, tip) in &table.categories {
        let of_category = |f: &&Feature| f.category == *name && !matches!(f.kind, Kind::Limit(_));
        d.category(
            name,
            tip,
            table.features.iter().filter(of_category).map(|f| f.name),
        );
    }
    for f in &table.features {
        d.feature(f);
    }
    d.open(
        "Port",
        "Device",
        "Standard",
        "The register space of the device.",
    );
    d.close("Port");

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gev::regs::tests::sample_state;
    use quick_xml::Reader;
    use quick_xml::events::Event;
    use std::collections::HashMap;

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
            "BridgeThroughputSplitByNeed",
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
    fn only_a_board_with_sensors_has_their_features() {
        let mut st = sample_state(1);
        let has = |st: &DeviceState, name: &str| nodes(&generate(st)).0.contains_key(name);
        assert!(!has(&st, "DeviceTemperature") && !has(&st, "BridgeAnalogInputVoltage"));
        let sys = crate::sensors::tests::aura_sys();
        st.sensors = crate::sensors::BoardSensors::find(sys.path());
        let (names, refs) = nodes(&generate(&st));
        assert_eq!(names["DeviceTemperature"], "Float");
        assert_eq!(names["BridgeAnalogInputVoltage"], "Float");
        assert!(refs.iter().all(|r| names.contains_key(r)), "{refs:?}");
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
