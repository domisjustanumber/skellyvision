//! Packet pacing (spec section 8).
//!
//! Each stream spreads one frame over about 70% of the frame interval. The rate is a high
//! percentile of recent frame sizes on the wire divided by 0.7 x the frame interval, capped by
//! the share of the throughput limit of the stream. A token bucket gives each packet a send time.
//! When the egress interface uses the fq qdisc, the bridge gives the packets of a frame to the
//! kernel with these times (`SO_TXTIME`), and fq sends each one at its time. Otherwise the bridge
//! sleeps until each time. Windows has no kernel pacing, so there the bridge always sleeps.
//! GevSCPD adds a gap after each packet.
//!
//! The bridge does not use `SO_MAX_PACING_RATE`. For a UDP socket, Linux only lowers the rate of
//! fq and does not raise it again, so a stream stays at the rate of its smallest frames.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddrV4, UdpSocket};

/// The share of the frame interval that one frame spreads over.
pub const SPREAD: f64 = 0.7;

/// How the bridge paces packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PacingMode {
    /// fq when the interface has it, userspace otherwise.
    Auto,
    /// The kernel only: send times with fq.
    Fq,
    /// The userspace token bucket only.
    Userspace,
    /// No pacing: each frame goes as one burst. For tests only.
    Off,
}

/// Keeps the wire sizes of the last frames and gives a high percentile.
#[derive(Debug, Clone)]
pub struct SizeWindow {
    sizes: VecDeque<usize>,
    cap: usize,
}

impl SizeWindow {
    pub fn new(cap: usize) -> Self {
        Self {
            sizes: VecDeque::with_capacity(cap),
            cap: cap.max(1),
        }
    }

    pub fn push(&mut self, bytes: usize) {
        if self.sizes.len() == self.cap {
            self.sizes.pop_front();
        }
        self.sizes.push_back(bytes);
    }

    /// The 90th percentile, or `None` when the window is empty.
    pub fn p90(&self) -> Option<usize> {
        if self.sizes.is_empty() {
            return None;
        }
        let mut v: Vec<usize> = self.sizes.iter().copied().collect();
        v.sort_unstable();
        let i = ((v.len() as f64 * 0.9).ceil() as usize).clamp(1, v.len()) - 1;
        Some(v[i])
    }
}

/// The pacing rate in bytes per second.
///
/// `frame_bytes` is the high percentile of the frame size on the wire, `fps` the frame rate and
/// `share` the share of the throughput limit of this stream in bytes per second.
pub fn target_rate(frame_bytes: usize, fps: f64, share: Option<u64>) -> u64 {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    let wanted = (frame_bytes as f64 * fps / SPREAD).ceil() as u64;
    let wanted = wanted.max(1_000_000 / 8);
    match share {
        Some(s) => wanted.min(s.max(1)),
        None => wanted,
    }
}

/// Lets [`send_at`] give a send time to each datagram of the socket (`SO_TXTIME`).
#[cfg(target_os = "linux")]
pub fn enable_send_times(socket: &UdpSocket) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let v = libc::sock_txtime {
        clockid: libc::CLOCK_MONOTONIC,
        flags: 0,
    };
    // SAFETY: setsockopt with a valid fd and a sock_txtime option.
    let r = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TXTIME,
            &v as *const _ as *const libc::c_void,
            std::mem::size_of_val(&v) as libc::socklen_t,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Gives one datagram to the kernel now. The fq qdisc sends it at `at_ns` of `CLOCK_MONOTONIC`.
/// The socket needs [`enable_send_times`].
#[cfg(target_os = "linux")]
pub fn send_at(
    socket: &UdpSocket,
    data: &[u8],
    dest: SocketAddrV4,
    at_ns: u64,
) -> io::Result<usize> {
    use std::os::fd::AsRawFd;
    const LEN: u32 = std::mem::size_of::<u64>() as u32;
    let addr = socket2::SockAddr::from(dest);
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut libc::c_void,
        iov_len: data.len(),
    };
    // u64 items keep the alignment of cmsghdr. CMSG_SPACE of 8 bytes is at most 24.
    let mut control = [0u64; 4];
    // SAFETY: msghdr is plain data. Each pointer in it is live until sendmsg returns, and the
    // control buffer has room for one header with a u64.
    let r = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_name = addr.as_ptr() as *mut libc::c_void;
        msg.msg_namelen = addr.len();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = libc::CMSG_SPACE(LEN) as _;
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_TXTIME;
        (*c).cmsg_len = libc::CMSG_LEN(LEN) as _;
        (libc::CMSG_DATA(c) as *mut u64).write_unaligned(at_ns);
        libc::sendmsg(socket.as_raw_fd(), &msg, 0)
    };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r as usize)
    }
}

/// Other systems have no send times.
#[cfg(not(target_os = "linux"))]
pub fn enable_send_times(_socket: &UdpSocket) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "kernel pacing needs Linux and the fq qdisc",
    ))
}

/// Other systems have no send times: the datagram goes now.
#[cfg(not(target_os = "linux"))]
pub fn send_at(
    socket: &UdpSocket,
    data: &[u8],
    dest: SocketAddrV4,
    _at_ns: u64,
) -> io::Result<usize> {
    socket.send_to(data, dest)
}

/// Whether kernel pacing can work on this system: Linux only.
pub const KERNEL_PACING: bool = cfg!(target_os = "linux");

/// Whether the root qdisc of `interface` is fq, from `tc qdisc show`. `None` when it cannot be
/// read (no `tc`, or no interface). Always `Some(false)` on systems other than Linux.
#[cfg(not(target_os = "linux"))]
pub fn interface_has_fq(_interface: &str) -> Option<bool> {
    Some(false)
}

/// Whether the root qdisc of `interface` is fq, from `tc qdisc show`. `None` when it cannot be
/// read (no `tc`, or no interface).
#[cfg(target_os = "linux")]
pub fn interface_has_fq(interface: &str) -> Option<bool> {
    let out = std::process::Command::new("tc")
        .args(["qdisc", "show", "dev", interface])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(qdisc_text_has_fq(&String::from_utf8_lossy(&out.stdout)))
}

/// Whether the output of `tc qdisc show` lists fq as the root qdisc, or as the qdisc of every
/// queue under mq.
pub fn qdisc_text_has_fq(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let kind = |l: &str| l.split_whitespace().nth(1).map(str::to_string);
    let root = lines.iter().find(|l| l.contains(" root"));
    match root.and_then(|l| kind(l)) {
        Some(k) if k == "fq" => true,
        Some(k) if k == "mq" => {
            let children: Vec<String> = lines
                .iter()
                .filter(|l| !l.contains(" root"))
                .filter_map(|l| kind(l))
                .collect();
            !children.is_empty() && children.iter().all(|k| k == "fq")
        }
        _ => false,
    }
}

/// Paces the packets of one stream.
#[derive(Debug)]
pub struct Pacer {
    /// True when fq sends each packet at its time. False when the bridge sleeps until then.
    pub kernel: bool,
    /// False with [`PacingMode::Off`].
    pub enabled: bool,
    rate_bytes_per_s: u64,
    gap_ns: u64,
    next_ns: u64,
}

/// A short burst that the token bucket allows, so the pacer does not sleep for each packet.
const BURST_NS: u64 = 100_000;

impl Pacer {
    pub fn new(kernel: bool, enabled: bool) -> Self {
        Self {
            kernel,
            enabled,
            rate_bytes_per_s: 0,
            gap_ns: 0,
            next_ns: 0,
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate_bytes_per_s
    }

    /// Sets the rate and the gap.
    pub fn configure(&mut self, rate_bytes_per_s: u64, gap_ns: u64) {
        self.rate_bytes_per_s = rate_bytes_per_s;
        self.gap_ns = gap_ns;
    }

    /// The send time of a datagram of `wire_bytes`, from `now`. It also books the datagram.
    /// Returns `None` to send now.
    pub fn book(&mut self, wire_bytes: usize, now: u64) -> Option<u64> {
        if !self.enabled {
            return None;
        }
        let mut cost = self.gap_ns;
        // With no rate, only the gap counts.
        cost += (wire_bytes as u64 * 1_000_000_000)
            .checked_div(self.rate_bytes_per_s)
            .unwrap_or(0);
        if cost == 0 {
            return None;
        }
        // Idle time does not build credit beyond a short burst.
        let start = self.next_ns.max(now.saturating_sub(BURST_NS));
        self.next_ns = start + cost;
        if start > now { Some(start) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p90_takes_a_high_frame() {
        let mut w = SizeWindow::new(10);
        for s in [100, 200, 300, 400, 500, 600, 700, 800, 900, 5000] {
            w.push(s);
        }
        assert_eq!(w.p90(), Some(900));
        w.push(6000);
        assert_eq!(w.p90(), Some(5000));
        assert_eq!(SizeWindow::new(4).p90(), None);
    }

    #[test]
    fn rate_spreads_a_frame_over_seventy_percent_and_respects_the_share() {
        // 100 kB at 100 fps over 7 ms: about 14.3 MB/s.
        let r = target_rate(100_000, 100.0, None);
        assert_eq!(r, 14_285_715);
        assert_eq!(target_rate(100_000, 100.0, Some(10_000_000)), 10_000_000);
    }

    #[test]
    fn token_bucket_spaces_packets_at_the_rate() {
        let mut p = Pacer::new(false, true);
        p.configure(1_000_000, 0); // 1 MB/s: 1 us per byte.
        let t0 = 1_000_000_000;
        // The first packets fit in the burst allowance.
        assert_eq!(p.book(1000, t0), None); // next = t0 - 100 us + 1 ms
        let d = p.book(1000, t0).unwrap();
        assert_eq!(d, t0 + 900_000);
        let d2 = p.book(1000, t0).unwrap();
        assert_eq!(d2, t0 + 1_900_000);
        // Over 10 packets, the mean spacing is the rate.
        let mut last = d2;
        for _ in 0..10 {
            last = p.book(1000, last).unwrap_or(last);
        }
        assert_eq!(last, t0 + 11_900_000);
    }

    #[test]
    fn the_rate_can_increase_after_small_frames() {
        for kernel in [false, true] {
            let mut p = Pacer::new(kernel, true);
            let t0 = 1_000_000_000;
            p.configure(1_000_000, 0);
            p.book(1000, t0);
            let slow = p.book(1000, t0).unwrap();
            p.configure(10_000_000, 0);
            let a = p.book(1000, slow).unwrap();
            let b = p.book(1000, slow).unwrap();
            assert_eq!(a - slow, 1_000_000);
            assert_eq!(b - a, 100_000);
        }
    }

    #[test]
    fn the_gap_adds_to_the_rate_and_off_sends_now() {
        let mut p = Pacer::new(true, true);
        p.configure(1_000_000, 50_000);
        let t = 10_000_000;
        assert_eq!(p.book(1000, t), None);
        let a = p.book(1000, t).unwrap();
        assert_eq!(p.book(1000, t).unwrap() - a, 1_050_000);
        let off = &mut Pacer::new(false, false);
        off.configure(1, 1_000_000);
        assert_eq!(off.book(1000, 0), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_datagram_with_a_send_time_arrives() {
        use std::net::{Ipv4Addr, SocketAddr};
        let to = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        to.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let SocketAddr::V4(dest) = to.local_addr().unwrap() else {
            unreachable!()
        };
        let from = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        enable_send_times(&from).unwrap();
        let at = crate::clock::monotonic_ns() + 1_000_000;
        assert_eq!(send_at(&from, b"with a time", dest, at).unwrap(), 11);
        let mut buf = [0u8; 64];
        let n = to.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"with a time");
    }

    #[test]
    fn qdisc_text_is_read() {
        assert!(qdisc_text_has_fq(
            "qdisc fq 8001: root refcnt 2 limit 10000p flow_limit 100p\n"
        ));
        assert!(qdisc_text_has_fq(
            "qdisc mq 0: root\nqdisc fq 0: parent :2 limit 10000p\nqdisc fq 0: parent :1 limit 10000p\n"
        ));
        assert!(!qdisc_text_has_fq(
            "qdisc mq 0: root\nqdisc fq_codel 0: parent :1 limit 10240p\n"
        ));
        assert!(!qdisc_text_has_fq("qdisc noqueue 0: root refcnt 2\n"));
        assert!(!qdisc_text_has_fq(""));
    }
}
