//! Start-of-exposure recovery from the UVC clock (spec section 6).
//!
//! Each SCR gives the device clock (STC) and the device USB frame number (SOF) at one instant.
//! Each metadata block gives the host monotonic time and the host USB frame number at one
//! instant. Both frame numbers count the same bus frames (1 ms), so:
//!
//! 1. Fit A maps the device clock to the bus frame count, from (STC, device SOF) pairs.
//! 2. Fit B maps the bus frame count to host monotonic time, from (host SOF, host ns) pairs.
//! 3. A frame's PTS (device clock at start of capture) goes through fit A, then fit B.
//!
//! This is the method of uvcvideo's `hw_timestamps` option, done in userspace. The frame
//! numbers are integers, so each fit has a bias of half a frame; the two biases cancel because
//! both sides read the counter the same way.
//!
//! If the SOF fits fail their checks (some cameras, and some USB 3 hosts, count frames in other
//! units), a second method maps the device clock straight to host time: a least-squares slope,
//! and an intercept at a low percentile of the residuals (the transfers with the least delay).
//! It reads late by the shortest transfer delay; the per-model offset from the LED test takes
//! that out. If both fail, the caller uses the fallback timestamp.

use std::collections::VecDeque;

use crate::frame::TimestampSource;

/// One SCR with the host facts of the block that carried it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockSample {
    pub host_ns: u64,
    pub host_sof: u16,
    pub stc: u32,
    pub dev_sof: u16,
}

/// How a timestamp was recovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Sof,
    Envelope,
}

#[derive(Debug, Clone, Copy)]
struct Unwrapped {
    host_ns: u64,
    host_f: i64,
    dev_f: i64,
    stc: i64,
}

/// A line y = y0 + slope * (x - x0).
#[derive(Debug, Clone, Copy)]
struct Line {
    x0: f64,
    y0: f64,
    slope: f64,
}

impl Line {
    fn at(&self, x: f64) -> f64 {
        self.y0 + self.slope * (x - self.x0)
    }
}

fn least_squares(pts: &[(f64, f64)]) -> Option<Line> {
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut sxx, mut sxy) = (0.0, 0.0);
    for (x, y) in pts {
        sxx += (x - mx) * (x - mx);
        sxy += (x - mx) * (y - my);
    }
    if sxx <= 0.0 {
        return None;
    }
    Some(Line {
        x0: mx,
        y0: my,
        slope: sxy / sxx,
    })
}

/// Least squares, then again without the points far from the first line.
fn robust_fit(pts: &[(f64, f64)], min_tol: f64) -> Option<Line> {
    let l = least_squares(pts)?;
    let tol = (4.0 * median_distance(pts, &l)).max(min_tol);
    let kept: Vec<(f64, f64)> = pts
        .iter()
        .copied()
        .filter(|(x, y)| (y - l.at(*x)).abs() <= tol)
        .collect();
    if kept.len() * 2 < pts.len() {
        return Some(l);
    }
    least_squares(&kept)
}

/// The median distance of the points from a line.
fn median_distance(pts: &[(f64, f64)], l: &Line) -> f64 {
    let mut r: Vec<f64> = pts.iter().map(|(x, y)| (y - l.at(*x)).abs()).collect();
    r.sort_by(f64::total_cmp);
    r[r.len() / 2]
}

#[derive(Debug, Clone, Copy)]
struct Model {
    method: Method,
    /// Device clock to bus frames (Sof), or to host ns (Envelope).
    a: Line,
    /// Bus frames to host ns (Sof only).
    b: Line,
}

/// Settings of the clock recovery.
#[derive(Debug, Clone, Copy)]
pub struct ClockConfig {
    /// `dwClockFrequency` from the camera's descriptors, if known.
    pub nominal_hz: Option<f64>,
    /// How much host time the fits use.
    pub window_ns: u64,
    /// The least samples and host time span for a fit.
    pub min_samples: usize,
    pub min_span_ns: u64,
    /// The largest difference between the fitted clock rate and `nominal_hz` that still agrees
    /// with it.
    pub rate_tolerance: f64,
    /// The percentile of the residuals that sets the envelope intercept.
    pub envelope_percentile: f64,
    /// Whether the host USB frame numbers are known. Windows gives no host frame number, so
    /// there only the envelope method can work.
    pub use_sof: bool,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            nominal_hz: None,
            window_ns: 1_000_000_000,
            min_samples: 16,
            min_span_ns: 200_000_000,
            rate_tolerance: 0.02,
            envelope_percentile: 0.05,
            use_sof: true,
        }
    }
}

/// The clock model of one camera.
pub struct UvcClock {
    cfg: ClockConfig,
    samples: VecDeque<Unwrapped>,
    last_raw: Option<ClockSample>,
    model: Option<Model>,
    model_at_ns: u64,
    resets: u64,
}

/// The part of a USB frame number that every counter has. The device counter wraps at 2048. The
/// host counter wraps at 2048 on xHCI, but at 256, 512 or 1024 on EHCI, where it is the size of the
/// periodic schedule. All of these are multiples of 256, so only the low 8 bits are compared.
const SOF_COMMON: i64 = 256;
/// The largest median distance of the device frame numbers from their fit, in frames. A device
/// that counts in other units is far above it.
const MAX_SOF_SPREAD: f64 = 1.0;
/// The largest median distance of the host times from their fit, when the fitted rate is not the
/// rate that the camera declares.
const MAX_HOST_SPREAD_NS: f64 = 2_000_000.0;
/// The device clock rates that are possible.
const RATE_RANGE_HZ: std::ops::RangeInclusive<f64> = 1e5..=2e9;
const FRAME_NS: f64 = 1_000_000.0;

fn fold_sof(d: i64) -> i64 {
    let d = d.rem_euclid(SOF_COMMON);
    if d >= SOF_COMMON / 2 {
        d - SOF_COMMON
    } else {
        d
    }
}

impl UvcClock {
    pub fn new(cfg: ClockConfig) -> Self {
        Self {
            cfg,
            samples: VecDeque::new(),
            last_raw: None,
            model: None,
            model_at_ns: 0,
            resets: 0,
        }
    }

    /// Forgets every sample: call it when streaming starts.
    pub fn reset(&mut self) {
        self.samples.clear();
        self.last_raw = None;
        self.model = None;
    }

    /// How often the device clock jumped and the model started again.
    pub fn resets(&self) -> u64 {
        self.resets
    }

    pub fn add(&mut self, s: ClockSample) {
        let u = match (self.last_raw, self.samples.back()) {
            (Some(prev), Some(last)) => {
                if s.host_ns <= prev.host_ns && s.stc == prev.stc {
                    return;
                }
                let dns = s.host_ns.saturating_sub(prev.host_ns) as f64;
                let raw = (s.host_sof as i64 - prev.host_sof as i64).rem_euclid(SOF_COMMON);
                let k = ((dns / FRAME_NS - raw as f64) / SOF_COMMON as f64).round() as i64;
                let host_f = last.host_f + raw + k * SOF_COMMON;
                let dstc = s.stc.wrapping_sub(prev.stc) as i32 as i64;
                if dstc < 0 || dns > 10e9 {
                    // The device clock went back, or a long gap: start again.
                    self.resets += 1;
                    self.reset();
                    return self.add(s);
                }
                Unwrapped {
                    host_ns: s.host_ns,
                    host_f,
                    dev_f: host_f + fold_sof(s.dev_sof as i64 - s.host_sof as i64),
                    stc: last.stc + dstc,
                }
            }
            _ => {
                let host_f = s.host_sof as i64;
                Unwrapped {
                    host_ns: s.host_ns,
                    host_f,
                    dev_f: host_f + fold_sof(s.dev_sof as i64 - s.host_sof as i64),
                    stc: s.stc as i64,
                }
            }
        };
        self.last_raw = Some(s);
        self.samples.push_back(u);
        while let Some(f) = self.samples.front() {
            if f.host_ns + self.cfg.window_ns < u.host_ns || self.samples.len() > 4000 {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// Whether the rate agrees with the rate that the camera declares. A camera can declare a
    /// wrong rate, so a fit with a small spread is good without it.
    fn declared_rate(&self, hz: f64) -> bool {
        self.cfg
            .nominal_hz
            .is_some_and(|n| n > 0.0 && (hz / n - 1.0).abs() <= self.cfg.rate_tolerance)
    }

    fn fit(&self) -> Option<Model> {
        let n = self.samples.len();
        if n < self.cfg.min_samples {
            return None;
        }
        let span = self.samples.back()?.host_ns - self.samples.front()?.host_ns;
        if span < self.cfg.min_span_ns {
            return None;
        }
        let s0 = self.samples[0];
        // Fit A: device clock to bus frames.
        let pa: Vec<(f64, f64)> = self
            .samples
            .iter()
            .map(|u| ((u.stc - s0.stc) as f64, (u.dev_f - s0.dev_f) as f64))
            .collect();
        // Fit B: bus frames to host ns.
        let pb: Vec<(f64, f64)> = self
            .samples
            .iter()
            .map(|u| {
                (
                    (u.host_f - s0.host_f) as f64,
                    (u.host_ns - s0.host_ns) as f64,
                )
            })
            .collect();
        if !self.cfg.use_sof {
            // No host frame numbers: skip to the envelope.
        } else if let (Some(a), Some(b)) = (robust_fit(&pa, 1.5), robust_fit(&pb, 50_000.0)) {
            let hz = 1000.0 / a.slope;
            let b_ok = (b.slope / FRAME_NS - 1.0).abs() < 1e-3;
            let a_ok = median_distance(&pa, &a) <= MAX_SOF_SPREAD;
            if a.slope > 0.0 && RATE_RANGE_HZ.contains(&hz) && a_ok && b_ok {
                return Some(Model {
                    method: Method::Sof,
                    a: Line {
                        x0: a.x0 + s0.stc as f64,
                        y0: a.y0 + s0.dev_f as f64,
                        slope: a.slope,
                    },
                    b: Line {
                        x0: b.x0 + s0.host_f as f64,
                        y0: b.y0 + s0.host_ns as f64,
                        slope: b.slope,
                    },
                });
            }
        }
        // The envelope: device clock straight to host ns.
        let pc: Vec<(f64, f64)> = self
            .samples
            .iter()
            .map(|u| ((u.stc - s0.stc) as f64, (u.host_ns - s0.host_ns) as f64))
            .collect();
        let c = least_squares(&pc)?;
        let hz = 1e9 / c.slope;
        if c.slope <= 0.0 || !RATE_RANGE_HZ.contains(&hz) {
            return None;
        }
        if !self.declared_rate(hz) && median_distance(&pc, &c) > MAX_HOST_SPREAD_NS {
            return None;
        }
        let mut r: Vec<f64> = pc.iter().map(|(x, y)| y - c.at(*x)).collect();
        r.sort_by(f64::total_cmp);
        let low = r[((r.len() - 1) as f64 * self.cfg.envelope_percentile) as usize];
        Some(Model {
            method: Method::Envelope,
            a: Line {
                x0: c.x0 + s0.stc as f64,
                y0: c.y0 + low + s0.host_ns as f64,
                slope: c.slope,
            },
            b: Line {
                x0: 0.0,
                y0: 0.0,
                slope: 1.0,
            },
        })
    }

    /// The fitted device clock rate in Hz, if there is a model.
    pub fn clock_hz(&mut self) -> Option<f64> {
        let m = self.current_model()?;
        Some(match m.method {
            Method::Sof => 1000.0 / m.a.slope,
            Method::Envelope => 1e9 / m.a.slope,
        })
    }

    fn current_model(&mut self) -> Option<Model> {
        let newest = self.samples.back()?.host_ns;
        if self.model.is_none() || newest >= self.model_at_ns + 50_000_000 {
            self.model = self.fit();
            self.model_at_ns = newest;
        }
        self.model
    }

    /// Converts a PTS to host CLOCK_MONOTONIC ns.
    pub fn convert(&mut self, pts: u32) -> Option<(u64, Method)> {
        let m = self.current_model()?;
        let raw = self.last_raw?;
        let last = self.samples.back()?;
        // The PTS is near the newest STC: before it, or a little after.
        let back = raw.stc.wrapping_sub(pts);
        let pts_u = if back < 0x8000_0000 {
            last.stc - back as i64
        } else {
            last.stc + pts.wrapping_sub(raw.stc) as i64
        };
        let host = match m.method {
            Method::Sof => m.b.at(m.a.at(pts_u as f64)),
            Method::Envelope => m.a.at(pts_u as f64),
        };
        (host > 0.0).then_some((host.round() as u64, m.method))
    }
}

/// The longest time that [`next_timestamp`] holds the timestamps for the recovered clock.
const MAX_HOLD_NS: u64 = 200_000_000;

/// The timestamp of a frame, and whether it is recovered. Each timestamp is later than `last`.
///
/// A recovered timestamp can be earlier than the fallback timestamp of the frame before it. A new
/// fallback timestamp would then also be too late for the next frame, and the recovered clock
/// could stay unused for a long time. So the timestamps hold until the recovered clock passes them.
pub fn next_timestamp(last: u64, fallback: u64, recovered: Option<u64>) -> (u64, bool) {
    match recovered {
        Some(t) if t > last => (t, true),
        Some(t) if last - t <= MAX_HOLD_NS => (last + 1, false),
        _ => (fallback.max(last + 1), false),
    }
}

/// A recovered time that is older than this at the arrival of its frame is wrong.
const MAX_AGE_NS: u64 = 2_000_000_000;

/// Gives each frame of one UVC camera its start-of-exposure timestamp.
pub struct FrameTimer {
    /// The camera, for the log.
    name: String,
    clock: UvcClock,
    model_offset_ns: i64,
    fallback_latency_ns: u64,
    last: u64,
    reported: bool,
}

impl FrameTimer {
    pub fn new(
        name: String,
        cfg: ClockConfig,
        model_offset_ns: i64,
        fallback_latency_ns: u64,
    ) -> Self {
        Self {
            name,
            clock: UvcClock::new(cfg),
            model_offset_ns,
            fallback_latency_ns,
            last: 0,
            reported: false,
        }
    }

    /// Forgets the earlier stream: call it when streaming starts.
    pub fn reset(&mut self) {
        self.clock.reset();
        self.last = 0;
    }

    pub fn add(&mut self, s: ClockSample) {
        self.clock.add(s);
    }

    /// The timestamp of a frame, from its PTS. `system_ns` is the time that the operating system
    /// gave the frame. The fallback is `fallback_latency_ns` before it.
    pub fn timestamp(
        &mut self,
        pts: Option<u32>,
        system_ns: u64,
        arrival_ns: u64,
    ) -> (u64, TimestampSource) {
        let recovered = pts.and_then(|pts| self.clock.convert(pts));
        let time = recovered
            .map(|(host, _)| (host as i64 + self.model_offset_ns).max(0) as u64)
            .filter(|t| *t <= arrival_ns && arrival_ns - t < MAX_AGE_NS);
        let fallback = system_ns.saturating_sub(self.fallback_latency_ns);
        let (ts, ok) = next_timestamp(self.last, fallback, time);
        self.last = ts;
        if let (true, false, Some((_, method))) = (ok, self.reported, recovered) {
            self.reported = true;
            log::info!(
                "{}: UVC clock recovered ({method:?}), fitted rate {:?} Hz",
                self.name,
                self.clock.clock_hz()
            );
        }
        let source = if ok {
            TimestampSource::Recovered
        } else {
            TimestampSource::Fallback
        };
        (ts, source)
    }
}

/// A simulated camera and host for the tests: a device clock with its own rate and drift, a USB
/// bus clock, and transfer delays.
#[cfg(test)]
pub(crate) mod sim {
    use super::*;

    pub struct Sim {
        pub hz: f64,
        pub dev_ppm: f64,
        pub bus_ppm: f64,
        pub stc0: u32,
        pub frame0: i64,
        pub t0: u64,
        pub seed: u64,
    }

    impl Sim {
        pub fn rand(&mut self) -> f64 {
            // xorshift64*
            self.seed ^= self.seed >> 12;
            self.seed ^= self.seed << 25;
            self.seed ^= self.seed >> 27;
            (self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }

        pub fn stc(&self, t: u64) -> u32 {
            let ticks = (t - self.t0) as f64 * 1e-9 * self.hz * (1.0 + self.dev_ppm * 1e-6);
            self.stc0.wrapping_add((ticks as u64 & 0xFFFF_FFFF) as u32)
        }

        pub fn frame(&self, t: u64) -> u16 {
            let f = ((t - self.t0) as f64 / (FRAME_NS * (1.0 + self.bus_ppm * 1e-6))).floor()
                as i64
                + self.frame0;
            f.rem_euclid(2048) as u16
        }

        /// A sample that the device takes at `t_dev` and the host handles after a delay.
        pub fn sample(&mut self, t_dev: u64) -> ClockSample {
            let delay = 100_000 + (self.rand() * 500_000.0) as u64;
            let t_host = t_dev + delay;
            ClockSample {
                host_ns: t_host + (self.rand() * 3_000.0) as u64,
                host_sof: self.frame(t_host),
                stc: self.stc(t_dev),
                dev_sof: self.frame(t_dev),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sim::Sim;
    use super::*;

    fn run(sim: &mut Sim, cfg: ClockConfig, seconds: u64) -> (UvcClock, Vec<(u64, u32)>) {
        let mut c = UvcClock::new(cfg);
        let mut truth = Vec::new();
        let end = sim.t0 + seconds * 1_000_000_000;
        let mut t = sim.t0 + 1_000;
        let mut next_frame = sim.t0 + 20_000_000;
        while t < end {
            let s = sim.sample(t);
            c.add(s);
            if t >= next_frame {
                truth.push((t - 8_000_000, sim.stc(t - 8_000_000)));
                next_frame += 8_333_333;
            }
            t += 1_000_000 + (sim.rand() * 200_000.0) as u64;
        }
        (c, truth)
    }

    fn base(seed: u64) -> Sim {
        Sim {
            hz: 48_000_000.0,
            dev_ppm: 40.0,
            bus_ppm: -15.0,
            stc0: 0xFFF0_0000,
            frame0: 2040,
            t0: 5_000_000_000_000,
            seed,
        }
    }

    #[test]
    fn the_recovered_clock_takes_over_from_a_later_fallback() {
        const FRAME: u64 = 8_333_333;
        let mut last = 0;
        let mut sources = Vec::new();
        for i in 1..=20u64 {
            let fallback = 1_000_000_000 + i * FRAME;
            // The recovered time starts at frame 5. It is 19 ms earlier than the fallback.
            let recovered = (i >= 5).then_some(fallback - 19_000_000);
            let (ts, ok) = next_timestamp(last, fallback, recovered);
            assert!(ts > last);
            last = ts;
            sources.push(ok);
        }
        assert_eq!(sources.iter().position(|ok| *ok), Some(6));
        assert!(sources[6..].iter().all(|ok| *ok));
        // A recovered time that is far back does not hold the timestamps.
        assert_eq!(
            next_timestamp(5_000_000_000, 5_008_000_000, Some(1_000_000_000)),
            (5_008_000_000, false)
        );
    }

    /// A timer with the clock samples of a camera, and a PTS with its true time.
    fn timer(model_offset_ns: i64) -> (FrameTimer, u64, u32) {
        let cfg = ClockConfig::default();
        let (clock, truth) = run(&mut base(7), cfg, 2);
        let mut t = FrameTimer::new("test".into(), cfg, model_offset_ns, 30_000);
        t.clock = clock;
        let (true_ns, pts) = truth[truth.len() - 1];
        (t, true_ns, pts)
    }

    #[test]
    fn the_frame_timer_adds_the_model_offset_to_the_recovered_time() {
        for offset in [0, 250_000, -250_000] {
            let (mut t, truth, pts) = timer(offset);
            let arrival = truth + 10_000_000;
            let (ts, source) = t.timestamp(Some(pts), arrival, arrival);
            assert_eq!(source, TimestampSource::Recovered);
            let (recovered, _) = t.clock.convert(pts).unwrap();
            assert_eq!(ts as i64, recovered as i64 + offset);
        }
    }

    #[test]
    fn the_frame_timer_refuses_a_recovered_time_that_cannot_be_right() {
        // The time is after the arrival of the frame, or 2 s before it.
        for arrival_after in [-5_000_000, 2_100_000_000] {
            let (mut t, truth, pts) = timer(0);
            let arrival = (truth as i64 + arrival_after) as u64;
            let (ts, source) = t.timestamp(Some(pts), arrival, arrival);
            assert_eq!(source, TimestampSource::Fallback);
            assert_eq!(ts, arrival - 30_000);
        }
    }

    #[test]
    fn the_frame_timer_falls_back_to_the_system_time_and_its_timestamps_increase() {
        let mut t = FrameTimer::new("test".into(), ClockConfig::default(), 0, 30_000);
        // No PTS, and no clock samples for a PTS.
        assert_eq!(
            t.timestamp(None, 1_000_000, 1_500_000),
            (970_000, TimestampSource::Fallback)
        );
        assert_eq!(
            t.timestamp(Some(7), 1_000_000, 1_500_000),
            (970_001, TimestampSource::Fallback)
        );
        // A new stream does not wait for the times of the stream before it.
        t.reset();
        assert_eq!(t.timestamp(None, 500_000, 500_000).0, 470_000);
    }

    #[test]
    fn sof_method_recovers_exposure_time_within_microseconds() {
        let mut sim = base(7);
        let (mut c, truth) = run(
            &mut sim,
            ClockConfig {
                nominal_hz: Some(48e6),
                ..Default::default()
            },
            5,
        );
        let mut worst = 0.0f64;
        for (t, pts) in truth.iter().rev().take(20) {
            let (got, m) = c.convert(*pts).unwrap();
            assert_eq!(m, Method::Sof);
            worst = worst.max((got as f64 - *t as f64).abs());
        }
        assert!(worst < 30_000.0, "worst error {worst} ns");
        // The rate is in bus time, which runs 15 ppm fast here; one window gives a few ppm.
        let hz = c.clock_hz().unwrap();
        assert!((hz / 48e6 - 1.0 - 25e-6).abs() < 2e-5, "{hz}");
    }

    #[test]
    fn sof_method_works_when_the_host_frame_number_wraps_early() {
        // The host frame number of an EHCI controller wraps at the size of its periodic schedule:
        // 512 on the RV1126B.
        for wrap in [256, 512, 1024, 2048] {
            let mut sim = base(13);
            let mut c = UvcClock::new(ClockConfig {
                nominal_hz: Some(48e6),
                ..Default::default()
            });
            let mut t = sim.t0 + 1_000;
            let mut next_frame = sim.t0 + 1_000_000_000;
            let mut worst = 0.0f64;
            while t < sim.t0 + 6_000_000_000 {
                let mut s = sim.sample(t);
                s.host_sof %= wrap;
                c.add(s);
                if t >= next_frame {
                    let start = t - 8_000_000;
                    let (got, m) = c.convert(sim.stc(start)).unwrap();
                    assert_eq!(m, Method::Sof, "wrap {wrap}");
                    let err = (got as f64 - start as f64).abs();
                    assert!(err < 60_000.0, "wrap {wrap}: error {err} ns");
                    worst = worst.max(err);
                    next_frame += 8_333_333;
                }
                t += 1_000_000 + (sim.rand() * 200_000.0) as u64;
            }
            println!("wrap {wrap}: worst {worst} ns");
        }
    }

    #[test]
    fn envelope_method_takes_over_when_the_sof_does_not_count_bus_frames() {
        let mut sim = base(11);
        let mut c = UvcClock::new(ClockConfig {
            nominal_hz: Some(48e6),
            ..Default::default()
        });
        let mut last = (0, 0);
        let mut t = sim.t0 + 1_000;
        while t < sim.t0 + 3_000_000_000 {
            let mut s = sim.sample(t);
            // A device that reports its SOF in other units.
            s.dev_sof = ((s.dev_sof as u32 * 8) & 0x7FF) as u16;
            c.add(s);
            last = (t, sim.stc(t));
            t += 1_000_000;
        }
        let (got, m) = c.convert(last.1).unwrap();
        assert_eq!(m, Method::Envelope);
        // Late by about the shortest transfer delay (100 us in the simulation).
        let err = got as f64 - last.0 as f64;
        assert!((50_000.0..200_000.0).contains(&err), "error {err} ns");
    }

    #[test]
    fn envelope_method_works_with_one_scr_for_each_frame_and_no_host_frame_numbers() {
        // Windows: one UVC header for each frame, and no host USB frame number.
        let mut sim = base(5);
        let mut c = UvcClock::new(ClockConfig {
            nominal_hz: Some(48e6),
            use_sof: false,
            ..Default::default()
        });
        let mut last = (0, 0);
        let mut t = sim.t0 + 1_000;
        while t < sim.t0 + 3_000_000_000 {
            let mut s = sim.sample(t);
            s.host_sof = 0;
            c.add(s);
            last = (t, sim.stc(t));
            t += 8_333_333;
        }
        let (got, m) = c.convert(last.1).unwrap();
        assert_eq!(m, Method::Envelope);
        let err = got as f64 - last.0 as f64;
        assert!((0.0..300_000.0).contains(&err), "error {err} ns");
    }

    #[test]
    fn a_wrong_declared_rate_does_not_stop_the_recovery() {
        // The Global Shutter Camera (32e4:5234) declares 48 MHz and runs at 124.69 MHz.
        for use_sof in [true, false] {
            let mut sim = base(3);
            sim.hz = 124.69e6;
            let cfg = ClockConfig {
                nominal_hz: Some(48e6),
                use_sof,
                ..Default::default()
            };
            let (mut c, truth) = run(&mut sim, cfg, 3);
            let (t, pts) = *truth.last().unwrap();
            let (got, _) = c.convert(pts).unwrap();
            assert!((got as f64 - t as f64).abs() < 300_000.0, "{got} for {t}");
            assert!((c.clock_hz().unwrap() / 124.69e6 - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn a_device_clock_with_no_steady_rate_gives_no_timestamp() {
        let mut sim = base(3);
        let mut c = UvcClock::new(ClockConfig {
            nominal_hz: Some(48e6),
            ..Default::default()
        });
        let mut stc = 0u32;
        for i in 0..2000 {
            let mut s = sim.sample(sim.t0 + 1_000 + i * 1_000_000);
            stc = stc.wrapping_add((sim.rand() * 400_000.0) as u32);
            s.stc = stc;
            c.add(s);
        }
        assert!(c.convert(stc).is_none());
    }

    #[test]
    fn too_few_samples_give_no_timestamp() {
        let mut sim = base(5);
        let mut c = UvcClock::new(ClockConfig::default());
        for i in 0..5 {
            c.add(sim.sample(sim.t0 + i * 1_000_000));
        }
        assert!(c.convert(sim.stc(sim.t0)).is_none());
    }

    #[test]
    fn a_device_clock_jump_restarts_the_model() {
        let mut sim = base(9);
        let mut c = UvcClock::new(ClockConfig::default());
        let mut t = sim.t0 + 1_000;
        for _ in 0..400 {
            c.add(sim.sample(t));
            t += 1_000_000;
        }
        assert!(c.convert(sim.stc(t - 5_000_000)).is_some());
        sim.stc0 = sim.stc0.wrapping_sub(1_000_000_000);
        c.add(sim.sample(t));
        assert_eq!(c.resets(), 1);
        assert!(c.convert(sim.stc(t)).is_none());
    }
}
