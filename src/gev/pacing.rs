//! Packet pacing (spec section 8).
//!
//! Each stream spreads one frame over about 70% of the frame interval. The rate is a high
//! percentile of recent frame sizes on the wire divided by 0.7 x the frame interval, capped by
//! the share of the throughput limit of the stream. The kernel enforces the rate with
//! `SO_MAX_PACING_RATE` when the egress interface uses the fq qdisc. Otherwise the bridge paces
//! in userspace with a token bucket. Windows has no kernel pacing, so there the bridge always
//! paces in userspace. GevSCPD adds a gap after each packet.

use std::collections::VecDeque;
use std::io;
use std::net::UdpSocket;

use crate::clock::{monotonic_ns, sleep_until_ns};

/// The share of the frame interval that one frame spreads over.
pub const SPREAD: f64 = 0.7;

/// How the bridge paces packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PacingMode {
    /// fq when the interface has it, userspace otherwise.
    Auto,
    /// The kernel only: `SO_MAX_PACING_RATE` with fq.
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

/// Sets `SO_MAX_PACING_RATE` on a socket, in bytes per second.
#[cfg(target_os = "linux")]
pub fn set_kernel_rate(socket: &UdpSocket, bytes_per_s: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let v: u32 = bytes_per_s.min(u32::MAX as u64 - 1) as u32;
    // SAFETY: setsockopt with a valid fd and a u32 option.
    let r = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_MAX_PACING_RATE,
            &v as *const _ as *const libc::c_void,
            std::mem::size_of::<u32>() as libc::socklen_t,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Other systems have no `SO_MAX_PACING_RATE`.
#[cfg(not(target_os = "linux"))]
pub fn set_kernel_rate(_socket: &UdpSocket, _bytes_per_s: u64) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "kernel pacing needs Linux and the fq qdisc",
    ))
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
    /// True when the kernel enforces the rate. The pacer then only adds the GevSCPD gap.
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

    /// Sets the rate and the gap. With kernel pacing, the caller also calls
    /// [`set_kernel_rate`].
    pub fn configure(&mut self, rate_bytes_per_s: u64, gap_ns: u64) {
        self.rate_bytes_per_s = rate_bytes_per_s;
        self.gap_ns = gap_ns;
    }

    /// The time to wait before a datagram of `wire_bytes`, from `now`. It also books the
    /// datagram. Returns the deadline to sleep to, or `None` to send now.
    pub fn book(&mut self, wire_bytes: usize, now: u64) -> Option<u64> {
        if !self.enabled {
            return None;
        }
        let mut cost = self.gap_ns;
        if !self.kernel && self.rate_bytes_per_s > 0 {
            cost += wire_bytes as u64 * 1_000_000_000 / self.rate_bytes_per_s;
        }
        if cost == 0 {
            return None;
        }
        // Idle time does not build credit beyond a short burst.
        let start = self.next_ns.max(now.saturating_sub(BURST_NS));
        self.next_ns = start + cost;
        if start > now { Some(start) } else { None }
    }

    /// Waits as [`Pacer::book`] says.
    pub fn wait(&mut self, wire_bytes: usize) {
        if let Some(deadline) = self.book(wire_bytes, monotonic_ns()) {
            sleep_until_ns(deadline);
        }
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
    fn kernel_pacing_only_adds_the_gap() {
        let mut p = Pacer::new(true, true);
        p.configure(1_000_000, 0);
        assert_eq!(p.book(1000, 0), None);
        assert_eq!(p.book(1000, 0), None);
        p.configure(1_000_000, 50_000);
        let t = 10_000_000;
        // Two packets use the burst allowance, the third starts now, the fourth waits a gap.
        assert_eq!(p.book(1000, t), None);
        assert_eq!(p.book(1000, t), None);
        assert_eq!(p.book(1000, t), None);
        assert_eq!(p.book(1000, t), Some(t + 50_000));
        let off = &mut Pacer::new(false, false);
        off.configure(1, 1_000_000);
        assert_eq!(off.book(1000, 0), None);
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
