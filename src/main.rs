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
    /// List the cameras with an MJPEG mode: on Linux the USB port, nodes, modes and clock rate;
    /// on Windows the camera ID, name, modes and controls.
    Cameras,
    /// Check a network interface: address, link speed, MTU and the fq qdisc.
    CheckNet {
        #[arg(short, long)]
        interface: String,
    },
    /// Capture from one camera and report frame sizes and timestamps. With --out, save the
    /// frames and a timing CSV for replay. Keep recordings outside the repository.
    Record {
        /// Linux: the USB port path of the camera.
        #[arg(long, group = "camera")]
        usb_port: Option<String>,
        /// Linux: the video device node of the camera.
        #[arg(long, group = "camera")]
        device: Option<PathBuf>,
        /// Windows: the camera ID that `cameras` prints.
        #[arg(long, group = "camera")]
        camera_id: Option<String>,
        /// Rockchip: the VICAP video node of a CSI camera. The frames are encoded to H.264.
        #[arg(long, group = "camera")]
        csi_video: Option<PathBuf>,
        /// Rockchip: the sensor subdevice node of the CSI camera.
        #[arg(long, requires = "csi_video")]
        csi_subdev: Option<PathBuf>,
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

#[cfg(unix)]
extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// Sets STOP on Ctrl-C or SIGTERM.
#[cfg(unix)]
fn catch_signals() {
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_console_event(_: u32) -> windows::core::BOOL {
    STOP.store(true, Ordering::Relaxed);
    // Handled: Windows does not end the process. For a close event Windows ends it after the
    // handler returns, so give the main thread a moment to stop the cameras.
    std::thread::sleep(Duration::from_millis(500));
    true.into()
}

/// Sets STOP on Ctrl-C, Ctrl-Break or a closed console window.
#[cfg(windows)]
fn catch_signals() {
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: the handler only stores to an atomic and sleeps.
    if let Err(e) = unsafe { SetConsoleCtrlHandler(Some(on_console_event), true) } {
        log::warn!("Ctrl-C handler: {e}");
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
            camera_id,
            csi_video,
            csi_subdev,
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
            camera_id,
            csi_video,
            csi_subdev,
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
        if cfg!(windows) {
            println!(
                "  For jumbo frames: set Jumbo Packet to 9014 in the adapter's Advanced properties (the receiving PC and any switch must also accept them)"
            );
        } else {
            println!(
                "  For jumbo frames: sudo ip link set {interface} mtu 9000 (the receiving PC and any switch must also accept them)"
            );
        }
    }
    if !gige_bridge::gev::pacing::KERNEL_PACING {
        println!("  pacing: userspace (this system has no kernel pacing)");
        return Ok(());
    }
    match interface_has_fq(interface) {
        Some(true) => println!("  qdisc: fq (kernel pacing available)"),
        Some(false) => println!(
            "  qdisc: not fq. For kernel pacing: sudo tc qdisc replace dev {interface} root fq"
        ),
        None => println!(
            "  qdisc: unknown (tc is not installed, or the kernel has no traffic control). The bridge paces in userspace"
        ),
    }
    Ok(())
}

fn cameras() -> Result<()> {
    let Some(backend) = gige_bridge::camera::native_backend() else {
        bail!("this build has no camera capture module, only replay");
    };
    let list = backend.list()?;
    if list.is_empty() {
        println!("no camera with an MJPEG mode ({})", backend.name());
    }
    for c in &list {
        println!("{}", serde_json::to_string_pretty(c)?);
    }
    Ok(())
}

struct RecordArgs {
    usb_port: Option<String>,
    device: Option<PathBuf>,
    camera_id: Option<String>,
    csi_video: Option<PathBuf>,
    csi_subdev: Option<PathBuf>,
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

fn record(a: RecordArgs) -> Result<()> {
    use gige_bridge::camera::{Controls, StartParams, open_camera};
    use gige_bridge::config::CameraConfig;
    use gige_bridge::frame::{TimestampSource, nearest_rate};
    use std::io::Write;

    if a.usb_port.is_none() && a.device.is_none() && a.camera_id.is_none() && a.csi_video.is_none()
    {
        bail!("give --usb-port, --device or --csi-video (Linux), or --camera-id (Windows)");
    }
    let cfg = CameraConfig {
        channel: 0,
        usb_port: a.usb_port,
        device: a.device,
        camera_id: a.camera_id,
        replay: None,
        y8_replay: None,
        csi_video: a.csi_video,
        csi_subdev: a.csi_subdev,
        csi_clock: Default::default(),
        dma_heap: None,
        encoder: None,
        gop: None,
        qp_min: None,
        qp_max: None,
        max_bitrate_mbps: None,
        width: a.width,
        height: a.height,
        fps: Some(a.fps),
        exposure_us: a.exposure_us,
        gain: a.gain,
        exposure_auto: a.exposure_auto,
        model_offset_ns: a.model_offset_ns,
        fallback_latency_ns: a.fallback_latency_ns,
        pixel_format: None,
        replay_rates: None,
    };
    let mut cam = open_camera(&cfg)?;
    let info = cam.info().clone();
    let first = info.modes.first().context("no modes")?;
    let (w, h) = (
        a.width.unwrap_or(first.width),
        a.height.unwrap_or(first.height),
    );
    let fps = nearest_rate(&info.modes, w, h, a.fps)
        .with_context(|| format!("the camera has no {w}x{h} mode"))?;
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
        encoder: cfg.encoder_settings(),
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
    let mut skips = gige_bridge::camera::skips::SkipCounter::default();
    let mut gaps = 0u64;
    let t0 = std::time::Instant::now();
    while sizes.len() < a.frames && !STOP.load(Ordering::Relaxed) {
        let Some(f) = cam.next_frame(Duration::from_secs(2))? else {
            log::warn!("no frame for 2 s");
            continue;
        };
        gaps += skips.add(f.sequence);
        if f.timestamp_source == TimestampSource::Recovered {
            recovered += 1;
        }
        sizes.push(f.data.len() as u64);
        ts.push(f.timestamp_ns);
        lat.push((f.arrival_ns as f64 - f.timestamp_ns as f64) / 1e6);
        if let Some(d) = &a.out {
            let ext = match f.kind {
                gige_bridge::frame::PayloadKind::Jpeg => "jpg",
                gige_bridge::frame::PayloadKind::H264 => "h264",
            };
            std::fs::write(d.join(format!("frame_{:06}.{ext}", f.sequence)), &f.data)?;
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
                f.data.len()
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
        "camera_id": info.camera_id,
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
