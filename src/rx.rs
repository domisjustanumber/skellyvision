//! The `rx` command: a small GigE Vision receiver that checks a running bridge. It controls the
//! bridge, receives every stream, asks for lost packets, syncs to the bridge clock with the
//! timestamp latch, and prints one JSON line of statistics for each stream each second.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::client::{self, Controller, LatchSample, ReceivedFrame, StreamReceiver};
use crate::gev::consts::GVCP_PORT;
use crate::gev::regs::{chunk, feat};

/// Options of the `rx` command.
#[derive(Debug, Clone)]
pub struct RxOptions {
    /// The bridge address. None: broadcast discovery, and use the first answer.
    pub device: Option<SocketAddrV4>,
    pub seconds: u64,
    pub packet_sizes: Vec<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub exposure_us: Option<f64>,
    pub gain: Option<f64>,
    pub uvc_debug: bool,
    /// Save the first `save_frames` JPEGs of each stream in this folder.
    pub save_dir: Option<PathBuf>,
    pub save_frames: usize,
    /// Only these sources. Empty: all.
    pub sources: Vec<usize>,
    /// Write each timestamp latch sample to this CSV file.
    pub sync_log: Option<PathBuf>,
}

/// Statistics of one stream over one interval, or over the whole run.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StreamStats {
    pub stream: usize,
    pub seconds: f64,
    pub frames: u64,
    pub fps: f64,
    pub mbit_s: f64,
    pub incomplete: u64,
    /// Block ids that never arrived.
    pub missing_blocks: u64,
    pub frames_with_resend: u64,
    pub ts_recovered: u64,
    pub ts_fallback: u64,
    pub ts_auto_exposure: u64,
    /// Standard deviation of the frame interval from the timestamps, in microseconds.
    pub interval_jitter_us: f64,
    pub mean_interval_ms: f64,
    /// From mid-exposure (in host time, through the latch fit) to arrival of the last packet.
    pub exposure_to_arrival_ms: Option<f64>,
    pub jpeg_bytes_p50: u64,
    pub jpeg_bytes_p90: u64,
    pub jpeg_bytes_max: u64,
}

#[derive(Default)]
struct Acc {
    frames: u64,
    bytes: u64,
    incomplete: u64,
    missing: u64,
    resent: u64,
    src: [u64; 3],
    ts: Vec<u64>,
    lat: Vec<f64>,
    sizes: Vec<u64>,
}

impl Acc {
    fn add(&mut self, f: &ReceivedFrame, last_block: &mut Option<u64>, fit: Option<(f64, f64)>) {
        if let Some(l) = *last_block
            && f.block_id > l + 1
        {
            self.missing += f.block_id - l - 1;
        }
        *last_block = Some(f.block_id.max(last_block.unwrap_or(0)));
        if !f.complete {
            self.incomplete += 1;
            return;
        }
        self.frames += 1;
        self.bytes += f.payload.len() as u64;
        if f.resent > 0 {
            self.resent += 1;
        }
        if let Some(s) = f.chunk_u64(chunk::ID_TIMESTAMP_SOURCE)
            && (s as usize) < 3
        {
            self.src[s as usize] += 1;
        }
        self.ts.push(f.timestamp);
        let jpeg = f.jpeg();
        self.sizes.push(jpeg.len() as u64);
        if let Some((a, b)) = fit {
            let exp = f.chunk_f64(chunk::ID_EXPOSURE_TIME).unwrap_or(0.0);
            let mid = f.timestamp as f64 + exp * 500.0;
            let host = a + b * mid;
            self.lat.push((f.last_ns as f64 - host) / 1e6);
        }
    }

    fn stats(&self, stream: usize, seconds: f64) -> StreamStats {
        let d: Vec<f64> = self
            .ts
            .windows(2)
            .map(|w| w[1].saturating_sub(w[0]) as f64)
            .collect();
        let mean = if d.is_empty() {
            0.0
        } else {
            d.iter().sum::<f64>() / d.len() as f64
        };
        let var = if d.len() < 2 {
            0.0
        } else {
            d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (d.len() - 1) as f64
        };
        let mut sizes = self.sizes.clone();
        sizes.sort();
        let pct = |p: f64| -> u64 {
            if sizes.is_empty() {
                0
            } else {
                sizes[((sizes.len() - 1) as f64 * p) as usize]
            }
        };
        StreamStats {
            stream,
            seconds,
            frames: self.frames,
            fps: self.frames as f64 / seconds.max(1e-9),
            mbit_s: self.bytes as f64 * 8.0 / seconds.max(1e-9) / 1e6,
            incomplete: self.incomplete,
            missing_blocks: self.missing,
            frames_with_resend: self.resent,
            ts_recovered: self.src[0],
            ts_fallback: self.src[1],
            ts_auto_exposure: self.src[2],
            interval_jitter_us: var.sqrt() / 1e3,
            mean_interval_ms: mean / 1e6,
            exposure_to_arrival_ms: (!self.lat.is_empty())
                .then(|| self.lat.iter().sum::<f64>() / self.lat.len() as f64),
            jpeg_bytes_p50: pct(0.5),
            jpeg_bytes_p90: pct(0.9),
            jpeg_bytes_max: sizes.last().copied().unwrap_or(0),
        }
    }
}

#[derive(Serialize)]
struct SyncLine {
    sync: bool,
    samples: usize,
    best_rtt_us: f64,
    drift_ppm: f64,
    residual_rms_us: f64,
}

/// Runs the receiver. Stops after `seconds`, or when `stop` is set.
pub fn run(opts: &RxOptions, stop: Arc<AtomicBool>) -> Result<Vec<StreamStats>> {
    let device = match opts.device {
        Some(d) => d,
        None => {
            let found = client::discover(
                SocketAddrV4::new(Ipv4Addr::BROADCAST, GVCP_PORT),
                Duration::from_millis(500),
            )?;
            for d in &found {
                log::info!("found {} {:?} serial {:?}", d.addr, d.model, d.serial);
            }
            found
                .first()
                .context("no device answered the discovery")?
                .addr
        }
    };
    let mut c = Controller::connect(device)?;
    c.take_control(false)
        .context("take control (is another client in control?)")?;
    let n = c.read_reg(feat::SOURCE_COUNT)? as usize;
    let sources: Vec<usize> = if opts.sources.is_empty() {
        (0..n).collect()
    } else {
        opts.sources.clone()
    };
    if sources.iter().any(|s| *s >= n) {
        bail!("the bridge has {n} sources");
    }
    let local = c.local_ip()?;
    let mut rxs = Vec::new();
    for &s in &sources {
        let r = StreamReceiver::bind(local, device)?;
        if let Some(w) = opts.width {
            c.write_reg(client::source_reg(s, feat::WIDTH), w)?;
        }
        if let Some(h) = opts.height {
            c.write_reg(client::source_reg(s, feat::HEIGHT), h)?;
        }
        if let Some(f) = opts.fps {
            c.write_f64(client::source_reg(s, feat::FRAME_RATE), f)?;
        }
        if let Some(e) = opts.exposure_us {
            c.write_reg(client::source_reg(s, feat::EXPOSURE_AUTO), 0)?;
            c.write_f64(client::source_reg(s, feat::EXPOSURE_TIME), e)?;
        }
        if let Some(g) = opts.gain {
            c.write_f64(client::source_reg(s, feat::GAIN), g)?;
        }
        let size = client::negotiate_packet_size(&mut c, s, &r, &opts.packet_sizes)?;
        let w = c.read_reg(client::source_reg(s, feat::WIDTH))?;
        let h = c.read_reg(client::source_reg(s, feat::HEIGHT))?;
        let fps = c.read_f64(client::source_reg(s, feat::FRAME_RATE))?;
        log::info!("stream {s}: {w}x{h} at {fps} fps, packet size {size}");
        rxs.push((s, r));
    }
    client::enable_chunks(&mut c, opts.uvc_debug)?;

    let mut sync_log = match &opts.sync_log {
        Some(p) => {
            let mut f =
                BufWriter::new(File::create(p).with_context(|| format!("create {}", p.display()))?);
            writeln!(f, "t0_ns,t1_ns,device_ns")?;
            Some(f)
        }
        None => None,
    };

    let ctrl = Arc::new(Mutex::new(c));
    let fit: Arc<Mutex<Option<(f64, f64)>>> = Arc::default();
    let done = Arc::new(AtomicBool::new(false));
    let mut results = Vec::new();
    std::thread::scope(|scope| -> Result<()> {
        {
            let ctrl = ctrl.clone();
            let done = done.clone();
            scope.spawn(move || client::heartbeat(ctrl, Duration::from_millis(1000), done));
        }
        {
            // Timestamp latch: 8 samples every 2 s; the fit uses the last 120.
            let ctrl = ctrl.clone();
            let done = done.clone();
            let fit = fit.clone();
            scope.spawn(move || {
                let mut samples: Vec<LatchSample> = Vec::new();
                let mut next = Instant::now();
                while !done.load(Ordering::Relaxed) {
                    if Instant::now() < next {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                    next += Duration::from_secs(2);
                    for _ in 0..8 {
                        if let Ok(s) = ctrl.lock().unwrap().latch() {
                            if let Some(f) = &mut sync_log
                                && let Err(e) = writeln!(f, "{},{},{}", s.t0, s.t1, s.device)
                            {
                                log::warn!("cannot write the sync log: {e}");
                                sync_log = None;
                            }
                            samples.push(s);
                        }
                    }
                    if samples.len() > 120 {
                        samples.drain(..samples.len() - 120);
                    }
                    if let Some((a, b, rms)) = client::fit_latch(&samples, 0.25) {
                        *fit.lock().unwrap() = Some((a, b));
                        let best = samples.iter().map(|s| s.rtt()).min().unwrap_or(0);
                        let line = SyncLine {
                            sync: true,
                            samples: samples.len(),
                            best_rtt_us: best as f64 / 1e3,
                            drift_ppm: (b - 1.0) * 1e6,
                            residual_rms_us: rms / 1e3,
                        };
                        println!("{}", serde_json::to_string(&line).unwrap());
                    }
                }
            });
        }
        for &(s, _) in &rxs {
            ctrl.lock()
                .unwrap()
                .write_reg(client::source_reg(s, feat::ACQUISITION_START), 1)?;
        }
        let start = Instant::now();
        let end = start + Duration::from_secs(opts.seconds.max(1));
        let mut handles = Vec::new();
        for (s, mut r) in rxs.drain(..) {
            let fit = fit.clone();
            let stop = stop.clone();
            let save = opts.save_dir.clone().map(|d| (d, opts.save_frames));
            handles.push(scope.spawn(move || {
                let mut total = Acc::default();
                let mut tick = Acc::default();
                let mut last_block = None;
                let mut tick_block = None;
                let mut tick_start = Instant::now();
                let mut saved = 0usize;
                while Instant::now() < end && !stop.load(Ordering::Relaxed) {
                    for f in r.poll(Duration::from_millis(50)) {
                        let fit = *fit.lock().unwrap();
                        total.add(&f, &mut last_block, fit);
                        tick.add(&f, &mut tick_block, fit);
                        if let Some((dir, max)) = &save
                            && saved < *max
                            && f.complete
                        {
                            let p = dir.join(format!("s{s}_{:06}.jpg", f.block_id));
                            if let Err(e) = std::fs::write(&p, trim_padding(f.jpeg())) {
                                log::warn!("save {}: {e}", p.display());
                            }
                            saved += 1;
                        }
                    }
                    if tick_start.elapsed() >= Duration::from_secs(1) {
                        let st = tick.stats(s, tick_start.elapsed().as_secs_f64());
                        println!("{}", serde_json::to_string(&st).unwrap());
                        tick = Acc::default();
                        tick_start = Instant::now();
                    }
                }
                total.stats(s, start.elapsed().as_secs_f64())
            }));
        }
        for h in handles {
            results.push(h.join().expect("receiver thread"));
        }
        let mut c = ctrl.lock().unwrap();
        for st in &results {
            let _ = c.write_reg(client::source_reg(st.stream, feat::ACQUISITION_STOP), 1);
        }
        let _ = c.release();
        done.store(true, Ordering::Relaxed);
        Ok(())
    })?;
    Ok(results)
}

/// The JPEG without the zero bytes after its end-of-image marker.
pub fn trim_padding(jpeg: &[u8]) -> &[u8] {
    let mut end = jpeg.len();
    for _ in 0..3 {
        if end >= 2 && jpeg[end - 1] == 0 && jpeg[end - 2] != 0xFF {
            end -= 1;
        }
    }
    &jpeg[..end]
}

/// Totals by stream, for the summary line.
pub fn summary(stats: &[StreamStats]) -> BTreeMap<String, serde_json::Value> {
    let mut m = BTreeMap::new();
    m.insert("summary".into(), serde_json::json!(true));
    m.insert("streams".into(), serde_json::to_value(stats).unwrap());
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_is_trimmed_after_eoi() {
        assert_eq!(
            trim_padding(&[0xFF, 0xD8, 1, 0xFF, 0xD9, 0, 0]),
            &[0xFF, 0xD8, 1, 0xFF, 0xD9]
        );
        assert_eq!(
            trim_padding(&[0xFF, 0xD8, 1, 0xFF, 0xD9]),
            &[0xFF, 0xD8, 1, 0xFF, 0xD9]
        );
    }
}
