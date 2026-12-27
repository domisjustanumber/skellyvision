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
use crate::frame::PayloadKind;
use crate::gev::consts::GVCP_PORT;
use crate::gev::regs::{chunk, feat};

/// Options of the `rx` command.
#[derive(Debug, Clone, clap::Args)]
pub struct RxOptions {
    /// The bridge address, IP or IP:port. Without it, broadcast discovery picks the first.
    #[arg(long, value_parser = parse_device)]
    pub device: Option<SocketAddrV4>,
    #[arg(long, default_value_t = 10)]
    pub seconds: u64,
    /// Packet sizes to try with the test packet, largest first.
    #[arg(long, value_delimiter = ',', default_value = "9000,1500")]
    pub packet_sizes: Vec<u32>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
    #[arg(long)]
    pub fps: Option<f64>,
    #[arg(long)]
    pub exposure_us: Option<f64>,
    #[arg(long)]
    pub gain: Option<f64>,
    /// Also send the raw PTS and SCR of each frame in the debug chunk.
    #[arg(long)]
    pub uvc_debug: bool,
    /// Save the first frames of each stream in this folder.
    #[arg(long)]
    pub save_dir: Option<PathBuf>,
    #[arg(long, default_value_t = 30)]
    pub save_frames: usize,
    /// Only these sources, for example 0,1.
    #[arg(long, value_delimiter = ',')]
    pub sources: Vec<usize>,
    /// Write each timestamp latch sample to this CSV file: host time before and after, and
    /// device time, in ns.
    #[arg(long)]
    pub sync_log: Option<PathBuf>,
}

fn parse_device(s: &str) -> Result<SocketAddrV4> {
    if let Ok(a) = s.parse::<SocketAddrV4>() {
        return Ok(a);
    }
    let ip: Ipv4Addr = s
        .parse()
        .with_context(|| format!("{s:?} is not an IPv4 address"))?;
    Ok(SocketAddrV4::new(ip, GVCP_PORT))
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
    pub ts_csi_frame_start: u64,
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
    /// Frames by the value of [`TimestampSource`](crate::frame::TimestampSource).
    src: [u64; 4],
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
            && let Some(count) = self.src.get_mut(s as usize)
        {
            *count += 1;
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
        let (mean, sd) = interval_stats(&self.ts);
        let mut sizes = self.sizes.clone();
        sizes.sort();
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
            ts_csi_frame_start: self.src[3],
            interval_jitter_us: sd / 1e3,
            mean_interval_ms: mean / 1e6,
            exposure_to_arrival_ms: (!self.lat.is_empty())
                .then(|| self.lat.iter().sum::<f64>() / self.lat.len() as f64),
            jpeg_bytes_p50: percentile(&sizes, 0.5),
            jpeg_bytes_p90: percentile(&sizes, 0.9),
            jpeg_bytes_max: sizes.last().copied().unwrap_or(0),
        }
    }
}

/// The mean and the standard deviation of the intervals between timestamps, in nanoseconds.
pub(crate) fn interval_stats(ts: &[u64]) -> (f64, f64) {
    let d: Vec<f64> = ts
        .windows(2)
        .map(|w| w[1].saturating_sub(w[0]) as f64)
        .collect();
    let mean = d.iter().sum::<f64>() / d.len().max(1) as f64;
    let sum = d.iter().map(|x| (x - mean).powi(2)).sum::<f64>();
    (mean, (sum / d.len().saturating_sub(1).max(1) as f64).sqrt())
}

/// The value at the part `q` of sorted values, or 0 when there are none.
pub(crate) fn percentile(sorted: &[u64], q: f64) -> u64 {
    let last = sorted.len().saturating_sub(1) as f64;
    sorted.get((last * q) as usize).copied().unwrap_or(0)
}

#[derive(Serialize)]
struct SyncLine {
    sync: bool,
    samples: usize,
    best_rtt_us: f64,
    drift_ppm: f64,
    residual_rms_us: f64,
}

/// Sets the flag when it goes out of scope, also on an error or a panic.
struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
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
    if let Some(d) = &opts.save_dir {
        std::fs::create_dir_all(d).with_context(|| format!("make {}", d.display()))?;
    }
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
        let mut r = StreamReceiver::bind(local, device)?;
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
        let size = client::negotiate_packet_size(&mut c, s, &mut r, &opts.packet_sizes)?;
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
        // The scope waits for the heartbeat and the latch thread, and they wait for `done`.
        let _done = SetOnDrop(done.clone());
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
                            let (ext, data) = saved_file(&f);
                            let p = dir.join(format!("s{s}_{:06}.{ext}", f.block_id));
                            if let Err(e) = std::fs::write(&p, data) {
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
        Ok(())
    })?;
    Ok(results)
}

/// The extension and the bytes of the file of a saved frame.
fn saved_file(f: &ReceivedFrame) -> (&'static str, &[u8]) {
    if f.is_h264() {
        (PayloadKind::H264.extension(), f.data())
    } else {
        (PayloadKind::Jpeg.extension(), trim_padding(f.data()))
    }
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
    use std::net::{SocketAddr, UdpSocket};

    use super::*;
    use crate::frame::TimestampSource;
    use crate::gev::consts::{
        IP_UDP_OVERHEAD, PAYLOAD_TYPE_EXTENDED_CHUNK, PAYLOAD_TYPE_H264, PAYLOAD_TYPE_JPEG, status,
    };
    use crate::gev::gvcp::{ack, handle, parse_command};
    use crate::gev::gvsp::{Chunk, chunk_payload};
    use crate::gev::regs::Effect;
    use crate::gev::regs::tests::sample_state;

    #[test]
    fn a_refused_start_ends_the_run_and_gives_the_control_back() {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let SocketAddr::V4(device) = sock.local_addr().unwrap() else {
            unreachable!()
        };
        let state = Arc::new(Mutex::new(sample_state(1)));
        let stop = Arc::new(AtomicBool::new(false));
        // A device that refuses AcquisitionStart.
        let server = std::thread::spawn({
            let (state, stop) = (state.clone(), stop.clone());
            move || {
                let start = client::source_reg(0, feat::ACQUISITION_START).to_be_bytes();
                let mut buf = [0u8; 1024];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((n, SocketAddr::V4(from))) = sock.recv_from(&mut buf) else {
                        continue;
                    };
                    if n == 16 && buf[8..12] == start {
                        let c = parse_command(&buf[..n]).unwrap();
                        let a = ack(status::ACCESS_DENIED, c.command + 1, c.req_id, &[0; 4]);
                        sock.send_to(&a, from).unwrap();
                        continue;
                    }
                    let mut st = state.lock().unwrap();
                    let o = handle(&mut st, from, &buf[..n], crate::clock::monotonic_ns());
                    if o.effects.contains(&Effect::FireTestPacket(0)) {
                        let c = &st.channels[0];
                        let packet = vec![0; c.packet_size as usize - IP_UDP_OVERHEAD];
                        sock.send_to(&packet, c.destination().unwrap()).unwrap();
                    }
                    if let Some(r) = o.reply {
                        sock.send_to(&r, from).unwrap();
                    }
                }
            }
        });
        let opts = RxOptions {
            device: Some(device),
            seconds: 1,
            packet_sizes: vec![1500],
            width: None,
            height: None,
            fps: None,
            exposure_us: None,
            gain: None,
            uvc_debug: false,
            save_dir: None,
            save_frames: 0,
            sources: vec![],
            sync_log: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(run(&opts, Arc::default())));
        let result = rx.recv_timeout(Duration::from_secs(10));
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap();
        let e = result.expect("rx ends after the error").unwrap_err();
        let refused = e.downcast_ref::<client::GvcpError>().map(|e| e.0);
        assert_eq!(refused, Some(status::ACCESS_DENIED), "{e:#}");
        assert!(state.lock().unwrap().controller.is_none());
    }

    fn frame(payload_type: u16, id: u32, data: &[u8]) -> ReceivedFrame {
        let source = (TimestampSource::CsiFrameStart as u64).to_be_bytes();
        ReceivedFrame {
            block_id: 1,
            payload_type: payload_type | PAYLOAD_TYPE_EXTENDED_CHUNK,
            timestamp: 1,
            payload: chunk_payload(
                id,
                data,
                &[Chunk {
                    id: chunk::ID_TIMESTAMP_SOURCE,
                    data: source.to_vec(),
                }],
            ),
            complete: true,
            packets: 1,
            resent: 0,
            first_ns: 0,
            last_ns: 0,
        }
    }

    #[test]
    fn a_csi_frame_is_counted_and_saved_as_h264() {
        let au = [0, 0, 0, 1, 0x65, 9, 0, 0];
        let f = frame(PAYLOAD_TYPE_H264, chunk::ID_H264, &au);
        let mut acc = Acc::default();
        acc.add(&f, &mut None, None);
        let s = acc.stats(0, 1.0);
        assert_eq!((s.ts_csi_frame_start, s.ts_recovered), (1, 0));
        // The bytes stay as they are: the zero bytes are not JPEG padding.
        let (ext, data) = saved_file(&f);
        assert_eq!((ext, data), ("h264", &au[..]));

        let jpeg = [0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9, 0];
        let f = frame(PAYLOAD_TYPE_JPEG, chunk::ID_JPEG, &jpeg);
        assert_eq!(saved_file(&f), ("jpg", &jpeg[..7]));
    }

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
