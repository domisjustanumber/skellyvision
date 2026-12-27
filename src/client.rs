//! A small GigE Vision controller and GVSP receiver, for the `rx` command and the loopback
//! tests. It speaks to the bridge by register address, not through the XML: the viva-genicam
//! test is the check of the XML.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::clock::monotonic_ns;
use crate::gev::consts::*;
use crate::gev::gvsp::{self, parse_header};
use crate::gev::regs::{chunk, feat};

/// One device that answered a DISCOVERY.
#[derive(Debug, Clone)]
pub struct Discovered {
    pub addr: SocketAddrV4,
    pub model: String,
    pub serial: String,
    pub user_name: String,
    pub ip: Ipv4Addr,
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Sends a DISCOVERY to `target` (a broadcast address or one device) and collects the answers.
pub fn discover(target: SocketAddrV4, wait: Duration) -> Result<Vec<Discovered>> {
    let s = UdpSocket::bind("0.0.0.0:0")?;
    crate::net::ignore_udp_connreset(&s);
    s.set_broadcast(true)?;
    let mut cmd = vec![GVCP_KEY, FLAG_ACK_REQUIRED | FLAG_DISCOVERY_BROADCAST_ACK];
    cmd.extend_from_slice(&cmd::DISCOVERY.to_be_bytes());
    cmd.extend_from_slice(&[0, 0, 0, 1]);
    s.send_to(&cmd, target)?;
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        s.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let Ok((n, SocketAddr::V4(from))) = s.recv_from(&mut buf) else {
            break;
        };
        let d = &buf[..n];
        if n < 8 + 0xF8 || u16::from_be_bytes([d[2], d[3]]) != cmd::DISCOVERY_ACK {
            continue;
        }
        let p = &d[8..];
        let ip = Ipv4Addr::from(u32::from_be_bytes(p[0x24..0x28].try_into().unwrap()));
        out.push(Discovered {
            addr: from,
            model: cstr(&p[0x68..0x88]),
            serial: cstr(&p[0xD8..0xE8]),
            user_name: cstr(&p[0xE8..0xF8]),
            ip,
        });
    }
    Ok(out)
}

/// A GVCP status other than success.
#[derive(Debug)]
pub struct GvcpError(pub u16);

impl std::fmt::Display for GvcpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GVCP status 0x{:04X}", self.0)
    }
}
impl std::error::Error for GvcpError {}

/// A GVCP controller on one socket. The CCP owner is this socket's address.
pub struct Controller {
    sock: UdpSocket,
    pub device: SocketAddrV4,
    req_id: u16,
    in_control: bool,
}

/// An error path also gives the control back, so that the next client does not wait for the
/// heartbeat timeout of the device.
impl Drop for Controller {
    fn drop(&mut self) {
        if self.in_control {
            let _ = self.release();
        }
    }
}

impl Controller {
    pub fn connect(device: SocketAddrV4) -> Result<Self> {
        let sock = UdpSocket::bind("0.0.0.0:0")?;
        crate::net::ignore_udp_connreset(&sock);
        sock.connect(device)?;
        Ok(Self {
            sock,
            device,
            req_id: 0,
            in_control: false,
        })
    }

    /// The local address that faces the device: the stream destination.
    pub fn local_ip(&self) -> Result<Ipv4Addr> {
        match self.sock.local_addr()?.ip() {
            IpAddr::V4(ip) => Ok(ip),
            IpAddr::V6(_) => bail!("IPv6"),
        }
    }

    fn transact(&mut self, command: u16, payload: &[u8]) -> Result<Vec<u8>> {
        self.req_id = self.req_id.wrapping_add(1).max(1);
        let mut c = vec![GVCP_KEY, FLAG_ACK_REQUIRED];
        c.extend_from_slice(&command.to_be_bytes());
        c.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        c.extend_from_slice(&self.req_id.to_be_bytes());
        c.extend_from_slice(payload);
        let mut buf = [0u8; 1024];
        for _ in 0..3 {
            self.sock.send(&c)?;
            self.sock
                .set_read_timeout(Some(Duration::from_millis(300)))?;
            let deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < deadline {
                let Ok(n) = self.sock.recv(&mut buf) else {
                    break;
                };
                if n < 8 || u16::from_be_bytes([buf[6], buf[7]]) != self.req_id {
                    continue;
                }
                let status = u16::from_be_bytes([buf[0], buf[1]]);
                if status != status::SUCCESS {
                    return Err(GvcpError(status).into());
                }
                return Ok(buf[8..n].to_vec());
            }
        }
        bail!("no answer from {} to command 0x{command:04X}", self.device)
    }

    pub fn read_reg(&mut self, addr: u32) -> Result<u32> {
        let r = self.transact(cmd::READREG, &addr.to_be_bytes())?;
        Ok(u32::from_be_bytes(
            r.get(0..4).context("short READREG ack")?.try_into()?,
        ))
    }

    pub fn write_reg(&mut self, addr: u32, v: u32) -> Result<()> {
        let mut p = addr.to_be_bytes().to_vec();
        p.extend_from_slice(&v.to_be_bytes());
        self.transact(cmd::WRITEREG, &p)?;
        Ok(())
    }

    pub fn read_mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut at = addr;
        while out.len() < len {
            let n = (len - out.len()).min(512).next_multiple_of(4);
            let mut p = at.to_be_bytes().to_vec();
            p.extend_from_slice(&[0, 0]);
            p.extend_from_slice(&(n as u16).to_be_bytes());
            let r = self.transact(cmd::READMEM, &p)?;
            out.extend_from_slice(&r[4..]);
            at += n as u32;
        }
        out.truncate(len);
        Ok(out)
    }

    pub fn write_f64(&mut self, addr: u32, v: f64) -> Result<()> {
        let mut p = addr.to_be_bytes().to_vec();
        p.extend_from_slice(&v.to_bits().to_be_bytes());
        self.transact(cmd::WRITEMEM, &p)?;
        Ok(())
    }

    pub fn read_f64(&mut self, addr: u32) -> Result<f64> {
        let d = self.read_mem(addr, 8)?;
        Ok(f64::from_bits(u64::from_be_bytes(d.try_into().unwrap())))
    }

    pub fn take_control(&mut self, exclusive: bool) -> Result<()> {
        self.write_reg(
            reg::CCP,
            if exclusive {
                CCP_EXCLUSIVE
            } else {
                CCP_CONTROL
            },
        )?;
        self.in_control = true;
        Ok(())
    }

    pub fn release(&mut self) -> Result<()> {
        self.in_control = false;
        self.write_reg(reg::CCP, 0)
    }

    /// Reads the XML file that the first URL register names.
    pub fn read_xml(&mut self) -> Result<String> {
        let url = cstr(&self.read_mem(reg::XML_URL_0, 512)?);
        let rest = url
            .strip_prefix("Local:")
            .or_else(|| url.strip_prefix("local:"))
            .with_context(|| format!("unsupported XML URL {url:?}"))?;
        let f: Vec<&str> = rest.split(';').collect();
        if f.len() < 3 {
            bail!("bad XML URL {url:?}");
        }
        let addr = u32::from_str_radix(f[1], 16)?;
        let len = usize::from_str_radix(f[2], 16)?;
        let d = self.read_mem(addr, len)?;
        Ok(String::from_utf8(d)?)
    }

    /// One latch sample: host time before and after, and the latched device time.
    pub fn latch(&mut self) -> Result<LatchSample> {
        let t0 = monotonic_ns();
        self.write_reg(reg::TIMESTAMP_CONTROL, TIMESTAMP_CONTROL_LATCH)?;
        let t1 = monotonic_ns();
        let hi = self.read_reg(reg::TIMESTAMP_VALUE_HIGH)? as u64;
        let lo = self.read_reg(reg::TIMESTAMP_VALUE_LOW)? as u64;
        Ok(LatchSample {
            t0,
            t1,
            device: (hi << 32) | lo,
        })
    }
}

/// One timestamp latch sample (spec section 6).
#[derive(Debug, Clone, Copy)]
pub struct LatchSample {
    pub t0: u64,
    pub t1: u64,
    pub device: u64,
}

impl LatchSample {
    pub fn rtt(&self) -> u64 {
        self.t1 - self.t0
    }
    pub fn host_mid(&self) -> f64 {
        (self.t0 as f64 + self.t1 as f64) / 2.0
    }
}

/// Fits host = a + b * device on the samples with the lowest round trip (spec section 6).
/// Returns (a, b, rms residual in ns of the kept samples). The slope stays 1 until the samples
/// cover 1 s of device time.
pub fn fit_latch(samples: &[LatchSample], keep_fraction: f64) -> Option<(f64, f64, f64)> {
    if samples.len() < 2 {
        return None;
    }
    let mut v: Vec<&LatchSample> = samples.iter().collect();
    v.sort_by_key(|s| s.rtt());
    let k = ((v.len() as f64 * keep_fraction).ceil() as usize).clamp(2, v.len());
    let v = &v[..k];
    let x0 = v[0].device as f64;
    let y0 = v[0].host_mid();
    let n = v.len() as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for s in v {
        let x = s.device as f64 - x0;
        let y = s.host_mid() - y0;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let den = n * sxx - sx * sx;
    let span = v.iter().map(|s| s.device).max().unwrap_or(0)
        - v.iter().map(|s| s.device).min().unwrap_or(0);
    // Over a short span the slope is noise: hold it at 1 until the samples cover 1 s.
    let b = if den.abs() < 1e-9 || span < 1_000_000_000 {
        1.0
    } else {
        (n * sxy - sx * sy) / den
    };
    let a = (sy - b * sx) / n;
    let mut rss = 0.0;
    for s in v {
        let r = (s.host_mid() - y0) - (a + b * (s.device as f64 - x0));
        rss += r * r;
    }
    Some((a + y0 - b * x0, b, (rss / n).sqrt()))
}

/// Keeps the controller alive: reads CCP every `period` until stopped.
pub fn heartbeat(ctrl: Arc<Mutex<Controller>>, period: Duration, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(period);
        if let Err(e) = ctrl.lock().unwrap().read_reg(reg::CCP) {
            log::warn!("heartbeat failed: {e:#}");
        }
    }
}

/// One frame as the receiver got it.
#[derive(Debug, Clone)]
pub struct ReceivedFrame {
    pub block_id: u64,
    pub payload_type: u16,
    pub timestamp: u64,
    pub payload: Vec<u8>,
    pub complete: bool,
    pub packets: usize,
    pub resent: usize,
    /// Host time of the first and the last packet.
    pub first_ns: u64,
    pub last_ns: u64,
}

impl ReceivedFrame {
    /// Whether the block is an H.264 block.
    pub fn is_h264(&self) -> bool {
        self.payload_type & !PAYLOAD_TYPE_EXTENDED_CHUNK == PAYLOAD_TYPE_H264
    }

    /// The frame bytes, JPEG or H.264: the first chunk, or the whole payload with no chunks.
    /// With chunks, the bytes can end with up to 3 bytes of padding.
    pub fn data(&self) -> &[u8] {
        let id = if self.is_h264() {
            chunk::ID_H264
        } else {
            chunk::ID_JPEG
        };
        if self.payload_type & PAYLOAD_TYPE_EXTENDED_CHUNK != 0 {
            gvsp::parse_chunks(&self.payload)
                .and_then(|c| c.into_iter().find(|(i, _)| *i == id))
                .map(|(_, d)| d)
                .unwrap_or(&[])
        } else {
            &self.payload
        }
    }

    /// The JPEG bytes of a JPEG block. The same as [`ReceivedFrame::data`].
    pub fn jpeg(&self) -> &[u8] {
        self.data()
    }

    pub fn chunk(&self, id: u32) -> Option<&[u8]> {
        if self.payload_type & PAYLOAD_TYPE_EXTENDED_CHUNK == 0 {
            return None;
        }
        gvsp::parse_chunks(&self.payload)?
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, d)| d)
    }

    pub fn chunk_u64(&self, id: u32) -> Option<u64> {
        let d = self.chunk(id)?;
        Some(match d.len() {
            8 => u64::from_be_bytes(d.try_into().ok()?),
            4 => u32::from_be_bytes(d.try_into().ok()?) as u64,
            _ => return None,
        })
    }

    pub fn chunk_f64(&self, id: u32) -> Option<f64> {
        Some(f64::from_bits(self.chunk_u64(id)?))
    }
}

struct Partial {
    payload_type: u16,
    timestamp: u64,
    size: usize,
    data: BTreeMap<u32, Vec<u8>>,
    trailer_id: Option<u32>,
    have_leader: bool,
    resent: usize,
    asked: bool,
    first_ns: u64,
    last_ns: u64,
    deadline: Option<Instant>,
}

impl Partial {
    fn missing(&self) -> Vec<u32> {
        let Some(t) = self.trailer_id else {
            return vec![];
        };
        let mut m: Vec<u32> = (1..t).filter(|i| !self.data.contains_key(i)).collect();
        if !self.have_leader {
            m.insert(0, 0);
        }
        m
    }

    fn assemble(self, block_id: u64) -> ReceivedFrame {
        let complete = self.have_leader && self.trailer_id.is_some() && self.missing().is_empty();
        let packets = self.data.len();
        let mut payload = Vec::with_capacity(self.size);
        for (_, d) in self.data {
            payload.extend_from_slice(&d);
        }
        let mut f = ReceivedFrame {
            block_id,
            payload_type: self.payload_type,
            timestamp: self.timestamp,
            complete: complete && payload.len() == self.size,
            payload,
            packets,
            resent: self.resent,
            first_ns: self.first_ns,
            last_ns: self.last_ns,
        };
        // The H.264 leader has no timestamp: take it from ChunkTimestamp.
        if f.is_h264() {
            f.timestamp = f.chunk_u64(chunk::ID_TIMESTAMP).unwrap_or(0);
        }
        f
    }
}

/// The time between two packets that keep the firewall of the host open for a stream. Windows
/// Firewall closes the way after 1 to 2 minutes with no packet (ADR-4ZE9).
const FIREWALL_PERIOD: Duration = Duration::from_secs(20);

/// Receives GVSP on one socket and puts frames together. It asks the device to resend missing
/// packets, from the stream socket, as Aravis does.
pub struct StreamReceiver {
    pub sock: UdpSocket,
    device_gvcp: SocketAddrV4,
    partial: BTreeMap<u64, Partial>,
    /// Drop the data packet with this id the first time it arrives in each block: a loss test.
    pub drop_packet: Option<u32>,
    dropped: BTreeSet<u64>,
    resend_req: u16,
    /// The port of the device that sends the stream, and when this socket last sent to it.
    stream_source: Option<(SocketAddrV4, Instant)>,
}

impl StreamReceiver {
    pub fn bind(ip: Ipv4Addr, device_gvcp: SocketAddrV4) -> Result<Self> {
        let s = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )?;
        // Linux makes a size that is too large smaller. macOS refuses it, so try a smaller one.
        for mib in [8, 4, 2, 1] {
            if s.set_recv_buffer_size(mib * 1024 * 1024).is_ok() {
                break;
            }
        }
        s.bind(&SocketAddr::V4(SocketAddrV4::new(ip, 0)).into())?;
        let sock: UdpSocket = s.into();
        crate::net::ignore_udp_connreset(&sock);
        sock.set_read_timeout(Some(Duration::from_millis(10)))?;
        Ok(Self {
            sock,
            device_gvcp,
            partial: BTreeMap::new(),
            drop_packet: None,
            dropped: BTreeSet::new(),
            resend_req: 0x8000,
            stream_source: None,
        })
    }

    /// Sends a packet to the port that the stream comes from. A firewall of the host lets the
    /// stream in as the answer to it.
    fn open_firewall(&mut self, source: SocketAddrV4, now: Instant) {
        let _ = self.sock.send_to(&[0], source);
        self.stream_source = Some((source, now));
    }

    fn keep_firewall_open(&mut self, now: Instant) {
        match self.stream_source {
            Some((source, last)) if now.duration_since(last) >= FIREWALL_PERIOD => {
                self.open_firewall(source, now);
            }
            _ => {}
        }
    }

    pub fn port(&self) -> u16 {
        self.sock.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    fn ask_resend(&mut self, block_id: u64, first: u32, last: u32) {
        self.resend_req = self.resend_req.wrapping_add(1);
        let mut p = vec![0, 0, 0, 0];
        p.extend_from_slice(&first.to_be_bytes());
        p.extend_from_slice(&last.to_be_bytes());
        p.extend_from_slice(&block_id.to_be_bytes());
        let mut c = vec![GVCP_KEY, FLAG_RESEND_EXTENDED_IDS];
        c.extend_from_slice(&cmd::PACKETRESEND.to_be_bytes());
        c.extend_from_slice(&(p.len() as u16).to_be_bytes());
        c.extend_from_slice(&self.resend_req.to_be_bytes());
        c.extend_from_slice(&p);
        let _ = self.sock.send_to(&c, self.device_gvcp);
    }

    /// Reads packets for up to `wait` and returns every frame that finished.
    pub fn poll(&mut self, wait: Duration) -> Vec<ReceivedFrame> {
        let end = Instant::now() + wait;
        let mut buf = vec![0u8; 10000];
        let mut done = Vec::new();
        loop {
            self.keep_firewall_open(Instant::now());
            if let Ok((n, _)) = self.sock.recv_from(&mut buf) {
                self.on_packet(&buf[..n], &mut done);
            }
            self.expire(&mut done);
            if Instant::now() >= end {
                break;
            }
        }
        done
    }

    fn on_packet(&mut self, d: &[u8], done: &mut Vec<ReceivedFrame>) {
        let now = monotonic_ns();
        let Some(h) = parse_header(d) else { return };
        if h.status == status::PACKET_UNAVAILABLE {
            return;
        }
        let body = &d[h.header_len..];
        let resend_mark = self.partial.get(&h.block_id).is_some_and(|p| p.asked);
        let p = self.partial.entry(h.block_id).or_insert(Partial {
            payload_type: 0,
            timestamp: 0,
            size: 0,
            data: BTreeMap::new(),
            trailer_id: None,
            have_leader: false,
            resent: 0,
            asked: false,
            first_ns: now,
            last_ns: now,
            deadline: None,
        });
        p.last_ns = now;
        if resend_mark {
            p.resent += 1;
        }
        match h.format {
            GVSP_FORMAT_LEADER if body.len() >= 32 => {
                p.have_leader = true;
                p.payload_type = u16::from_be_bytes([body[2], body[3]]);
                if p.payload_type & !PAYLOAD_TYPE_EXTENDED_CHUNK == PAYLOAD_TYPE_H264 {
                    // The H.264 leader: payload data size at 4, no timestamp.
                    p.size = u64::from_be_bytes(body[4..12].try_into().unwrap()) as usize;
                } else {
                    p.timestamp = u64::from_be_bytes(body[4..12].try_into().unwrap());
                    p.size = u64::from_be_bytes(body[12..20].try_into().unwrap()) as usize;
                }
            }
            GVSP_FORMAT_PAYLOAD => {
                if self.drop_packet == Some(h.packet_id) && self.dropped.insert(h.block_id) {
                    return;
                }
                p.data.insert(h.packet_id, body.to_vec());
            }
            GVSP_FORMAT_TRAILER => {
                p.trailer_id = Some(h.packet_id);
            }
            _ => {}
        }
        if p.trailer_id.is_some() {
            let missing = p.missing();
            if missing.is_empty() && p.have_leader {
                let p = self.partial.remove(&h.block_id).unwrap();
                done.push(p.assemble(h.block_id));
            } else if !p.asked {
                p.asked = true;
                p.deadline = Some(Instant::now() + Duration::from_millis(100));
                let (first, last) = (missing[0], *missing.last().unwrap());
                self.ask_resend(h.block_id, first, last);
            }
        }
    }

    fn expire(&mut self, done: &mut Vec<ReceivedFrame>) {
        let now = Instant::now();
        let old: Vec<u64> = self
            .partial
            .iter()
            .filter(|(_, p)| p.deadline.is_some_and(|d| d < now))
            .map(|(k, _)| *k)
            .collect();
        for k in old {
            let p = self.partial.remove(&k).unwrap();
            done.push(p.assemble(k));
        }
        // A block with no trailer that is far behind the newest block is lost.
        if let Some(&newest) = self.partial.keys().last() {
            let stale: Vec<u64> = self
                .partial
                .keys()
                .copied()
                .filter(|k| *k + 8 < newest)
                .collect();
            for k in stale {
                let p = self.partial.remove(&k).unwrap();
                done.push(p.assemble(k));
            }
        }
    }
}

/// Sets up one stream channel of the bridge to send to `rx` and runs the packet size test.
/// Returns the packet size that passed.
pub fn negotiate_packet_size(
    ctrl: &mut Controller,
    channel: usize,
    rx: &mut StreamReceiver,
    sizes: &[u32],
) -> Result<u32> {
    let base = reg::STREAM_CHANNEL_BASE + channel as u32 * reg::STREAM_CHANNEL_STRIDE;
    let ip = ctrl.local_ip()?;
    ctrl.write_reg(base + reg::SC_DEST_ADDRESS, u32::from(ip))?;
    ctrl.write_reg(base + reg::SC_PORT, rx.port() as u32)?;
    if let Ok(port @ 1..) = ctrl.read_reg(base + reg::SC_SOURCE_PORT) {
        let source = SocketAddrV4::new(*ctrl.device.ip(), port as u16);
        rx.open_firewall(source, Instant::now());
    }
    let mut buf = vec![0u8; 10000];
    for &size in sizes {
        ctrl.write_reg(
            base + reg::SC_PACKET_SIZE,
            SCPS_FIRE_TEST_PACKET | SCPS_DO_NOT_FRAGMENT | size,
        )?;
        rx.sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let end = Instant::now() + Duration::from_millis(200);
        while Instant::now() < end {
            if let Ok((n, _)) = rx.sock.recv_from(&mut buf) {
                if n == size as usize - IP_UDP_OVERHEAD {
                    ctrl.write_reg(base + reg::SC_PACKET_SIZE, SCPS_DO_NOT_FRAGMENT | size)?;
                    rx.sock.set_read_timeout(Some(Duration::from_millis(10)))?;
                    return Ok(size);
                }
            } else {
                break;
            }
        }
    }
    rx.sock.set_read_timeout(Some(Duration::from_millis(10)))?;
    bail!("no test packet arrived for sizes {sizes:?}")
}

/// Turns on chunk mode with each standard chunk.
pub fn enable_chunks(ctrl: &mut Controller, uvc_debug: bool) -> Result<()> {
    ctrl.write_reg(feat::CHUNK_MODE_ACTIVE, 1)?;
    for sel in 0..chunk::COUNT {
        let on = sel != chunk::SEL_UVC_DEBUG || uvc_debug;
        ctrl.write_reg(feat::CHUNK_ENABLE_BASE + 4 * sel as u32, on as u32)?;
    }
    Ok(())
}

pub fn source_reg(source: usize, off: u32) -> u32 {
    feat::SOURCE_BASE + source as u32 * feat::SOURCE_STRIDE + off
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gev::gvcp::{ack, parse_command};

    /// Answers a GVCP command with the given status.
    fn fake_ack(cmd_bytes: &[u8], status: u16, payload: &[u8]) -> Option<Vec<u8>> {
        let c = parse_command(cmd_bytes)?;
        Some(ack(status, c.command + 1, c.req_id, payload))
    }

    #[test]
    fn latch_fit_recovers_offset_and_drift() {
        // host = 1000 + 1.00001 * device, with noise on the slow samples.
        let mut s = Vec::new();
        for i in 0..50u64 {
            let device = i * 100_000_000;
            let host = 1000.0 + 1.000_01 * device as f64;
            let rtt = if i % 3 == 0 { 400_000 } else { 50_000 };
            let skew = if i % 3 == 0 { 150_000.0 } else { 0.0 };
            let mid = host + skew;
            s.push(LatchSample {
                t0: (mid - rtt as f64 / 2.0) as u64,
                t1: (mid + rtt as f64 / 2.0) as u64,
                device,
            });
        }
        let (a, b, rms) = fit_latch(&s, 0.5).unwrap();
        assert!((b - 1.000_01).abs() < 1e-9, "{b}");
        assert!((a - 1000.0).abs() < 2.0, "{a}");
        assert!(rms < 2.0);
    }

    #[test]
    fn the_stream_port_is_opened_and_an_error_gives_the_control_back() {
        let device = UdpSocket::bind("127.0.0.1:0").unwrap();
        let source = UdpSocket::bind("127.0.0.1:0").unwrap();
        source
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let SocketAddr::V4(addr) = device.local_addr().unwrap() else {
            unreachable!()
        };
        let source_port = source.local_addr().unwrap().port() as u32;
        // The device answers each command, and stops when CCP becomes 0. It sends no test packet.
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                let (n, from) = device.recv_from(&mut buf).unwrap();
                let ack = fake_ack(&buf[..n], 0, &source_port.to_be_bytes()).unwrap();
                device.send_to(&ack, from).unwrap();
                if buf[2..4] == cmd::WRITEREG.to_be_bytes()
                    && buf[8..12] == reg::CCP.to_be_bytes()
                    && buf[12..16] == [0; 4]
                {
                    return;
                }
            }
        });
        let mut c = Controller::connect(addr).unwrap();
        c.take_control(false).unwrap();
        let mut rx = StreamReceiver::bind(Ipv4Addr::LOCALHOST, addr).unwrap();
        assert!(negotiate_packet_size(&mut c, 0, &mut rx, &[1500]).is_err());
        let (_, from) = source.recv_from(&mut [0u8; 16]).unwrap();
        assert_eq!(from.port(), rx.port());
        // The same packet goes again after the period, and not before.
        rx.keep_firewall_open(Instant::now());
        source.set_nonblocking(true).unwrap();
        assert!(source.recv_from(&mut [0u8; 16]).is_err());
        source.set_nonblocking(false).unwrap();
        rx.keep_firewall_open(Instant::now() + FIREWALL_PERIOD);
        assert_eq!(source.recv_from(&mut [0u8; 16]).unwrap().1, from);
        drop(c);
        server.join().unwrap();
    }
}
