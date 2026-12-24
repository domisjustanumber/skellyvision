//! PTP (IEEE 1588) as an option next to the timestamp latch (spec section 6).
//!
//! `ptp4l` of linuxptp moves the PTP clock of the network adapter. The bridge keeps its own device
//! clock, a line over CLOCK_MONOTONIC, and moves that line to the PTP clock with [`Discipline`]. So
//! a step of the PTP clock never makes the timestamps of a stream jump.

use std::collections::VecDeque;

/// The largest difference that goes away gradually while a stream is active. A larger one waits
/// until no stream is active.
pub const MAX_SLEW_NS: i64 = 1_000_000;
/// The largest rate change for that: 1 ms goes away in about 10 s.
const MAX_SLEW_RATE: f64 = 100e-6;
/// A small difference goes away in about this time.
const SLEW_TIME_NS: f64 = 4e9;
/// The device clock follows the PTP clock when the difference is not larger than this.
const FOLLOWS_NS: i64 = 5_000;
/// The rate of the PTP clock comes from this many reads.
const RATE_READS: usize = 10;
/// A larger change from one read to the next is a step of the PTP clock, and not its rate.
const STEP_NS: i128 = 100_000;

/// The device clock: a line over the monotonic clock of the host.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceClock {
    ref_mono_ns: u64,
    ref_device_ns: u64,
    /// The rate against the monotonic clock, minus 1.
    rate: f64,
}

impl DeviceClock {
    /// The monotonic clock, with zero at `base_ns`.
    pub fn monotonic_from(base_ns: u64) -> Self {
        Self {
            ref_mono_ns: base_ns,
            ref_device_ns: 0,
            rate: 0.0,
        }
    }

    /// The device time at a monotonic time. A time before zero gives zero.
    pub fn at(&self, mono_ns: u64) -> u64 {
        let d = mono_ns as i128 - self.ref_mono_ns as i128;
        let t = self.ref_device_ns as i128 + d + (d as f64 * self.rate).round() as i128;
        t.clamp(0, u64::MAX as i128) as u64
    }
}

/// Moves the device clock to the PTP clock.
#[derive(Debug, Default)]
pub struct Discipline {
    /// The last reads: the monotonic time, and the PTP time minus the monotonic time.
    reads: VecDeque<(u64, i128)>,
}

impl Discipline {
    /// The rate of the PTP clock against the monotonic clock: the median of the slopes between all
    /// pairs of reads. A rough master changes it only a little.
    fn rate(&self) -> f64 {
        let mut slopes: Vec<f64> = Vec::new();
        for (i, (m0, d0)) in self.reads.iter().enumerate() {
            for (m1, d1) in self.reads.iter().skip(i + 1).filter(|r| r.0 > *m0) {
                slopes.push((d1 - d0) as f64 / (m1 - m0) as f64);
            }
        }
        slopes.sort_by(f64::total_cmp);
        slopes.get(slopes.len() / 2).copied().unwrap_or(0.0)
    }

    /// Takes one read of the two clocks. Returns the new device clock, and whether it followed the
    /// PTP clock until now.
    pub fn update(
        &mut self,
        clock: DeviceClock,
        mono_ns: u64,
        ptp_ns: u64,
        streaming: bool,
    ) -> (DeviceClock, bool) {
        let offset = ptp_ns as i128 - mono_ns as i128;
        if let Some(&(m, last)) = self.reads.back() {
            let expected = last + (mono_ns.saturating_sub(m) as f64 * self.rate()) as i128;
            let step = offset - expected;
            if step.abs() > STEP_NS {
                self.reads.iter_mut().for_each(|r| r.1 += step);
            }
        }
        if self.reads.len() == RATE_READS {
            self.reads.pop_front();
        }
        self.reads.push_back((mono_ns, offset));
        let rate = self.rate();
        let now = clock.at(mono_ns);
        let error = (ptp_ns as i128 - now as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let follows = error.unsigned_abs() <= FOLLOWS_NS as u64;
        let (device, rate) = if !streaming {
            (ptp_ns, rate)
        } else if error.unsigned_abs() <= MAX_SLEW_NS as u64 {
            let slew = (error as f64 / SLEW_TIME_NS).clamp(-MAX_SLEW_RATE, MAX_SLEW_RATE);
            (now, rate + slew)
        } else {
            (now, clock.rate)
        };
        let next = DeviceClock {
            ref_mono_ns: mono_ns,
            ref_device_ns: device,
            rate,
        };
        (next, follows)
    }
}

/// The port state of IEEE 1588, with the values of the standard. `PtpStatus` has these values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PortState {
    Initializing = 1,
    Faulty = 2,
    Disabled = 3,
    Listening = 4,
    PreMaster = 5,
    Master = 6,
    Passive = 7,
    Uncalibrated = 8,
    Slave = 9,
}

impl PortState {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "INITIALIZING" => Self::Initializing,
            "FAULTY" => Self::Faulty,
            "DISABLED" => Self::Disabled,
            "LISTENING" => Self::Listening,
            "PRE_MASTER" => Self::PreMaster,
            "MASTER" | "GRAND_MASTER" => Self::Master,
            "PASSIVE" => Self::Passive,
            "UNCALIBRATED" => Self::Uncalibrated,
            "SLAVE" => Self::Slave,
            _ => return None,
        })
    }
}

/// What the PTP features report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtpReport {
    pub state: PortState,
    /// Whether the device clock follows the PTP clock, and this port is the master or follows one.
    pub locked: bool,
    pub offset_ns: i64,
    pub grandmaster: u64,
}

impl Default for PtpReport {
    fn default() -> Self {
        Self {
            state: PortState::Disabled,
            locked: false,
            offset_ns: 0,
            grandmaster: 0,
        }
    }
}

/// The PTP part of the device state.
#[derive(Debug, Clone, Default)]
pub struct PtpState {
    /// The clock identity of this port. `None`: this interface has no PTP clock, and the device has
    /// no PTP features.
    pub clock_id: Option<u64>,
    pub enabled: bool,
    pub live: PtpReport,
    /// The copy that `PtpDataSetLatch` makes.
    pub latched: PtpReport,
}

/// The clock identity that ptp4l makes from a MAC address.
pub fn clock_identity(mac: [u8; 6]) -> u64 {
    u64::from_be_bytes([mac[0], mac[1], mac[2], 0xFF, 0xFE, mac[3], mac[4], mac[5]])
}

/// Takes one line of the output of ptp4l into the report.
pub fn take_line(line: &str, report: &mut PtpReport) {
    let Some((_, text)) = line.split_once("]: ") else {
        return;
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    match words[..] {
        ["port", "1", _, _, "to", state, ..] => {
            if let Some(s) = PortState::parse(state) {
                report.state = s;
                if s != PortState::Slave {
                    report.offset_ns = 0;
                }
            }
        }
        ["selected", "best", "master", "clock", id, ..]
        | ["selected", "local", "clock", id, ..] => {
            if let Ok(id) = u64::from_str_radix(&id.replace('.', ""), 16) {
                report.grandmaster = id;
            }
        }
        // One line for each sync message, or a summary when the master sends more than one a second.
        ["master", "offset", v, ..] | ["rms", v, ..] => {
            report.offset_ns = v.parse().unwrap_or(report.offset_ns);
        }
        _ => {}
    }
}

#[cfg(target_os = "linux")]
pub use linux::{PtpClock, PtpRunner};

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::File;
    use std::io::{BufRead, BufReader};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result};

    use super::{Discipline, PortState, PtpReport, take_line};
    use crate::clock::monotonic_ns;
    use crate::gev::regs::DeviceState;

    /// The default profile. ptp4l steps its clock for more than 1 ms, as at its first lock. With a
    /// smaller limit, a master with software timestamps makes it step and lose the lock again and
    /// again.
    const ARGS: [&str; 7] = [
        "-m",
        "-q",
        "-4",
        "-E",
        "-H",
        "--step_threshold=0.001",
        "--summary_interval=0",
    ];

    /// The PTP clock of a network interface.
    pub struct PtpClock {
        file: File,
    }

    impl PtpClock {
        /// Opens the PTP clock of `interface`. An error: it has none, or this user cannot read it.
        pub fn open(interface: &str) -> Result<Self> {
            let dir = format!("/sys/class/net/{interface}/device/ptp");
            let name = std::fs::read_dir(&dir)
                .with_context(|| format!("{interface} has no PTP clock"))?
                .next()
                .with_context(|| format!("{dir} is empty"))??
                .file_name();
            let path = std::path::Path::new("/dev").join(name);
            let file = File::open(&path).with_context(|| format!("open {}", path.display()))?;
            Ok(Self { file })
        }

        /// The monotonic time and the PTP time of one instant: the fastest of 10 reads.
        pub fn read(&self) -> (u64, u64) {
            // FD_TO_CLOCKID of the kernel.
            let id = (!self.file.as_raw_fd() << 3) | 3;
            (0..10)
                .map(|_| {
                    let a = monotonic_ns();
                    let mut ts = libc::timespec {
                        tv_sec: 0,
                        tv_nsec: 0,
                    };
                    // SAFETY: `ts` is a valid timespec for the kernel to write.
                    unsafe { libc::clock_gettime(id, &mut ts) };
                    let b = monotonic_ns();
                    let ptp = ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64;
                    (b - a, a + (b - a) / 2, ptp)
                })
                .min()
                .map(|(_, mono, ptp)| (mono, ptp))
                .expect("10 reads")
        }
    }

    /// The thread that runs ptp4l while PTP is on, and moves the device clock.
    pub struct PtpRunner {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl PtpRunner {
        pub fn spawn(clock: PtpClock, interface: String, state: Arc<Mutex<DeviceState>>) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let s = stop.clone();
            let thread = std::thread::spawn(move || run(&clock, &interface, &state, &s));
            Self {
                stop,
                thread: Some(thread),
            }
        }

        pub fn quit(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// A running ptp4l, and what its output says.
    struct Daemon {
        child: Child,
        report: Arc<Mutex<PtpReport>>,
    }

    impl Daemon {
        fn start(interface: &str) -> Result<Self> {
            let mut cmd = Command::new("ptp4l");
            cmd.args(ARGS).args(["-i", interface]);
            cmd.stdin(Stdio::null()).stdout(Stdio::piped());
            // SAFETY: prctl is async-signal-safe. ptp4l then stops when the bridge dies.
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
            let mut child = cmd.spawn().context("start ptp4l")?;
            let out = child.stdout.take().expect("a piped stdout");
            let report = Arc::new(Mutex::new(PtpReport {
                state: PortState::Initializing,
                ..PtpReport::default()
            }));
            let r = report.clone();
            // The thread ends when ptp4l closes its output.
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    log::debug!("{line}");
                    take_line(&line, &mut r.lock().unwrap());
                }
            });
            Ok(Self { child, report })
        }
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            // SAFETY: the child is not waited for yet, so the process ID is still its own.
            unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
            let _ = self.child.wait();
        }
    }

    fn run(clock: &PtpClock, interface: &str, state: &Mutex<DeviceState>, stop: &AtomicBool) {
        const PERIOD: Duration = Duration::from_secs(1);
        let mut daemon: Option<Daemon> = None;
        let mut discipline = Discipline::default();
        let mut next_update = Instant::now();
        let mut next_start = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            if !state.lock().unwrap().ptp.enabled {
                if daemon.take().is_some() {
                    log::info!("PTP is off");
                }
                discipline = Discipline::default();
                next_start = Instant::now();
                continue;
            }
            if let Some(d) = &mut daemon
                && let Ok(Some(status)) = d.child.try_wait()
            {
                log::warn!("ptp4l stopped ({status}). It starts again in 5 s");
                daemon = None;
                next_start = Instant::now() + Duration::from_secs(5);
            }
            if daemon.is_none() && Instant::now() >= next_start {
                match Daemon::start(interface) {
                    Ok(d) => {
                        log::info!("PTP is on: ptp4l runs on {interface}");
                        daemon = Some(d);
                    }
                    Err(e) => {
                        log::warn!("no PTP: {e:#}. The next try is in 30 s");
                        next_start = Instant::now() + Duration::from_secs(30);
                    }
                }
            }
            if Instant::now() < next_update {
                continue;
            }
            next_update = Instant::now() + PERIOD;
            let mut report = match &daemon {
                Some(d) => *d.report.lock().unwrap(),
                None => PtpReport {
                    state: PortState::Faulty,
                    ..PtpReport::default()
                },
            };
            let mut st = state.lock().unwrap();
            // PtpEnable can change, but not between this check and the end of the update.
            if !st.ptp.enabled {
                continue;
            }
            let (mono, ptp) = clock.read();
            let streaming = st.sources.iter().any(|s| s.acquiring);
            let (next, follows) = discipline.update(st.clock, mono, ptp, streaming);
            st.clock = next;
            report.locked = follows && matches!(report.state, PortState::Master | PortState::Slave);
            let before = std::mem::replace(&mut st.ptp.live, report);
            drop(st);
            if (before.state, before.locked) != (report.state, report.locked) {
                let text = format!(
                    "PTP: {:?}, {}, grandmaster {:016x}",
                    report.state,
                    if report.locked {
                        "locked"
                    } else {
                        "not locked"
                    },
                    report.grandmaster
                );
                if before.locked {
                    log::warn!("{text}");
                } else {
                    log::info!("{text}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000_000;

    /// A PTP clock with an offset that runs 20 ppm fast.
    fn ptp(mono: u64, offset: i64) -> u64 {
        (mono as i64 + offset + (mono / 50_000) as i64) as u64
    }

    #[test]
    fn the_monotonic_clock_counts_from_its_base() {
        let c = DeviceClock::monotonic_from(1000);
        assert_eq!((c.at(1500), c.at(900)), (500, 0));
    }

    #[test]
    fn the_device_clock_steps_to_ptp_when_no_stream_is_active() {
        let mut d = Discipline::default();
        let mut c = DeviceClock::monotonic_from(0);
        let offset = 1_600_000_000 * S as i64;
        for i in 1..5 {
            let follows;
            (c, follows) = d.update(c, i * S, ptp(i * S, offset), false);
            assert_eq!(c.at(i * S), ptp(i * S, offset));
            assert_eq!(follows, i > 2, "second {i}");
        }
        assert!(c.at(5 * S).abs_diff(ptp(5 * S, offset)) < 10);
    }

    #[test]
    fn a_small_difference_goes_away_with_no_jump_during_a_stream() {
        let mut d = Discipline::default();
        let mut c = DeviceClock::monotonic_from(0);
        for i in 1..5 {
            (c, _) = d.update(c, i * S, ptp(i * S, 0), false);
        }
        // The PTP clock steps back by 0.9 ms.
        let mut follows = true;
        for i in 5..60 {
            let before = c.at(i * S);
            (c, follows) = d.update(c, i * S, ptp(i * S, -900_000), true);
            assert_eq!(c.at(i * S), before, "a jump in second {i}");
            assert!(c.at((i + 1) * S) > before + S - 200_000);
        }
        assert!(follows);
        assert!(c.at(60 * S).abs_diff(ptp(60 * S, -900_000)) < 100);
    }

    #[test]
    fn a_rough_master_changes_the_speed_of_a_stream_only_a_little() {
        let mut d = Discipline::default();
        let mut c = DeviceClock::monotonic_from(0);
        for i in 1..5 {
            (c, _) = d.update(c, i * S, ptp(i * S, 0), false);
        }
        // The servo of ptp4l moves the clock 25 us forward and back, and one time by 600 us.
        for i in 5..100 {
            let offset = if i == 40 {
                600_000
            } else {
                [25_000, -25_000][i as usize % 2]
            };
            (c, _) = d.update(c, i * S, ptp(i * S, offset), true);
            let ppm = (c.at((i + 1) * S) - c.at(i * S)) as f64 / 1e3 - 1e6;
            assert!((-85.0..125.0).contains(&ppm), "{ppm} ppm in second {i}");
            assert!(c.at((i + 1) * S).abs_diff(ptp((i + 1) * S, 0)) < 160_000);
        }
    }

    #[test]
    fn a_large_difference_waits_until_no_stream_is_active() {
        let mut d = Discipline::default();
        let mut c = DeviceClock::monotonic_from(0);
        for i in 1..5 {
            (c, _) = d.update(c, i * S, ptp(i * S, 0), false);
        }
        for i in 5..20 {
            let follows;
            (c, follows) = d.update(c, i * S, ptp(i * S, 5 * S as i64), true);
            assert!(!follows);
            assert!(c.at(i * S).abs_diff(ptp(i * S, 0)) < 100, "second {i}");
        }
        (c, _) = d.update(c, 20 * S, ptp(20 * S, 5 * S as i64), false);
        assert_eq!(c.at(20 * S), ptp(20 * S, 5 * S as i64));
    }

    #[test]
    fn the_output_of_ptp4l_gives_the_report() {
        let mut r = PtpReport::default();
        let mut take = |line| {
            take_line(line, &mut r);
            r
        };
        let init = "ptp4l[1.0]: port 1 (eth0): INITIALIZING to LISTENING on INIT_COMPLETE";
        assert_eq!(take(init).state, PortState::Listening);
        take("ptp4l[1.1]: port 0 (/var/run/ptp4l): INITIALIZING to FAULTY on FAULT_DETECTED");
        let r1 = take("ptp4l[2.0]: selected local clock 66087f.fffe.2ba837 as best master");
        assert_eq!(r1.state, PortState::Listening);
        assert_eq!(
            r1.grandmaster,
            clock_identity([0x66, 0x08, 0x7f, 0x2b, 0xa8, 0x37])
        );
        take("ptp4l[2.1]: selected best master clock 001122.fffe.334455");
        take("ptp4l[2.2]: port 1 (eth0): UNCALIBRATED to SLAVE on MASTER_CLOCK_SELECTED");
        let r2 = take("ptp4l[3.0]: master offset        -42 s2 freq   -9 path delay    8642");
        assert_eq!((r2.state, r2.offset_ns), (PortState::Slave, -42));
        assert_eq!(r2.grandmaster, 0x0011_22ff_fe33_4455);
        assert_eq!(
            take("ptp4l[4.0]: rms   17 max   30 freq +5 +/- 2 delay 8 +/- 0").offset_ns,
            17
        );
        let lost = "ptp4l[5.0]: port 1 (eth0): SLAVE to MASTER on ANNOUNCE_RECEIPT_TIMEOUT_EXPIRES";
        let r3 = take(lost);
        assert_eq!((r3.state, r3.offset_ns), (PortState::Master, 0));
        assert_eq!(take("no prefix").state, PortState::Master);
    }
}
