//! The GVSP sender of one stream channel (spec sections 5, 8 and 9).
//!
//! One thread for each channel takes frames from the 2-frame queue, builds the block (leader,
//! data packets, trailer), keeps it for resend, and sends it paced. Resend requests come from
//! the GVCP thread and are served from the kept blocks.
//!
//! The block id is the capture sequence number plus a base. The base moves up at each new
//! acquisition, so block ids keep rising on a channel: Aravis drops a block whose id is lower
//! than the last one as a late frame.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use super::consts::*;
use super::gvsp::{self, Block, BlockSpec, Chunk, H264Leader};
use super::pacing::{
    Pacer, PacingMode, SizeWindow, enable_send_times, group_len, send_group, target_rate,
};
use super::regs::{DeviceState, chunk};
use crate::clock::{monotonic_ns, sleep_until_ns};
use crate::encode::h264::{SpsInfo, sps_info};
use crate::frame::{Frame, FrameQueue, PayloadKind, SourceStats};
use crate::ptp::DeviceClock;

/// How long before the last packet of a frame the bridge takes the next frame and prepares its
/// packets. A frame of 240 kB takes approximately 0.5 ms on a small board.
const PREPARE_NS: u64 = 2_000_000;

/// The settings of one channel, copied from the device for each frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub dest: Option<SocketAddrV4>,
    pub packet_size: u32,
    pub do_not_fragment: bool,
    pub packet_delay_ticks: u32,
    pub chunk_mode: bool,
    pub chunk_enable: [bool; chunk::COUNT],
    pub pixel_format: u32,
    pub clock: DeviceClock,
    pub fps: f64,
    /// The throughput limit of the device in bits per second. `None` when it is off.
    pub throughput_limit: Option<u32>,
}

impl Snapshot {
    pub fn read(state: &DeviceState, index: usize) -> Self {
        let c = &state.channels[index];
        let s = &state.sources[index];
        Self {
            dest: c.destination(),
            packet_size: c.packet_size,
            do_not_fragment: c.do_not_fragment,
            packet_delay_ticks: c.packet_delay,
            chunk_mode: state.chunk_mode_active,
            chunk_enable: state.chunk_enable,
            pixel_format: s.pixel_format,
            clock: state.clock,
            fps: s.fps,
            throughput_limit: state
                .throughput_limit_on
                .then_some(state.throughput_limit_bps),
        }
    }
}

/// The payload of one block, and the leader fields that go with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltPayload {
    pub payload: Vec<u8>,
    pub payload_type: u16,
    pub chunk_layout_id: u32,
    /// The H.264 leader fields, for an H.264 frame.
    pub h264: Option<H264Leader>,
}

/// Builds the payload of a frame: the frame bytes alone, or a chunk payload with the frame
/// bytes as the first chunk. A JPEG frame uses payload type JPEG, and an H.264 frame payload
/// type H.264 with the leader fields of its SPS (spec `phase2-csi.md`, section 4).
///
/// `last_sps` holds the last SPS of the stream: with a GOP above 1, only the key frames have one.
pub fn build_payload(
    frame: &Frame,
    snap: &Snapshot,
    last_sps: &mut Option<SpsInfo>,
) -> BuiltPayload {
    let (base_type, data_chunk_id, h264) = match frame.kind {
        PayloadKind::Jpeg => (PAYLOAD_TYPE_JPEG, chunk::ID_JPEG, None),
        PayloadKind::H264 => {
            *last_sps = sps_info(&frame.data).or(*last_sps);
            let info = *last_sps;
            (
                PAYLOAD_TYPE_H264,
                chunk::ID_H264,
                Some(H264Leader {
                    profile_idc: info.map(|i| i.profile_idc).unwrap_or(0),
                    constraint_flags: info.map(|i| i.constraint_flags).unwrap_or(0),
                    level_idc: info.map(|i| i.level_idc).unwrap_or(0),
                }),
            )
        }
    };
    if !snap.chunk_mode {
        return BuiltPayload {
            payload: frame.data.clone(),
            payload_type: base_type,
            chunk_layout_id: 0,
            h264,
        };
    }
    let ticks = snap.clock.at(frame.timestamp_ns);
    let mut chunks = Vec::new();
    let mut layout = 0u32;
    let en = &snap.chunk_enable;
    if en[chunk::SEL_TIMESTAMP] {
        layout |= 1 << chunk::SEL_TIMESTAMP;
        chunks.push(Chunk {
            id: chunk::ID_TIMESTAMP,
            data: ticks.to_be_bytes().to_vec(),
        });
    }
    if en[chunk::SEL_EXPOSURE_TIME] {
        layout |= 1 << chunk::SEL_EXPOSURE_TIME;
        chunks.push(Chunk {
            id: chunk::ID_EXPOSURE_TIME,
            data: frame.exposure_us.to_bits().to_be_bytes().to_vec(),
        });
    }
    if en[chunk::SEL_GAIN] {
        layout |= 1 << chunk::SEL_GAIN;
        chunks.push(Chunk {
            id: chunk::ID_GAIN,
            data: frame.gain.to_bits().to_be_bytes().to_vec(),
        });
    }
    if en[chunk::SEL_TIMESTAMP_SOURCE] {
        layout |= 1 << chunk::SEL_TIMESTAMP_SOURCE;
        chunks.push(Chunk {
            id: chunk::ID_TIMESTAMP_SOURCE,
            data: (frame.timestamp_source as u32).to_be_bytes().to_vec(),
        });
    }
    if en[chunk::SEL_UVC_DEBUG] {
        layout |= 1 << chunk::SEL_UVC_DEBUG;
        let d = frame.uvc_debug.unwrap_or_default();
        let mut data = Vec::with_capacity(12);
        data.extend_from_slice(&d.pts.to_be_bytes());
        data.extend_from_slice(&d.scr_stc.to_be_bytes());
        data.extend_from_slice(&(d.scr_sof as u32).to_be_bytes());
        chunks.push(Chunk {
            id: chunk::ID_UVC_DEBUG,
            data,
        });
    }
    BuiltPayload {
        payload: gvsp::chunk_payload(data_chunk_id, &frame.data, &chunks),
        payload_type: base_type | PAYLOAD_TYPE_EXTENDED_CHUNK,
        // Layout id 0 means "no chunks", so add 1.
        chunk_layout_id: layout + 1,
        h264,
    }
}

/// A block that is sent, or on its way, kept for resend.
#[derive(Clone)]
struct Kept {
    block: Arc<Block>,
    dest: SocketAddrV4,
}

/// What one channel shares between its sender thread, the GVCP thread and the app.
pub struct Channel {
    pub index: usize,
    pub socket: UdpSocket,
    pub queue: Arc<FrameQueue>,
    pub stats: Arc<SourceStats>,
    pub acquiring: AtomicBool,
    stop: AtomicBool,
    kept: Mutex<VecDeque<Kept>>,
    keep_frames: usize,
    pub kernel_pacing: bool,
    pub pacing_enabled: bool,
}

impl Channel {
    /// Opens the stream socket on `bind` (port 0: the system chooses).
    pub fn open(
        index: usize,
        bind: SocketAddrV4,
        queue: Arc<FrameQueue>,
        stats: Arc<SourceStats>,
        keep_frames: usize,
        pacing: PacingMode,
        interface_has_fq: Option<bool>,
    ) -> io::Result<Arc<Self>> {
        let sock = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )?;
        let _ = sock.set_send_buffer_size(4 * 1024 * 1024);
        sock.bind(&SocketAddr::V4(bind).into())?;
        let socket: UdpSocket = sock.into();
        crate::net::ignore_udp_connreset(&socket);
        let fq = interface_has_fq == Some(true);
        let (kernel, enabled) = match pacing {
            PacingMode::Auto => (fq, true),
            PacingMode::Fq if !super::pacing::KERNEL_PACING => {
                log::warn!("pacing = fq needs Linux: the bridge paces in userspace");
                (false, true)
            }
            PacingMode::Fq => {
                if !fq {
                    log::warn!(
                        "pacing = fq, but the interface has no fq qdisc: the kernel will not pace"
                    );
                }
                (true, true)
            }
            PacingMode::Userspace => (false, true),
            PacingMode::Off => (false, false),
        };
        let kernel = kernel
            && match enable_send_times(&socket) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("SO_TXTIME failed: {e}: the bridge paces in userspace");
                    false
                }
            };
        Ok(Arc::new(Self {
            index,
            socket,
            queue,
            stats,
            acquiring: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            kept: Mutex::new(VecDeque::new()),
            keep_frames: keep_frames.max(1),
            kernel_pacing: kernel,
            pacing_enabled: enabled,
        }))
    }

    pub fn local_port(&self) -> u16 {
        self.socket.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.queue.close();
    }

    /// Starts or stops acquisition on the sender side.
    pub fn set_acquiring(&self, on: bool) {
        self.acquiring.store(on, Ordering::Relaxed);
        if !on {
            self.queue.clear();
        }
    }

    /// Sends the test packet of `GevSCPSFireTestPacket` (spec section 5).
    pub fn fire_test_packet(
        &self,
        dest: Option<SocketAddrV4>,
        packet_size: u32,
        do_not_fragment: bool,
    ) {
        let Some(dest) = dest else {
            log::warn!("channel {}: test packet with no destination", self.index);
            return;
        };
        set_do_not_fragment(&self.socket, do_not_fragment);
        let p = gvsp::test_packet(packet_size);
        match self.socket.send_to(&p, dest) {
            Ok(_) => log::info!(
                "channel {}: test packet of {} bytes to {dest}",
                self.index,
                packet_size
            ),
            Err(e) => log::warn!(
                "channel {}: test packet of {} bytes to {dest} failed: {e}",
                self.index,
                packet_size
            ),
        }
    }

    /// Serves a resend request from the kept blocks. A packet that is not kept gets a
    /// header-only packet with status PACKET_UNAVAILABLE, to `dest`.
    pub fn resend(&self, dest: Option<SocketAddrV4>, block_id: u64, first: u32, last: u32) {
        // The sender waits for the lock before each block, so do not hold it while packets go out.
        let kept = {
            let kept = self.kept.lock().unwrap();
            kept.iter().find(|k| k.block_id_matches(block_id)).cloned()
        };
        match kept {
            Some(k) => {
                let n = k.block.datagrams.len();
                let last = (last as usize).min(n - 1);
                let first = first as usize;
                if first > last {
                    return;
                }
                for d in &k.block.datagrams[first..=last] {
                    if self.socket.send_to(d, k.dest).is_ok() {
                        self.stats.packets_resent.fetch_add(1, Ordering::Relaxed);
                    }
                }
                log::debug!(
                    "channel {}: resent block {block_id} packets {first}..={last}",
                    self.index
                );
            }
            None => {
                self.stats
                    .resend_unavailable
                    .fetch_add(1, Ordering::Relaxed);
                if let Some(dest) = dest {
                    // One answer for each packet, at most 64, so a wild request costs little.
                    let last = last.min(first.saturating_add(63));
                    for id in first..=last {
                        let _ = self.socket.send_to(
                            &gvsp::header_only(block_id, id, status::PACKET_UNAVAILABLE),
                            dest,
                        );
                    }
                }
                log::debug!(
                    "channel {}: resend of block {block_id} that is not kept",
                    self.index
                );
            }
        }
    }

    fn keep(&self, block: Arc<Block>, dest: SocketAddrV4) {
        let mut kept = self.kept.lock().unwrap();
        if kept.len() >= self.keep_frames {
            kept.pop_front();
        }
        kept.push_back(Kept { block, dest });
    }

    /// Starts the sender thread.
    pub fn spawn(self: &Arc<Self>, state: Arc<Mutex<DeviceState>>) -> JoinHandle<()> {
        let ch = self.clone();
        std::thread::Builder::new()
            .name(format!("gvsp-{}", self.index))
            .spawn(move || ch.run(state))
            .expect("spawn the sender thread")
    }

    fn run(&self, state: Arc<Mutex<DeviceState>>) {
        let mut pacer = Pacer::new(self.kernel_pacing, self.pacing_enabled);
        let mut sizes = SizeWindow::new(60);
        let mut dnf = None;
        // False after the kernel refused a group.
        let mut groups = true;
        let mut last_block_id: u64 = 0;
        let mut base: u64 = 0;
        let mut last_seq: Option<u64> = None;
        let mut last_sps = None;
        let mut window_start = monotonic_ns();
        let mut window_bytes = 0u64;
        // The send time of the last packet of the frame before, while the stream still holds its rate.
        let mut sending_until: Option<u64> = None;
        while !self.stop.load(Ordering::Relaxed) {
            // The kernel can still hold the last packets. Wait for them, so that late frames stay
            // in the queue of the bridge, which drops the old ones. Only the preparation of the next
            // frame starts before that, because the link would be idle during it.
            let mut wait = Duration::from_millis(20);
            if let Some(end) = sending_until {
                sleep_until_ns(end.saturating_sub(PREPARE_NS));
                wait = Duration::from_nanos(end.saturating_sub(monotonic_ns()));
            }
            let Some(frame) = self.queue.pop(wait) else {
                self.end_sending(&state, &mut sending_until);
                self.update_bitrate(&mut window_start, &mut window_bytes, 0);
                continue;
            };
            if !self.acquiring.load(Ordering::Relaxed) {
                continue;
            }
            let snap = {
                let st = state.lock().unwrap();
                Snapshot::read(&st, self.index)
            };
            let Some(dest) = snap.dest else {
                continue;
            };
            if dnf != Some(snap.do_not_fragment) {
                set_do_not_fragment(&self.socket, snap.do_not_fragment);
                dnf = Some(snap.do_not_fragment);
            }
            // A new acquisition restarts the sequence: move the base up.
            if last_seq.is_some_and(|s| frame.sequence <= s) {
                base = last_block_id;
                // The mode can be a different one.
                sizes = SizeWindow::new(60);
            }
            last_seq = Some(frame.sequence);
            let block_id = base + frame.sequence + 1;
            last_block_id = block_id;

            let built = build_payload(&frame, &snap, &mut last_sps);
            let spec = BlockSpec {
                block_id,
                packet_size: snap.packet_size,
                payload_type: built.payload_type,
                timestamp: snap.clock.at(frame.timestamp_ns),
                data_format: snap.pixel_format,
                chunk_layout_id: built.chunk_layout_id,
                h264: built.h264,
            };
            let block = Arc::new(Block::build(&spec, &built.payload));
            // A receiver can ask for a lost packet before the last packet of the block goes out.
            self.keep(block.clone(), dest);
            let wire = block.wire_bytes();
            sizes.push(wire);
            // A frame that is larger than the frames before it must not go at their rate: the next
            // frames would wait too long, and the queue would drop them.
            let need = target_rate(sizes.p90().unwrap_or(wire).max(wire), snap.fps);
            self.end_sending(&state, &mut sending_until);
            let Some(rate) = self.take_rate(&state, need) else {
                continue;
            };
            // GevSCPD is in ticks, and a tick is 1 ns.
            pacer.configure(rate, snap.packet_delay_ticks as u64);
            self.stats.pacing_rate_bps.store(rate, Ordering::Relaxed);

            let mut sent = 0u64;
            let mut last_time = 0;
            // The leader and the trailer have their own length, so each one goes alone.
            let (leader, rest) = block.datagrams.split_at(1);
            let (data, trailer) = rest.split_at(rest.len() - 1);
            let size = data.first().map_or(1, |d| d.len());
            // A gap after each packet (GevSCPD) needs packets that go alone.
            let len = if groups && snap.packet_delay_ticks == 0 {
                group_len(size, snap.throughput_limit)
            } else {
                1
            };
            for group in [leader]
                .into_iter()
                .chain(data.chunks(len))
                .chain([trailer])
            {
                let bytes = group.iter().map(|d| d.len() + IP_UDP_OVERHEAD).sum();
                let time = pacer.book(bytes, monotonic_ns());
                // fq waits for the time, or the bridge does.
                let at = time.filter(|_| pacer.kernel);
                if at.is_none() {
                    sleep_until_ns(time.unwrap_or(0));
                }
                sent += send_retrying(&self.socket, group, dest, at, &mut groups);
                last_time = at.unwrap_or(0);
            }
            sending_until = Some(last_time);
            let done = last_time.max(monotonic_ns());
            self.stats.packets_sent.fetch_add(sent, Ordering::Relaxed);
            self.stats.frames_sent.fetch_add(1, Ordering::Relaxed);
            self.stats
                .add_latency(done.saturating_sub(frame.arrival_ns));
            self.update_bitrate(&mut window_start, &mut window_bytes, wire as u64);
        }
        self.end_sending(&state, &mut sending_until);
    }

    /// Waits for the last packet of the frame before, and gives its send rate back.
    fn end_sending(&self, state: &Mutex<DeviceState>, sending_until: &mut Option<u64>) {
        if let Some(end) = sending_until.take() {
            sleep_until_ns(end);
            state.lock().unwrap().release_rate(self.index);
        }
    }

    /// Takes the send rate for one frame. It waits while the other streams still use it, which is at
    /// most until the end of the frame that each one sends now. `None`: the stream stopped.
    fn take_rate(&self, state: &Mutex<DeviceState>, need: u64) -> Option<u64> {
        while !self.stop.load(Ordering::Relaxed) && self.acquiring.load(Ordering::Relaxed) {
            let rate = state.lock().unwrap().take_rate(self.index, need);
            if rate.is_some() {
                return rate;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        None
    }

    fn update_bitrate(&self, start: &mut u64, bytes: &mut u64, add: u64) {
        *bytes += add;
        let now = monotonic_ns();
        let dt = now.saturating_sub(*start);
        if dt >= 1_000_000_000 {
            let bps = *bytes as u128 * 8 * 1_000_000_000 / dt as u128;
            self.stats.bitrate_bps.store(bps as u64, Ordering::Relaxed);
            *start = now;
            *bytes = 0;
        }
    }
}

impl Kept {
    fn block_id_matches(&self, id: u64) -> bool {
        // A standard-id request carries only the low 16 bits of the block id.
        self.block.block_id == id || (id <= 0xFFFF && (self.block.block_id & 0xFFFF) == id)
    }
}

/// Sends the datagrams of a group, at the time `at` when there is one, and returns how many went. A
/// full socket buffer is retried a few times. When the kernel refuses a group, `groups` becomes false
/// and the datagrams go one by one.
fn send_retrying(
    socket: &UdpSocket,
    group: &[Vec<u8>],
    dest: SocketAddrV4,
    at: Option<u64>,
    groups: &mut bool,
) -> u64 {
    for _ in 0..50 {
        match send_group(socket, group, dest, at) {
            Ok(()) => return group.len() as u64,
            Err(e)
                if e.raw_os_error() == Some(ENOBUFS) || e.kind() == io::ErrorKind::WouldBlock =>
            {
                std::thread::sleep(Duration::from_micros(200));
            }
            Err(e) if group.len() > 1 => {
                log::warn!("the network does not take groups of packets: {e}. Each one goes alone");
                *groups = false;
                return group
                    .chunks(1)
                    .map(|d| send_retrying(socket, d, dest, at, groups))
                    .sum();
            }
            Err(e) => {
                log::warn!("send to {dest} failed: {e}");
                return 0;
            }
        }
    }
    0
}

/// The error code of a full socket buffer.
#[cfg(unix)]
const ENOBUFS: i32 = libc::ENOBUFS;
/// WSAENOBUFS.
#[cfg(windows)]
const ENOBUFS: i32 = 10055;

/// Sets or clears the do-not-fragment bit on a socket.
#[cfg(target_os = "linux")]
pub fn set_do_not_fragment(socket: &UdpSocket, on: bool) {
    use std::os::fd::AsRawFd;
    let v: libc::c_int = if on {
        libc::IP_PMTUDISC_DO
    } else {
        libc::IP_PMTUDISC_DONT
    };
    // SAFETY: setsockopt with a valid fd and an int option.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_MTU_DISCOVER,
            &v as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// Sets or clears the do-not-fragment bit on a socket (`IP_DONTFRAG`).
#[cfg(target_os = "macos")]
pub fn set_do_not_fragment(socket: &UdpSocket, on: bool) {
    use std::os::fd::AsRawFd;
    let v = on as libc::c_int;
    // SAFETY: setsockopt with a valid fd and an int option.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_DONTFRAG,
            &v as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// Sets or clears the do-not-fragment bit on a socket (`IP_DONTFRAGMENT`).
#[cfg(windows)]
pub fn set_do_not_fragment(socket: &UdpSocket, on: bool) {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{IP_DONTFRAGMENT, IPPROTO_IP, SOCKET, setsockopt};
    let v: u32 = on as u32;
    // SAFETY: setsockopt with a live socket and a DWORD option.
    let r = unsafe {
        setsockopt(
            SOCKET(socket.as_raw_socket() as usize),
            IPPROTO_IP.0,
            IP_DONTFRAGMENT,
            Some(&v.to_ne_bytes()),
        )
    };
    if r != 0 {
        log::debug!("IP_DONTFRAGMENT: {}", io::Error::last_os_error());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::TimestampSource;
    use crate::gev::regs::tests::sample_state;

    fn frame(seq: u64, len: usize) -> Frame {
        let mut jpeg = vec![0x5Au8; len];
        jpeg[0] = 0xFF;
        jpeg[1] = 0xD8;
        jpeg[len - 2] = 0xFF;
        jpeg[len - 1] = 0xD9;
        Frame {
            sequence: seq,
            kind: crate::frame::PayloadKind::Jpeg,
            data: jpeg,
            timestamp_ns: 5_000 + seq,
            timestamp_source: TimestampSource::Recovered,
            exposure_us: 1250.0,
            gain: 2.5,
            arrival_ns: monotonic_ns(),
            uvc_debug: None,
        }
    }

    #[test]
    fn payload_with_chunks_carries_the_frame_facts() {
        let mut s = sample_state(1);
        s.chunk_mode_active = true;
        s.clock = DeviceClock::monotonic_from(1000);
        let snap = Snapshot::read(&s, 0);
        let b = build_payload(&frame(3, 101), &snap, &mut None);
        let (p, t, layout) = (b.payload, b.payload_type, b.chunk_layout_id);
        assert!(b.h264.is_none());
        assert_eq!(t, 0x4006);
        assert_eq!(layout, 0b1111 + 1);
        let c = gvsp::parse_chunks(&p).unwrap();
        assert_eq!(c[0].0, chunk::ID_JPEG);
        assert_eq!(c[0].1.len(), 104);
        assert_eq!(c[1], (chunk::ID_TIMESTAMP, &4003u64.to_be_bytes()[..]));
        assert_eq!(
            c[2],
            (
                chunk::ID_EXPOSURE_TIME,
                &1250.0f64.to_bits().to_be_bytes()[..]
            )
        );
        assert_eq!(c[4], (chunk::ID_TIMESTAMP_SOURCE, &[0u8, 0, 0, 0][..]));
        s.chunk_mode_active = false;
        let b = build_payload(&frame(3, 101), &Snapshot::read(&s, 0), &mut None);
        assert_eq!((b.payload.len(), b.payload_type), (101, 0x0006));
    }

    #[test]
    fn h264_payload_has_its_type_chunk_and_leader_fields() {
        let mut s = sample_state(1);
        s.chunk_mode_active = true;
        let mut f = frame(4, 16);
        f.kind = PayloadKind::H264;
        // SPS (High, level 4.0), PPS, IDR.
        f.data = vec![
            0, 0, 0, 1, 0x67, 100, 0x00, 40, 0xA0, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 0, 1, 0x65, 0x88,
        ];
        let b = build_payload(&f, &Snapshot::read(&s, 0), &mut None);
        assert_eq!(b.payload_type, 0x4008);
        let h = b.h264.unwrap();
        assert_eq!((h.profile_idc, h.level_idc), (100, 40));
        let c = gvsp::parse_chunks(&b.payload).unwrap();
        assert_eq!(c[0].0, chunk::ID_H264);
        assert_eq!(&c[0].1[..f.data.len()], &f.data[..]);
        s.chunk_mode_active = false;
        let b = build_payload(&f, &Snapshot::read(&s, 0), &mut None);
        assert_eq!((b.payload, b.payload_type), (f.data, 0x0008));
    }

    #[test]
    fn h264_frame_with_no_sps_has_the_leader_fields_of_the_last_key_frame() {
        let snap = Snapshot::read(&sample_state(1), 0);
        let mut key = frame(1, 16);
        key.kind = PayloadKind::H264;
        key.data = vec![
            0, 0, 0, 1, 0x67, 100, 0x00, 40, 0xA0, 0, 0, 0, 1, 0x65, 0x88,
        ];
        let mut other = frame(2, 16);
        other.kind = PayloadKind::H264;
        other.data = vec![0, 0, 0, 1, 0x41, 0x9A];
        let mut last = None;
        let first = build_payload(&key, &snap, &mut last).h264.unwrap();
        assert_eq!((first.profile_idc, first.level_idc), (100, 40));
        assert_eq!(build_payload(&other, &snap, &mut last).h264, Some(first));
    }

    /// Receives every datagram that arrives within `ms`.
    fn drain(rx: &UdpSocket, ms: u64) -> Vec<Vec<u8>> {
        rx.set_read_timeout(Some(Duration::from_millis(ms)))
            .unwrap();
        let mut out = Vec::new();
        let mut buf = vec![0u8; 10000];
        while let Ok((n, _)) = rx.recv_from(&mut buf) {
            out.push(buf[..n].to_vec());
        }
        out
    }

    #[test]
    fn sender_sends_blocks_with_rising_ids_and_serves_resends() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let rx_addr = match rx.local_addr().unwrap() {
            SocketAddr::V4(a) => a,
            _ => unreachable!(),
        };
        let mut s = sample_state(1);
        s.channels[0].dest = *rx_addr.ip();
        s.channels[0].host_port = rx_addr.port();
        s.channels[0].packet_size = 1500;
        let state = Arc::new(Mutex::new(s));
        let ch = Channel::open(
            0,
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(FrameQueue::new(2)),
            Arc::new(SourceStats::default()),
            4,
            PacingMode::Userspace,
            None,
        )
        .unwrap();
        let t = ch.spawn(state.clone());
        ch.set_acquiring(true);
        ch.queue.push(frame(0, 5000));
        let got = drain(&rx, 300);
        // 5000 bytes at a stride of 1452: leader, 4 data packets, trailer.
        assert_eq!(got.len(), 6);
        let h: Vec<_> = got.iter().map(|d| gvsp::parse_header(d).unwrap()).collect();
        assert!(h.iter().all(|x| x.block_id == 1));
        assert_eq!(h[0].format, GVSP_FORMAT_LEADER);
        assert_eq!(h[5].format, GVSP_FORMAT_TRAILER);
        let total: usize = got[1..5].iter().map(|d| d.len() - 20).sum();
        assert_eq!(total, 5000);

        ch.resend(Some(rx_addr), 1, 2, 3);
        let again = drain(&rx, 200);
        assert_eq!(again.len(), 2);
        assert_eq!(gvsp::parse_header(&again[0]).unwrap().packet_id, 2);
        ch.resend(Some(rx_addr), 99, 1, 1);
        let none = drain(&rx, 200);
        assert_eq!(none.len(), 1);
        assert_eq!(
            gvsp::parse_header(&none[0]).unwrap().status,
            status::PACKET_UNAVAILABLE
        );

        // A new acquisition restarts the sequence at 0, and the block id still rises.
        ch.set_acquiring(false);
        ch.set_acquiring(true);
        ch.queue.push(frame(0, 100));
        let got = drain(&rx, 300);
        assert_eq!(gvsp::parse_header(&got[0]).unwrap().block_id, 2);
        assert_eq!(ch.stats.frames_sent.load(Ordering::Relaxed), 2);
        ch.stop();
        t.join().unwrap();
    }

    #[test]
    fn a_sudden_change_to_large_frames_loses_two_at_most() {
        // The USB camera of an Aura from a dark to a bright picture, divided by 10.
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(rx_addr) = rx.local_addr().unwrap() else {
            unreachable!()
        };
        let mut s = sample_state(1);
        s.channels[0].dest = *rx_addr.ip();
        s.channels[0].host_port = rx_addr.port();
        let ch = Channel::open(
            0,
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(FrameQueue::new(2)),
            Arc::new(SourceStats::default()),
            4,
            PacingMode::Userspace,
            None,
        )
        .unwrap();
        ch.set_acquiring(true);
        let t = ch.spawn(Arc::new(Mutex::new(s)));
        let mut dropped = 0;
        for seq in 0..120 {
            let next = monotonic_ns() + 1_000_000_000 / 120;
            let len = if seq < 60 { 2_100 } else { 11_500 };
            dropped += ch.queue.push(frame(seq, len)).is_some() as u32;
            sleep_until_ns(next);
        }
        ch.stop();
        t.join().unwrap();
        // A late wake-up of a thread on a busy computer can lose one.
        assert!(dropped <= 2, "{dropped} frames lost");
    }

    #[test]
    fn a_stream_with_large_frames_loses_none_next_to_small_streams() {
        // The rates of an Aura divided by 10: 26, 27 and 117 Mbit/s with a limit of 300 Mbit/s. A
        // third of the limit is not enough for the largest stream.
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(rx_addr) = rx.local_addr().unwrap() else {
            unreachable!()
        };
        let sizes = [2_600, 2_700, 11_700];
        let mut s = sample_state(sizes.len());
        s.throughput_limit_bps = 30_000_000;
        for c in &mut s.channels {
            c.dest = *rx_addr.ip();
            c.host_port = rx_addr.port();
        }
        for source in &mut s.sources {
            source.acquiring = true;
        }
        let state = Arc::new(Mutex::new(s));
        let channels: Vec<_> = (0..sizes.len())
            .map(|i| {
                let ch = Channel::open(
                    i,
                    "127.0.0.1:0".parse().unwrap(),
                    Arc::new(FrameQueue::new(2)),
                    Arc::new(SourceStats::default()),
                    4,
                    PacingMode::Userspace,
                    None,
                )
                .unwrap();
                ch.set_acquiring(true);
                let t = ch.spawn(state.clone());
                (ch, t)
            })
            .collect();
        let mut dropped = 0;
        for seq in 0..120 {
            // A late wake-up of this thread must not bring the next frames closer together.
            let next = monotonic_ns() + 1_000_000_000 / 120;
            for ((ch, _), len) in channels.iter().zip(sizes) {
                dropped += ch.queue.push(frame(seq, len)).is_some() as u32;
            }
            sleep_until_ns(next);
        }
        for (ch, t) in channels {
            ch.stop();
            t.join().unwrap();
        }
        // An equal split loses 16. A late wake-up of a thread on a busy computer can lose one.
        assert!(dropped <= 4, "{dropped} frames lost");
    }

    #[test]
    fn a_packet_is_sent_again_while_its_block_is_still_being_sent() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let SocketAddr::V4(rx_addr) = rx.local_addr().unwrap() else {
            unreachable!()
        };
        let mut s = sample_state(1);
        s.channels[0].dest = *rx_addr.ip();
        s.channels[0].host_port = rx_addr.port();
        s.channels[0].packet_size = 1500;
        // 50 ms from one packet to the next.
        s.channels[0].packet_delay = 50_000_000;
        let ch = Channel::open(
            0,
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(FrameQueue::new(2)),
            Arc::new(SourceStats::default()),
            4,
            PacingMode::Userspace,
            None,
        )
        .unwrap();
        let t = ch.spawn(Arc::new(Mutex::new(s)));
        ch.set_acquiring(true);
        ch.queue.push(frame(0, 5000));
        let mut buf = [0; 2000];
        let mut next = || {
            let n = rx.recv(&mut buf).unwrap();
            let h = gvsp::parse_header(&buf[..n]).unwrap();
            (h.packet_id, h.status)
        };
        assert_eq!((next().0, next().0), (0, 1));
        ch.resend(Some(rx_addr), 1, 1, 1);
        assert_eq!(next(), (1, status::SUCCESS));
        ch.stop();
        t.join().unwrap();
    }

    #[test]
    fn test_packet_has_the_asked_size() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let ch = Channel::open(
            0,
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(FrameQueue::new(2)),
            Arc::new(SourceStats::default()),
            4,
            PacingMode::Off,
            None,
        )
        .unwrap();
        let dest = match rx.local_addr().unwrap() {
            SocketAddr::V4(a) => Some(a),
            _ => None,
        };
        ch.fire_test_packet(dest, 9000, true);
        let got = drain(&rx, 200);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].len(), 8972);
    }
}
