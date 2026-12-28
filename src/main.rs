//! The `gige-bridge` command.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use gige_bridge::app::{device_xml, serve};
use gige_bridge::config::Config;
use gige_bridge::gev::pacing::interface_has_fq;
use gige_bridge::net;
use gige_bridge::record::{self, RecordArgs};
use gige_bridge::rx::{self, RxOptions};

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
    Record(RecordArgs),
    /// Receive from a running bridge and print statistics: one JSON line for each stream each
    /// second, sync lines from the timestamp latch, and a summary at the end.
    Rx(RxOptions),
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

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run { config } => {
            let cfg = Config::load(&config)?;
            catch_signals();
            serve(&cfg, &STOP)?;
        }
        Cmd::Xml { config } => {
            print!("{}", device_xml(&Config::load(&config)?)?);
        }
        Cmd::Cameras => cameras()?,
        Cmd::CheckNet { interface } => check_net(&interface)?,
        Cmd::Record(args) => {
            catch_signals();
            let report = record::run(&args, &STOP)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Cmd::Rx(opts) => {
            catch_signals();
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
            "  qdisc: not fq. For kernel pacing: sudo tc qdisc replace dev {interface} root fq flow_limit 10000"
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
