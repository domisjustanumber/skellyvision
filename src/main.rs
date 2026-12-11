//! The `gige-bridge` command.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use gige_bridge::app::Bridge;
use gige_bridge::config::Config;
use gige_bridge::gev::consts::GVCP_PORT;
use gige_bridge::gev::pacing::interface_has_fq;
use gige_bridge::{net, rx};

#[derive(Parser)]
#[command(version, about = "USB to GigE Vision camera bridge")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the bridge.
    Run {
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Print the GenICam XML that the bridge serves for this config.
    Xml {
        #[arg(short, long)]
        config: PathBuf,
    },
    /// List the USB cameras with an MJPEG node: port, nodes, modes, clock rate.
    Cameras,
    /// Check a network interface: address, link speed, MTU and the fq qdisc.
    CheckNet {
        #[arg(short, long)]
        interface: String,
    },
    /// Capture from one camera and report frame sizes and timestamps. With --out, save the
    /// frames and a timing CSV for replay. Keep recordings outside the repository.
    Record {
        #[arg(long, conflicts_with = "device")]
        usb_port: Option<String>,
        #[arg(long)]
        device: Option<PathBuf>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long, default_value_t = 30.0)]
        fps: f64,
        #[arg(long, default_value_t = 1000.0)]
        exposure_us: f64,
        #[arg(long, default_value_t = 0.0)]
        gain: f64,
        #[arg(long)]
        exposure_auto: bool,
        #[arg(long, default_value_t = 300)]
        frames: usize,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 0)]
        model_offset_ns: i64,
        #[arg(long, default_value_t = 30_000_000)]
        fallback_latency_ns: u64,
    },
    /// Receive from a running bridge and print statistics: one JSON line for each stream each
    /// second, sync lines from the timestamp latch, and a summary at the end.
    Rx {
        /// The bridge address, IP or IP:port. Without it, broadcast discovery picks the first.
        #[arg(long)]
        device: Option<String>,
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Packet sizes to try with the test packet, largest first.
        #[arg(long, value_delimiter = ',', default_value = "9000,1500")]
        packet_sizes: Vec<u32>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long)]
        fps: Option<f64>,
        #[arg(long)]
        exposure_us: Option<f64>,
        #[arg(long)]
        gain: Option<f64>,
        /// Also send the raw PTS and SCR of each frame in the debug chunk.
        #[arg(long)]
        uvc_debug: bool,
        /// Save the first frames of each stream in this folder.
        #[arg(long)]
        save_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 30)]
        save_frames: usize,
        /// Only these sources, for example 0,1.
        #[arg(long, value_delimiter = ',')]
        sources: Vec<usize>,
    },
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn catch_signals() {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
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

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run { config } => {
            let cfg = Config::load(&config)?;
            catch_signals();
            let bridge = Bridge::start(&cfg)?;
            log::info!(
                "bridge {} running with {} cameras; Ctrl-C stops it",
                env!("CARGO_PKG_VERSION"),
                cfg.cameras.len()
            );
            let stop = bridge.stop_handle();
            std::thread::scope(|s| {
                s.spawn(|| bridge.run());
                while !STOP.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                stop.store(true, Ordering::Relaxed);
            });
            bridge.shutdown();
            log::info!("stopped");
        }
        Cmd::Xml { config } => {
            let mut cfg = Config::load(&config)?;
            cfg.gvcp_bind = "127.0.0.1".into();
            cfg.gvcp_port = 0;
            cfg.stats_interval_s = 0;
            let bridge = Bridge::start(&cfg)?;
            let xml = gige_bridge::gev::xml::generate(&bridge.state.lock().unwrap());
            bridge.shutdown();
            print!("{xml}");
        }
        Cmd::Cameras => cameras()?,
        Cmd::CheckNet { interface } => check_net(&interface)?,
        Cmd::Record {
            usb_port,
            device,
            width,
            height,
            fps,
            exposure_us,
            gain,
            exposure_auto,
            frames,
            out,
            model_offset_ns,
            fallback_latency_ns,
        } => record(RecordArgs {
            usb_port,
            device,
            width,
            height,
            fps,
            exposure_us,
            gain,
            exposure_auto,
            frames,
            out,
            model_offset_ns,
            fallback_latency_ns,
        })?,
        Cmd::Rx {
            device,
            seconds,
            packet_sizes,
            width,
            height,
            fps,
            exposure_us,
            gain,
            uvc_debug,
            save_dir,
            save_frames,
            sources,
        } => {
            catch_signals();
            if let Some(d) = &save_dir {
                std::fs::create_dir_all(d)?;
            }
            let opts = rx::RxOptions {
                device: device.as_deref().map(parse_device).transpose()?,
                seconds,
                packet_sizes,
                width,
                height,
                fps,
                exposure_us,
                gain,
                uvc_debug,
                save_dir,
                save_frames,
                sources,
            };
            let stop = Arc::new(AtomicBool::new(false));
            let s2 = stop.clone();
            std::thread::spawn(move || {
                while !STOP.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                s2.store(true, Ordering::Relaxed);
            });
            let stats = rx::run(&opts, stop)?;
            println!("{}", serde_json::to_string(&rx::summary(&stats))?);
        }
    }
    Ok(())
}

fn check_net(interface: &str) -> Result<()> {
    let i = net::interface_info(interface)?;
    println!("interface {}: {} / {}", i.name, i.ip, i.netmask);
    println!("  gateway {}", i.gateway);
    println!(
        "  MAC {}",
        i.mac
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(":")
    );
    println!("  link speed {} Mbit/s", i.speed_mbps);
    println!("  MTU {}", i.mtu);
    if i.mtu < 9000 {
        println!(
            "  For jumbo frames: sudo ip link set {interface} mtu 9000 (the receiving PC and any switch must also accept them)"
        );
    }
    match interface_has_fq(interface) {
        Some(true) => println!("  qdisc: fq (kernel pacing available)"),
        Some(false) => println!(
            "  qdisc: not fq. For kernel pacing: sudo tc qdisc replace dev {interface} root fq"
        ),
        None => println!("  qdisc: unknown (is tc installed?)"),
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "v4l2"))]
fn cameras() -> Result<()> {
    let list = gige_bridge::camera::v4l2::list_cameras();
    if list.is_empty() {
        println!("no USB camera with an MJPEG node");
    }
    for c in &list {
        println!("{}", serde_json::to_string_pretty(c)?);
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", feature = "v4l2")))]
fn cameras() -> Result<()> {
    bail!("this build has no V4L2 support")
}

#[cfg_attr(not(all(target_os = "linux", feature = "v4l2")), allow(dead_code))]
struct RecordArgs {
    usb_port: Option<String>,
    device: Option<PathBuf>,
    width: Option<u32>,
    height: Option<u32>,
    fps: f64,
    exposure_us: f64,
    gain: f64,
    exposure_auto: bool,
    frames: usize,
    out: Option<PathBuf>,
    model_offset_ns: i64,
    fallback_latency_ns: u64,
}

#[cfg(all(target_os = "linux", feature = "v4l2"))]
fn record(a: RecordArgs) -> Result<()> {
    use gige_bridge::camera::v4l2::{V4l2Camera, find_nodes};
    use gige_bridge::camera::{Camera, Controls, StartParams};
    use gige_bridge::config::CameraSource;
    use gige_bridge::frame::{TimestampSource, nearest_rate};
    use std::io::Write;

    let src = match (a.usb_port, a.device) {
        (Some(p), None) => CameraSource::UsbPort(p),
        (None, Some(d)) => CameraSource::Device(d),
        _ => bail!("give --usb-port or --device"),
    };
    let mut cam = V4l2Camera::open(find_nodes(&src)?, a.model_offset_ns, a.fallback_latency_ns)?;
    let info = cam.info().clone();
    let first = info.modes.first().context("no modes")?;
    let (w, h) = (
        a.width.unwrap_or(first.width),
        a.height.unwrap_or(first.height),
    );
    let fps = nearest_rate(&info.modes, w, h, a.fps)
        .with_context(|| format!("the camera has no {w}x{h} MJPEG mode"))?;
    if let Some(d) = &a.out {
        std::fs::create_dir_all(d)?;
    }
    let mut csv = match &a.out {
        Some(d) => Some(std::fs::File::create(d.join("timing.csv"))?),
        None => None,
    };
    if let Some(f) = &mut csv {
        writeln!(
            f,
            "sequence,arrival_ns,timestamp_ns,source,pts,scr_stc,scr_sof,jpeg_bytes"
        )?;
    }
    catch_signals();
    cam.start(&StartParams {
        width: w,
        height: h,
        fps,
        controls: Controls {
            exposure_us: a.exposure_us,
            gain: a.gain,
            exposure_auto: a.exposure_auto,
        },
    })?;
    log::info!(
        "recording {} frames of {w}x{h} at {fps} fps from {:?}",
        a.frames,
        info.model
    );
    let mut sizes = Vec::new();
    let mut ts = Vec::new();
    let mut lat = Vec::new();
    let mut recovered = 0usize;
    let mut last_seq = None;
    let mut gaps = 0u64;
    let t0 = std::time::Instant::now();
    while sizes.len() < a.frames && !STOP.load(Ordering::Relaxed) {
        let Some(f) = cam.next_frame(Duration::from_secs(2))? else {
            log::warn!("no frame for 2 s");
            continue;
        };
        if let Some(l) = last_seq
            && f.sequence > l + 1
        {
            gaps += f.sequence - l - 1;
        }
        last_seq = Some(f.sequence);
        if f.timestamp_source == TimestampSource::Recovered {
            recovered += 1;
        }
        sizes.push(f.jpeg.len() as u64);
        ts.push(f.timestamp_ns);
        lat.push((f.arrival_ns as f64 - f.timestamp_ns as f64) / 1e6);
        if let Some(d) = &a.out {
            std::fs::write(d.join(format!("frame_{:06}.jpg", f.sequence)), &f.jpeg)?;
        }
        if let Some(c) = &mut csv {
            let u = f.uvc_debug.unwrap_or_default();
            writeln!(
                c,
                "{},{},{},{:?},{},{},{},{}",
                f.sequence,
                f.arrival_ns,
                f.timestamp_ns,
                f.timestamp_source,
                u.pts,
                u.scr_stc,
                u.scr_sof,
                f.jpeg.len()
            )?;
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    cam.stop();
    sizes.sort();
    let p = |q: f64| sizes[((sizes.len() - 1) as f64 * q) as usize];
    let d: Vec<f64> = ts.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mean = d.iter().sum::<f64>() / d.len().max(1) as f64;
    let sd = (d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / d.len().max(2) as f64).sqrt();
    // Only the second half: the clock model needs a moment to settle.
    let half = &lat[lat.len() / 2..];
    let report = serde_json::json!({
        "model": info.model,
        "port": info.usb_port,
        "mode": format!("{w}x{h}@{fps}"),
        "frames": sizes.len(),
        "measured_fps": sizes.len() as f64 / secs,
        "sequence_gaps": gaps,
        "recovered_timestamps": recovered,
        "fallback_timestamps": sizes.len() - recovered,
        "mean_interval_ms": mean / 1e6,
        "interval_jitter_us": sd / 1e3,
        "timestamp_to_arrival_ms_mean": half.iter().sum::<f64>() / half.len().max(1) as f64,
        "jpeg_bytes_p50": p(0.5),
        "jpeg_bytes_p90": p(0.9),
        "jpeg_bytes_max": sizes.last(),
        "mbit_s_at_p90": p(0.9) as f64 * 8.0 * fps / 1e6,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(not(all(target_os = "linux", feature = "v4l2")))]
fn record(_: RecordArgs) -> Result<()> {
    bail!("this build has no V4L2 support")
}
