//! The GVCP control server (spec section 5).
//!
//! One thread reads commands from the UDP socket, answers them under the device mutex, and then
//! hands the [`Effect`]s of the writes to a [`StreamControl`]. Heartbeats are checked between
//! packets: when the controller is silent for longer than the heartbeat timeout, control is
//! released and each stream stops.
//!
//! The GVCP handling follows viva-genicam, crates/viva-fake-gige/src/gvcp_server.rs, at commit
//! dc461feb6fe6b5231eed8d85e7d725a791986655 (Copyright (c) 2025 Vitaly Vorobyev, MIT licence),
//! rewritten for several stream channels. See LICENSES/viva-genicam-MIT.txt.

use std::io;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::consts::*;
use super::regs::{DeviceState, Effect};
use crate::clock::monotonic_ns;

/// The most registers in one READREG or WRITEREG, and the most bytes in one READMEM
/// (GVCP limits a packet to 576 bytes).
pub const MAX_READREG: usize = 135;
pub const MAX_READMEM: usize = 536;

/// What the GVCP server asks of the stream side.
pub trait StreamControl: Send + Sync {
    /// Called after a write, without the device lock.
    fn apply(&self, state: &Arc<Mutex<DeviceState>>, effects: Vec<Effect>);
    /// A PACKETRESEND. `from` is the UDP source of the request; the stream with that
    /// destination gets the request. `channel` is the index field, which Aravis leaves at 0.
    fn resend(&self, from: SocketAddrV4, channel: u16, block_id: u64, first: u32, last: u32);
}

/// A parsed GVCP command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command<'a> {
    pub flags: u8,
    pub command: u16,
    pub req_id: u16,
    pub payload: &'a [u8],
}

/// Parses a GVCP command header. A packet that is not a command returns `None`.
pub fn parse_command(d: &[u8]) -> Option<Command<'_>> {
    if d.len() < 8 || d[0] != GVCP_KEY {
        return None;
    }
    let len = u16::from_be_bytes([d[4], d[5]]) as usize;
    if d.len() < 8 + len {
        return None;
    }
    Some(Command {
        flags: d[1],
        command: u16::from_be_bytes([d[2], d[3]]),
        req_id: u16::from_be_bytes([d[6], d[7]]),
        payload: &d[8..8 + len],
    })
}

/// Builds an acknowledge.
pub fn ack(status: u16, ack_cmd: u16, req_id: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + payload.len());
    v.extend_from_slice(&status.to_be_bytes());
    v.extend_from_slice(&ack_cmd.to_be_bytes());
    v.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    v.extend_from_slice(&req_id.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

/// A parsed PACKETRESEND.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResendRequest {
    pub channel: u16,
    pub block_id: u64,
    pub first: u32,
    pub last: u32,
}

pub fn parse_resend(flags: u8, p: &[u8]) -> Option<ResendRequest> {
    let u32_at = |o: usize| u32::from_be_bytes(p[o..o + 4].try_into().unwrap());
    if flags & FLAG_RESEND_EXTENDED_IDS != 0 {
        if p.len() < 20 {
            return None;
        }
        Some(ResendRequest {
            channel: u16::from_be_bytes([p[0], p[1]]),
            first: u32_at(4),
            last: u32_at(8),
            block_id: u64::from_be_bytes(p[12..20].try_into().unwrap()),
        })
    } else {
        if p.len() < 12 {
            return None;
        }
        Some(ResendRequest {
            channel: u16::from_be_bytes([p[0], p[1]]),
            block_id: u16::from_be_bytes([p[2], p[3]]) as u64,
            first: u32_at(4) & 0x00FF_FFFF,
            last: u32_at(8) & 0x00FF_FFFF,
        })
    }
}

/// The answer to one command: an acknowledge to send, and effects to apply.
#[derive(Debug, Default)]
pub struct Outcome {
    pub reply: Option<Vec<u8>>,
    pub effects: Vec<Effect>,
    pub resend: Option<ResendRequest>,
}

/// Handles one datagram. `rx_monotonic_ns` is when the kernel got it. This function does not
/// do I/O, so the tests call it directly.
pub fn handle(
    state: &mut DeviceState,
    from: SocketAddrV4,
    data: &[u8],
    rx_monotonic_ns: u64,
) -> Outcome {
    let Some(c) = parse_command(data) else {
        return Outcome::default();
    };
    if state.is_controller(from) {
        state.last_controller_packet = Instant::now();
    }
    let wants_ack = c.flags & FLAG_ACK_REQUIRED != 0;
    let mut out = Outcome::default();
    let reply =
        |status: u16, payload: &[u8]| ack(status, c.command.wrapping_add(1), c.req_id, payload);

    match c.command {
        cmd::DISCOVERY => {
            out.reply = Some(ack(
                status::SUCCESS,
                cmd::DISCOVERY_ACK,
                c.req_id,
                &state.discovery_data(),
            ));
            return out;
        }
        cmd::PACKETRESEND => {
            if state.packet_resend {
                out.resend = parse_resend(c.flags, c.payload);
            }
            return out;
        }
        cmd::READREG => {
            let n = c.payload.len() / 4;
            if n == 0 || n > MAX_READREG || c.payload.len() % 4 != 0 {
                out.reply = Some(reply(status::INVALID_PARAMETER, &[]));
            } else if !state.may_read(from) {
                out.reply = Some(reply(status::ACCESS_DENIED, &[]));
            } else {
                let mut values = Vec::with_capacity(c.payload.len());
                let mut st = status::SUCCESS;
                for w in c.payload.chunks(4) {
                    let addr = u32::from_be_bytes(w.try_into().unwrap());
                    if addr % 4 != 0 {
                        st = status::BAD_ALIGNMENT;
                        break;
                    }
                    match state.read_u32(addr) {
                        Ok(v) => values.extend_from_slice(&v.to_be_bytes()),
                        Err(e) => {
                            st = e;
                            break;
                        }
                    }
                }
                out.reply = Some(reply(st, &values));
            }
        }
        cmd::WRITEREG => {
            let n = c.payload.len() / 8;
            if n == 0 || n > MAX_READREG || c.payload.len() % 8 != 0 {
                out.reply = Some(reply(status::INVALID_PARAMETER, &[0, 0, 0, 0]));
            } else {
                let mut done: u16 = 0;
                let mut st = status::SUCCESS;
                for w in c.payload.chunks(8) {
                    let addr = u32::from_be_bytes(w[0..4].try_into().unwrap());
                    let v = u32::from_be_bytes(w[4..8].try_into().unwrap());
                    let r = if addr == reg::CCP {
                        write_ccp(state, from, v)
                    } else if addr % 4 != 0 {
                        Err(status::BAD_ALIGNMENT)
                    } else if !state.may_write(from) {
                        Err(status::ACCESS_DENIED)
                    } else {
                        state.write_u32(addr, v, rx_monotonic_ns)
                    };
                    match r {
                        Ok(e) => {
                            done += 1;
                            for x in e {
                                if !out.effects.contains(&x) {
                                    out.effects.push(x);
                                }
                            }
                        }
                        Err(e) => {
                            st = e;
                            break;
                        }
                    }
                }
                let mut p = vec![0, 0];
                p.extend_from_slice(&done.to_be_bytes());
                out.reply = Some(reply(st, &p));
            }
        }
        cmd::READMEM => {
            if c.payload.len() < 8 {
                out.reply = Some(reply(status::INVALID_PARAMETER, &[]));
            } else {
                let addr = u32::from_be_bytes(c.payload[0..4].try_into().unwrap());
                let count = u16::from_be_bytes([c.payload[6], c.payload[7]]) as usize;
                if count == 0 || count > MAX_READMEM || count % 4 != 0 {
                    out.reply = Some(reply(status::INVALID_PARAMETER, &addr.to_be_bytes()));
                } else if !state.may_read(from) {
                    out.reply = Some(reply(status::ACCESS_DENIED, &addr.to_be_bytes()));
                } else {
                    match state.read_mem(addr, count) {
                        Ok(data) => {
                            let mut p = addr.to_be_bytes().to_vec();
                            p.extend_from_slice(&data);
                            out.reply = Some(reply(status::SUCCESS, &p));
                        }
                        Err(e) => out.reply = Some(reply(e, &addr.to_be_bytes())),
                    }
                }
            }
        }
        cmd::WRITEMEM => {
            if c.payload.len() < 8 || (c.payload.len() - 4) > MAX_READMEM {
                out.reply = Some(reply(status::INVALID_PARAMETER, &[0, 0, 0, 0]));
            } else {
                let addr = u32::from_be_bytes(c.payload[0..4].try_into().unwrap());
                let data = &c.payload[4..];
                let r = if !state.may_write(from) {
                    Err(status::ACCESS_DENIED)
                } else if addr <= reg::CCP && addr as usize + data.len() > reg::CCP as usize {
                    // CCP changes only through WRITEREG.
                    Err(status::ACCESS_DENIED)
                } else {
                    state.write_mem(addr, data, rx_monotonic_ns, &mut out.effects)
                };
                let (st, written) = match r {
                    Ok(()) => (status::SUCCESS, data.len() as u16),
                    Err(e) => (e, 0),
                };
                let mut p = vec![0, 0];
                p.extend_from_slice(&written.to_be_bytes());
                out.reply = Some(reply(st, &p));
            }
        }
        _ => {
            out.reply = Some(reply(status::NOT_IMPLEMENTED, &[]));
        }
    }
    if !wants_ack {
        out.reply = None;
    }
    out
}

/// A write to the CCP register.
fn write_ccp(state: &mut DeviceState, from: SocketAddrV4, v: u32) -> Result<Vec<Effect>, u16> {
    let wants = v & (CCP_CONTROL | CCP_EXCLUSIVE) != 0;
    match state.controller {
        Some((c, _)) if c != from => Err(status::ACCESS_DENIED),
        Some(_) if !wants => Ok(state.release_control()),
        _ if !wants => Ok(vec![]),
        _ => {
            let fresh = state.controller.is_none();
            state.controller = Some((from, v & CCP_EXCLUSIVE != 0));
            state.primary_app = Some(from);
            state.last_controller_packet = Instant::now();
            if fresh {
                log::info!("control taken by {from}");
            }
            Ok(vec![])
        }
    }
}

/// Checks the heartbeat. Returns the effects of a release when the controller timed out.
pub fn check_heartbeat(state: &mut DeviceState, now: Instant) -> Vec<Effect> {
    if let Some((c, _)) = state.controller {
        let timeout = Duration::from_millis(state.heartbeat_timeout_ms as u64);
        if now.duration_since(state.last_controller_packet) > timeout {
            log::warn!("heartbeat timeout: control by {c} released");
            return state.release_control();
        }
    }
    vec![]
}

/// The GVCP server: a socket, the device and the stream side.
pub struct GvcpServer {
    socket: UdpSocket,
    state: Arc<Mutex<DeviceState>>,
    streams: Arc<dyn StreamControl>,
    stop: Arc<AtomicBool>,
}

/// Binds the GVCP socket on `bind` (port 0 lets the system choose, for tests).
pub fn bind(bind: SocketAddrV4) -> io::Result<UdpSocket> {
    let sock = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )?;
    sock.set_reuse_address(true)?;
    sock.set_broadcast(true)?;
    sock.bind(&SocketAddr::V4(bind).into())?;
    let socket: UdpSocket = sock.into();
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    enable_rx_timestamps(&socket);
    Ok(socket)
}

impl GvcpServer {
    /// A server on a socket of [`bind`].
    pub fn new(
        socket: UdpSocket,
        state: Arc<Mutex<DeviceState>>,
        streams: Arc<dyn StreamControl>,
    ) -> Self {
        Self {
            socket,
            state,
            streams,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn local_addr(&self) -> io::Result<SocketAddrV4> {
        match self.socket.local_addr()? {
            SocketAddr::V4(a) => Ok(a),
            SocketAddr::V6(_) => Err(io::Error::other("IPv6 socket")),
        }
    }

    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// Runs until the stop flag is set.
    pub fn run(&self) {
        let mut buf = [0u8; 2048];
        while !self.stop.load(Ordering::Relaxed) {
            match recv_with_timestamp(&self.socket, &mut buf) {
                Ok((n, from, rx_ns)) => {
                    let SocketAddr::V4(from) = from else { continue };
                    let outcome = {
                        let mut st = self.state.lock().unwrap();
                        handle(&mut st, from, &buf[..n], rx_ns)
                    };
                    if let Some(r) = &outcome.reply {
                        if let Err(e) = self.socket.send_to(r, from) {
                            log::warn!("GVCP reply to {from} failed: {e}");
                        }
                    }
                    if let Some(rq) = outcome.resend {
                        self.streams
                            .resend(from, rq.channel, rq.block_id, rq.first, rq.last);
                    }
                    if !outcome.effects.is_empty() {
                        self.streams.apply(&self.state, outcome.effects);
                    }
                }
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        || e.kind() == io::ErrorKind::TimedOut => {}
                Err(e) => {
                    log::warn!("GVCP receive failed: {e}");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let effects = {
                let mut st = self.state.lock().unwrap();
                check_heartbeat(&mut st, Instant::now())
            };
            if !effects.is_empty() {
                self.streams.apply(&self.state, effects);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn enable_rx_timestamps(socket: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let on: libc::c_int = 1;
    // SAFETY: setsockopt with a valid fd and an int option.
    let r = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TIMESTAMPNS,
            &on as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if r != 0 {
        log::warn!(
            "SO_TIMESTAMPNS is not available: {}. The latch uses the userspace time.",
            io::Error::last_os_error()
        );
    }
}

/// Receives one datagram with its kernel receive time, as CLOCK_MONOTONIC nanoseconds. When the
/// kernel gives no timestamp, the time is the userspace time.
#[cfg(target_os = "linux")]
pub fn recv_with_timestamp(
    socket: &UdpSocket,
    buf: &mut [u8],
) -> io::Result<(usize, SocketAddr, u64)> {
    use crate::clock::realtime_to_monotonic;
    use std::os::fd::AsRawFd;
    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr() as *mut libc::c_void,
        iov_len: buf.len(),
    };
    let mut cbuf = [0u8; 128];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_name = &mut addr as *mut _ as *mut libc::c_void;
    msg.msg_namelen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cbuf.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = cbuf.len() as _;
    // SAFETY: msg points at live buffers for the duration of the call.
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut msg, 0) };
    let user_ns = monotonic_ns();
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut rx_ns = user_ns;
    // SAFETY: the CMSG macros walk the control buffer that the kernel filled.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_TIMESTAMPNS {
                let ts = std::ptr::read_unaligned(libc::CMSG_DATA(c) as *const libc::timespec);
                let real = ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64;
                let mono = realtime_to_monotonic(real);
                // A kernel time can only be earlier than now. Keep it if it is sane.
                if mono <= user_ns && user_ns - mono < 1_000_000_000 {
                    rx_ns = mono;
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    let ip = std::net::Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
    let port = u16::from_be(addr.sin_port);
    Ok((
        n as usize,
        SocketAddr::V4(SocketAddrV4::new(ip, port)),
        rx_ns,
    ))
}

/// Other systems: no kernel receive time. The latch uses the userspace time (spec section 6).
#[cfg(not(target_os = "linux"))]
fn enable_rx_timestamps(socket: &UdpSocket) {
    crate::net::ignore_udp_connreset(socket);
    log::info!("the timestamp latch uses the userspace receive time on this system");
}

/// Receives one datagram with the time that the call returned, on the device clock.
#[cfg(not(target_os = "linux"))]
pub fn recv_with_timestamp(
    socket: &UdpSocket,
    buf: &mut [u8],
) -> io::Result<(usize, SocketAddr, u64)> {
    let (n, from) = socket.recv_from(buf)?;
    Ok((n, from, monotonic_ns()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gev::regs::feat;
    use crate::gev::regs::tests::sample_state;

    fn command(cmd: u16, req: u16, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![GVCP_KEY, FLAG_ACK_REQUIRED];
        v.extend_from_slice(&cmd.to_be_bytes());
        v.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        v.extend_from_slice(&req.to_be_bytes());
        v.extend_from_slice(payload);
        v
    }

    fn writereg(addr: u32, v: u32) -> Vec<u8> {
        let mut p = addr.to_be_bytes().to_vec();
        p.extend_from_slice(&v.to_be_bytes());
        command(cmd::WRITEREG, 7, &p)
    }

    fn status_of(r: &[u8]) -> u16 {
        u16::from_be_bytes([r[0], r[1]])
    }

    const A: &str = "192.0.2.2:40000";
    const B: &str = "192.0.2.3:40000";

    #[test]
    fn discovery_ack_carries_the_bootstrap_block() {
        let mut s = sample_state(2);
        let o = handle(
            &mut s,
            A.parse().unwrap(),
            &command(cmd::DISCOVERY, 1, &[]),
            0,
        );
        let r = o.reply.unwrap();
        assert_eq!(&r[2..4], &cmd::DISCOVERY_ACK.to_be_bytes());
        assert_eq!(r.len(), 8 + 0xF8);
        assert_eq!(&r[6..8], &[0, 1]);
    }

    #[test]
    fn a_writemem_that_fails_keeps_the_effects_of_the_registers_before() {
        let mut s = sample_state(1);
        let a = A.parse().unwrap();
        handle(&mut s, a, &writereg(reg::CCP, CCP_CONTROL), 0);
        // AcquisitionStart = 1, AcquisitionStop = 0, then the read-only ImageCompressionMode.
        let mut p = (feat::SOURCE_BASE + feat::ACQUISITION_START)
            .to_be_bytes()
            .to_vec();
        for v in [1u32, 0, 0] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        let o = handle(&mut s, a, &command(cmd::WRITEMEM, 8, &p), 0);
        assert_eq!(status_of(&o.reply.unwrap()), status::WRITE_PROTECT);
        assert!(s.sources[0].acquiring);
        assert_eq!(o.effects, vec![Effect::StartAcquisition(0)]);
    }

    #[test]
    fn exclusive_control_blocks_other_applications() {
        let mut s = sample_state(1);
        let a = A.parse().unwrap();
        let b = B.parse().unwrap();
        let r = handle(&mut s, a, &writereg(reg::CCP, CCP_EXCLUSIVE), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::SUCCESS);
        // B can neither take control, nor write, nor read under exclusive access.
        let r = handle(&mut s, b, &writereg(reg::CCP, CCP_CONTROL), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::ACCESS_DENIED);
        let r = handle(&mut s, b, &writereg(reg::HEARTBEAT_TIMEOUT, 5000), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::ACCESS_DENIED);
        let r = handle(
            &mut s,
            b,
            &command(cmd::READREG, 2, &reg::CCP.to_be_bytes()),
            0,
        )
        .reply
        .unwrap();
        assert_eq!(status_of(&r), status::ACCESS_DENIED);
        // A releases; B takes control.
        handle(&mut s, a, &writereg(reg::CCP, 0), 0);
        let r = handle(&mut s, b, &writereg(reg::CCP, CCP_CONTROL), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::SUCCESS);
    }

    #[test]
    fn heartbeat_timeout_releases_control_and_stops_streams() {
        let mut s = sample_state(1);
        let a = A.parse().unwrap();
        handle(&mut s, a, &writereg(reg::CCP, CCP_CONTROL), 0);
        handle(&mut s, a, &writereg(reg::HEARTBEAT_TIMEOUT, 500), 0);
        handle(
            &mut s,
            a,
            &writereg(feat::SOURCE_BASE + feat::ACQUISITION_START, 1),
            0,
        );
        assert!(check_heartbeat(&mut s, Instant::now()).is_empty());
        let later = Instant::now() + Duration::from_millis(600);
        let e = check_heartbeat(&mut s, later);
        assert!(e.contains(&Effect::ControlReleased));
        assert!(e.contains(&Effect::StopAcquisition(0)));
        assert!(s.controller.is_none());
    }

    #[test]
    fn readreg_reads_several_and_stops_at_a_bad_address() {
        let mut s = sample_state(2);
        let mut p = Vec::new();
        for a in [
            reg::NUM_STREAM_CHANNELS,
            reg::TICK_FREQUENCY_LOW,
            0x0000_0FF0,
            reg::VERSION,
        ] {
            p.extend_from_slice(&a.to_be_bytes());
        }
        let r = handle(&mut s, A.parse().unwrap(), &command(cmd::READREG, 3, &p), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::INVALID_ADDRESS);
        assert_eq!(&r[2..4], &cmd::READREG_ACK.to_be_bytes());
        assert_eq!(&r[8..12], &2u32.to_be_bytes());
        assert_eq!(&r[12..16], &1_000_000_000u32.to_be_bytes());
        assert_eq!(r.len(), 16);
    }

    #[test]
    fn readmem_reads_the_xml_url_and_writemem_writes_the_user_name() {
        let mut s = sample_state(1);
        s.set_xml(b"<x/>".to_vec(), "bridge.xml");
        let a = A.parse().unwrap();
        let mut p = reg::XML_URL_0.to_be_bytes().to_vec();
        p.extend_from_slice(&[0, 0, 0, 64]);
        let r = handle(&mut s, a, &command(cmd::READMEM, 4, &p), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::SUCCESS);
        assert_eq!(&r[8..12], &reg::XML_URL_0.to_be_bytes());
        assert!(r[12..].starts_with(b"Local:bridge.xml;100000;4"));
        let mut p = reg::USER_DEFINED_NAME.to_be_bytes().to_vec();
        p.extend_from_slice(b"rig1\0\0\0\0");
        let r = handle(&mut s, a, &command(cmd::WRITEMEM, 5, &p), 0)
            .reply
            .unwrap();
        assert_eq!(status_of(&r), status::SUCCESS);
        assert_eq!(&r[8..12], &[0, 0, 0, 8]);
        assert_eq!(s.identity.user_name, "rig1");
    }

    #[test]
    fn writereg_reports_the_index_of_the_failure() {
        let mut s = sample_state(1);
        let mut p = Vec::new();
        for (a, v) in [(reg::HEARTBEAT_TIMEOUT, 4000u32), (reg::VERSION, 1)] {
            p.extend_from_slice(&a.to_be_bytes());
            p.extend_from_slice(&v.to_be_bytes());
        }
        let r = handle(
            &mut s,
            A.parse().unwrap(),
            &command(cmd::WRITEREG, 6, &p),
            0,
        )
        .reply
        .unwrap();
        assert_eq!(status_of(&r), status::WRITE_PROTECT);
        assert_eq!(&r[8..12], &[0, 0, 0, 1]);
        assert_eq!(s.heartbeat_timeout_ms, 4000);
    }

    #[test]
    fn the_latch_uses_the_receive_time() {
        let mut s = sample_state(1);
        handle(
            &mut s,
            A.parse().unwrap(),
            &writereg(reg::TIMESTAMP_CONTROL, TIMESTAMP_CONTROL_LATCH),
            123_456_789,
        );
        assert_eq!(s.latched_timestamp, 123_456_789);
    }

    #[test]
    fn resend_requests_parse_in_both_forms() {
        let mut p = vec![0, 0, 0, 0];
        p.extend_from_slice(&5u32.to_be_bytes());
        p.extend_from_slice(&9u32.to_be_bytes());
        p.extend_from_slice(&0x1_0000_0002u64.to_be_bytes());
        assert_eq!(
            parse_resend(FLAG_RESEND_EXTENDED_IDS, &p),
            Some(ResendRequest {
                channel: 0,
                block_id: 0x1_0000_0002,
                first: 5,
                last: 9
            })
        );
        let mut p = vec![0, 1, 0x12, 0x34];
        p.extend_from_slice(&0xFF00_0005u32.to_be_bytes());
        p.extend_from_slice(&6u32.to_be_bytes());
        assert_eq!(
            parse_resend(0, &p),
            Some(ResendRequest {
                channel: 1,
                block_id: 0x1234,
                first: 5,
                last: 6
            })
        );
        let mut s = sample_state(1);
        let mut c = command(cmd::PACKETRESEND, 9, &p);
        c[1] = 0;
        let o = handle(&mut s, A.parse().unwrap(), &c, 0);
        assert!(o.reply.is_none());
        assert_eq!(o.resend.unwrap().block_id, 0x1234);
    }

    #[test]
    fn unknown_commands_answer_not_implemented() {
        let mut s = sample_state(1);
        let r = handle(
            &mut s,
            A.parse().unwrap(),
            &command(cmd::ACTION, 8, &[0; 12]),
            0,
        )
        .reply
        .unwrap();
        assert_eq!(status_of(&r), status::NOT_IMPLEMENTED);
        assert_eq!(&r[2..4], &(cmd::ACTION + 1).to_be_bytes());
    }

    #[test]
    fn the_server_answers_on_a_system_chosen_port() {
        struct Nop;
        impl StreamControl for Nop {
            fn apply(&self, _: &Arc<Mutex<DeviceState>>, _: Vec<Effect>) {}
            fn resend(&self, _: SocketAddrV4, _: u16, _: u64, _: u32, _: u32) {}
        }
        let state = Arc::new(Mutex::new(sample_state(1)));
        let server = GvcpServer::new(
            bind("127.0.0.1:0".parse().unwrap()).unwrap(),
            state.clone(),
            Arc::new(Nop),
        );
        let addr = server.local_addr().unwrap();
        let stop = server.stop_handle();
        let t = std::thread::spawn(move || server.run());
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let before = monotonic_ns();
        client
            .send_to(
                &writereg(reg::TIMESTAMP_CONTROL, TIMESTAMP_CONTROL_LATCH),
                addr,
            )
            .unwrap();
        let mut buf = [0u8; 600];
        let (n, _) = client.recv_from(&mut buf).unwrap();
        let after = monotonic_ns();
        assert_eq!(status_of(&buf[..n]), status::SUCCESS);
        let latched = state.lock().unwrap().latched_timestamp;
        assert!(
            latched >= before && latched <= after,
            "{before} {latched} {after}"
        );
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
    }
}
