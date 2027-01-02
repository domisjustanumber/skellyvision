//! Puts the bridge together: the cameras, the device state and XML, one sender for each stream
//! channel, and the GVCP server.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::camera::{
    Camera, CameraInfo, Controls, Opener, RunnerParts, SourceCmd, SourceRunner, StartParams,
    spawn_runner,
};
use crate::config::{CameraConfig, CameraSource, Config};
use crate::frame::{FrameQueue, PayloadKind, SourceStats, VideoMode, mode_is_valid, nearest_rate};
use crate::gev::gvcp::{self, GvcpServer, ResendRequest, StreamControl};
use crate::gev::pacing::interface_has_fq;
use crate::gev::regs::{DeviceState, Effect, Identity, NetworkInfo, SourceRegs};
use crate::gev::sender::Channel;
use crate::gev::xml::{self, XML_FILE_NAME};
use crate::net;
use crate::usb_slots::{self, UsbSlots};

pub use crate::camera::open_camera;

/// What the registers and the XML say about a camera that is not there: one mode, from the config.
/// The channel stays, so each other camera keeps its channel number.
fn absent_info(cfg: &CameraConfig) -> CameraInfo {
    CameraInfo {
        modes: vec![VideoMode {
            width: cfg.width.unwrap_or(1280),
            height: cfg.height.unwrap_or(720),
            fps: vec![cfg.fps.unwrap_or(30.0)],
        }],
        exposure_range: (cfg.exposure_us, cfg.exposure_us),
        gain_range: (cfg.gain, cfg.gain),
        payload: if cfg.source.encodes() {
            PayloadKind::H264
        } else {
            PayloadKind::Jpeg
        },
        ..CameraInfo::default()
    }
}

/// How long a change of the USB cameras or of the network address must last before the bridge starts
/// again to use it.
const SETTLE: Duration = Duration::from_secs(3);

/// Runs a bridge until `stop` is set. It starts the bridge again when a camera appears that was
/// not there at the start, because the XML and the mode list are made at the start. It also starts
/// again when its network address changes: the registers give the address to each application, and
/// the streams send from it. A board often gets its address from DHCP after the bridge started.
pub fn serve(cfg: &Config, stop: &AtomicBool) -> Result<()> {
    let mut usb = UsbSlots::new(cfg);
    // A new camera takes the channel of a missing one only after the bridge looked for a while.
    let mut settled = false;
    while !stop.load(Ordering::Relaxed) {
        let found = if usb.is_empty() {
            vec![]
        } else {
            usb_slots::find()
        };
        let now = usb.assign(cfg, &found, settled);
        settled = false;
        if let Err(e) = usb.save() {
            log::warn!("a USB camera can get a different channel at the next start: {e:#}");
        }
        let bridge = Bridge::start(&now)?;
        log::info!(
            "bridge {} running with {} of {} cameras; Ctrl-C stops it",
            env!("CARGO_PKG_VERSION"),
            bridge.cameras_found,
            cfg.cameras.len()
        );
        let bridge_stop = bridge.stop_handle();
        std::thread::scope(|s| {
            s.spawn(|| bridge.run());
            let mut looked = Instant::now();
            let mut changed_at: Option<Instant> = None;
            while !stop.load(Ordering::Relaxed) && !bridge.wants_restart() {
                std::thread::sleep(Duration::from_millis(100));
                if looked.elapsed() < Duration::from_secs(1) {
                    continue;
                }
                looked = Instant::now();
                if bridge.is_controlled() {
                    changed_at = None;
                    continue;
                }
                let new_usb = !usb.is_empty() && usb.changed(cfg, &usb_slots::find());
                let new_address = bridge.address_changed();
                if !new_usb && !new_address {
                    changed_at = None;
                } else if changed_at.get_or_insert(looked).elapsed() >= SETTLE {
                    let what = if new_usb {
                        "USB cameras"
                    } else {
                        "network address"
                    };
                    log::info!("the {what} changed. The bridge starts again to use the change");
                    settled = new_usb;
                    break;
                }
            }
            bridge_stop.store(true, Ordering::Relaxed);
        });
        bridge.shutdown();
    }
    log::info!("stopped");
    Ok(())
}

/// The source registers of a camera, with the config defaults. A default that the camera does
/// not offer falls back to its first mode.
fn source_regs(cfg: &CameraConfig, info: &CameraInfo) -> Result<SourceRegs> {
    if info.modes.is_empty() {
        bail!("camera on channel {} offers no mode", cfg.channel);
    }
    let first = &info.modes[0];
    let (mut w, mut h, mut fps) = (first.width, first.height, first.fps[0]);
    if cfg.width.is_some() || cfg.height.is_some() || cfg.fps.is_some() {
        let (cw, ch) = (cfg.width.unwrap_or(w), cfg.height.unwrap_or(h));
        let f = cfg.fps.unwrap_or(fps);
        match nearest_rate(&info.modes, cw, ch, f) {
            Some(r) => {
                if cfg.fps.is_some() && !mode_is_valid(&info.modes, cw, ch, f) {
                    log::warn!(
                        "channel {}: the camera does not offer {cw}x{ch} at {f} fps; using {r} fps",
                        cfg.channel
                    );
                }
                (w, h, fps) = (cw, ch, r);
            }
            None => log::warn!(
                "channel {}: the camera does not offer {cw}x{ch}; using {w}x{h} at {fps}",
                cfg.channel
            ),
        }
    }
    let exposure = info.snap_exposure(
        cfg.exposure_us
            .clamp(info.exposure_range.0, info.exposure_range.1),
    );
    let gain = cfg.gain.clamp(info.gain_range.0, info.gain_range.1);
    let mut s = SourceRegs::new(
        info.modes.clone(),
        w,
        h,
        fps,
        exposure,
        gain,
        info.exposure_range,
        info.gain_range,
        cfg.pixel_format,
    );
    s.payload = info.payload;
    s.exposure_auto = cfg.exposure_auto && info.payload == PayloadKind::Jpeg;
    if cfg.exposure_auto && !s.exposure_auto {
        log::warn!(
            "channel {}: a CSI camera has no automatic exposure; using exposure_us",
            cfg.channel
        );
    }
    s.encoder = cfg.encoder_settings;
    s.exposure_steps = info.exposure_steps_us.clone();
    Ok(s)
}

/// The network facts the bootstrap registers report, and the address the streams send from.
fn network(cfg: &Config) -> Result<(NetworkInfo, Ipv4Addr, Option<String>)> {
    let bind: Ipv4Addr = cfg
        .gvcp_bind
        .parse()
        .with_context(|| format!("gvcp_bind {:?} is not an IPv4 address", cfg.gvcp_bind))?;
    let iface = match &cfg.interface {
        Some(i) => Some(i.clone()),
        None if !bind.is_unspecified() => net::interface_with_ip(bind),
        None => None,
    };
    match iface {
        Some(name) => {
            let i = net::interface_info(&name)?;
            Ok((
                NetworkInfo {
                    ip: i.ip,
                    subnet: i.netmask,
                    gateway: i.gateway,
                    mac: i.mac,
                    link_speed_mbps: i.speed_mbps,
                },
                i.ip,
                Some(name),
            ))
        }
        None => {
            log::warn!("no interface in the config: the bootstrap registers report 0.0.0.0");
            Ok((
                NetworkInfo {
                    ip: Ipv4Addr::UNSPECIFIED,
                    subnet: Ipv4Addr::UNSPECIFIED,
                    gateway: Ipv4Addr::UNSPECIFIED,
                    mac: [0; 6],
                    link_speed_mbps: 1000,
                },
                Ipv4Addr::UNSPECIFIED,
                None,
            ))
        }
    }
}

/// The stream side, as the GVCP server sees it.
struct Streams {
    channels: Vec<Arc<Channel>>,
    runners: Vec<std::sync::mpsc::Sender<SourceCmd>>,
}

fn controls_of(s: &SourceRegs) -> Controls {
    Controls {
        exposure_us: s.exposure_us,
        gain: s.gain,
        exposure_auto: s.exposure_auto,
    }
}

impl StreamControl for Streams {
    fn apply(&self, state: &Arc<Mutex<DeviceState>>, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::StartAcquisition(i) => {
                    let (params, dest) = {
                        let st = state.lock().unwrap();
                        let s = &st.sources[i];
                        (
                            StartParams {
                                width: s.width,
                                height: s.height,
                                fps: s.fps,
                                controls: controls_of(s),
                                encoder: st.encoder_settings(i),
                            },
                            st.channels[i].destination(),
                        )
                    };
                    self.channels[i].set_acquiring(true);
                    let _ = self.runners[i].send(SourceCmd::Start(params));
                    log::info!("source {i}: acquisition start, stream to {dest:?}");
                }
                Effect::StopAcquisition(i) => {
                    self.channels[i].set_acquiring(false);
                    let _ = self.runners[i].send(SourceCmd::Stop);
                    log::info!("source {i}: acquisition stop");
                }
                Effect::ApplyControls(i) => {
                    let c = controls_of(&state.lock().unwrap().sources[i]);
                    let _ = self.runners[i].send(SourceCmd::Apply(c));
                }
                Effect::FireTestPacket(i) => {
                    let (dest, size, dnf) = {
                        let st = state.lock().unwrap();
                        let c = &st.channels[i];
                        (c.destination(), c.packet_size, c.do_not_fragment)
                    };
                    self.channels[i].fire_test_packet(dest, size, dnf);
                }
                Effect::ControlReleased => log::info!("control released"),
            }
        }
    }

    fn resend(&self, state: &Mutex<DeviceState>, from: SocketAddrV4, rq: ResendRequest) {
        let dests: Vec<_> = {
            let st = state.lock().unwrap();
            st.channels.iter().map(|c| c.destination()).collect()
        };
        // Aravis sends the request from the stream socket with channel 0, so match the source
        // address first (spec section 5, verify).
        let i = dests
            .iter()
            .position(|d| *d == Some(from))
            .unwrap_or(rq.channel as usize);
        match self.channels.get(i) {
            Some(c) => c.resend(dests[i], rq.block_id, rq.first, rq.last),
            None => log::warn!("resend for unknown channel {i} from {from}"),
        }
    }
}

/// The device before it has a socket or a thread: its cameras are open, and its registers and its
/// XML are made.
struct Device {
    cameras: Vec<Option<Box<dyn Camera>>>,
    state: DeviceState,
    stats: Vec<Arc<SourceStats>>,
    status: Vec<Arc<AtomicU32>>,
    stream_ip: Ipv4Addr,
    interface: Option<String>,
    #[cfg(target_os = "linux")]
    ptp_clock: Option<crate::ptp::PtpClock>,
}

impl Device {
    /// Opens each camera. The channel of a camera that does not open stays, with the status
    /// `Absent`.
    fn open(cfg: &Config) -> Result<Self> {
        let (netinfo, stream_ip, interface) = network(cfg)?;
        let mut cameras = Vec::new();
        let mut sources = Vec::new();
        for c in &cfg.cameras {
            let cam = match open_camera(c) {
                Ok(cam) => cam,
                Err(e) => {
                    let next = match c.source {
                        CameraSource::Csi(_) => {
                            "Connect it with the power off, then start the board"
                        }
                        CameraSource::Off(_) => {
                            "Correct the config file, then start the bridge again"
                        }
                        _ => "The bridge looks for this camera each second",
                    };
                    log::warn!(
                        "channel {}: no camera: {e:#}. The other channels work. {next}",
                        c.channel
                    );
                    sources.push(source_regs(c, &absent_info(c))?);
                    cameras.push(None);
                    continue;
                }
            };
            log::info!(
                "channel {}: {} (serial {:?}) with {} sizes",
                c.channel,
                cam.info().model,
                cam.info().serial,
                cam.info().modes.len()
            );
            sources.push(source_regs(c, cam.info())?);
            cameras.push(Some(cam));
        }
        let n = cameras.len();
        let stats: Vec<Arc<SourceStats>> = (0..n).map(|_| Arc::default()).collect();
        let status: Vec<Arc<AtomicU32>> = (0..n).map(|_| Arc::new(AtomicU32::new(0))).collect();
        let mac = netinfo.mac;
        let identity = Identity {
            manufacturer: cfg.device.manufacturer.clone(),
            model: cfg.device.model.clone(),
            device_version: env!("CARGO_PKG_VERSION").into(),
            manufacturer_info: cfg.device.manufacturer_info.clone(),
            serial: cfg.device.serial.clone().unwrap_or_else(|| {
                format!("{:02X}{:02X}{:02X}{:02X}", mac[2], mac[3], mac[4], mac[5])
            }),
            user_name: cfg.device.user_name.clone(),
            firmware_version: env!("CARGO_PKG_VERSION").into(),
        };
        let mut st = DeviceState::new(
            identity,
            netinfo,
            sources,
            stats.clone(),
            status.clone(),
            cfg.throughput_limit_mbps.saturating_mul(1_000_000),
        );
        #[cfg(target_os = "linux")]
        {
            st.sensors = crate::sensors::BoardSensors::find(std::path::Path::new("/sys"));
        }
        #[cfg(target_os = "linux")]
        let ptp_clock = interface.as_deref().and_then(|i| {
            crate::ptp::PtpClock::open(i)
                .inspect_err(|e| log::info!("this device has no PTP features: {e:#}"))
                .ok()
        });
        #[cfg(target_os = "linux")]
        if ptp_clock.is_some() {
            st.ptp.clock_id = Some(crate::ptp::clock_identity(mac));
        }
        if cfg.ptp {
            if st.ptp.clock_id.is_some() {
                st.set_ptp(true);
            } else {
                log::warn!("the config turns PTP on, but this device has no PTP clock");
            }
        }
        st.config_problems = cfg.problems.join(" | ");
        let x = xml::generate(&st);
        st.set_xml(x.into_bytes(), XML_FILE_NAME);
        Ok(Self {
            cameras,
            state: st,
            stats,
            status,
            stream_ip,
            interface,
            #[cfg(target_os = "linux")]
            ptp_clock,
        })
    }
}

/// The GenICam XML that the bridge serves for this config. It opens the cameras, but no socket.
pub fn device_xml(cfg: &Config) -> Result<String> {
    let cfg = UsbSlots::new(cfg).assign(cfg, &usb_slots::find(), false);
    Ok(String::from_utf8(Device::open(&cfg)?.state.xml)?)
}

/// A running bridge.
pub struct Bridge {
    pub state: Arc<Mutex<DeviceState>>,
    pub channels: Vec<Arc<Channel>>,
    runners: Vec<SourceRunner>,
    senders: Vec<JoinHandle<()>>,
    gvcp: GvcpServer,
    stats_stop: Arc<AtomicBool>,
    stats_thread: Option<JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    ptp: Option<crate::ptp::PtpRunner>,
    /// The cameras that were there at the start.
    pub cameras_found: usize,
    appeared: Arc<AtomicBool>,
    interface: Option<String>,
}

impl Bridge {
    /// Opens the device, then each socket, then starts the threads. So an error leaves no thread.
    /// Nothing is sent until a controller starts acquisition.
    pub fn start(cfg: &Config) -> Result<Self> {
        let mut device = Device::open(cfg)?;
        let fq = device.interface.as_deref().and_then(interface_has_fq);
        match (&device.interface, fq) {
            _ if !crate::gev::pacing::KERNEL_PACING => {
                log::info!("this system has no kernel pacing: the bridge paces in userspace")
            }
            (Some(i), Some(false)) => log::warn!(
                "interface {i} has no fq qdisc: the bridge paces in userspace. To use fq: sudo tc qdisc replace dev {i} root fq flow_limit 10000"
            ),
            (Some(i), None) => log::warn!(
                "could not read the qdisc of {i} (tc is not installed, or the kernel has no traffic control): the bridge paces in userspace"
            ),
            _ => {}
        }

        let mut channels = Vec::new();
        for (i, stat) in device.stats.iter().enumerate() {
            let q = Arc::new(FrameQueue::new(cfg.queue_frames));
            let ch = Channel::open(
                i,
                SocketAddrV4::new(device.stream_ip, 0),
                q,
                stat.clone(),
                cfg.resend_frames,
                cfg.pacing,
                fq,
            )?;
            device.state.channels[i].source_port = ch.local_port();
            log::info!(
                "channel {i}: stream socket port {}, pacing {}",
                ch.local_port(),
                if !ch.pacing_enabled {
                    "off"
                } else if ch.kernel_pacing {
                    "fq"
                } else {
                    "userspace"
                }
            );
            channels.push(ch);
        }
        let bind: Ipv4Addr = cfg.gvcp_bind.parse()?;
        let socket = gvcp::bind(SocketAddrV4::new(bind, cfg.gvcp_port))
            .with_context(|| format!("bind GVCP on {}:{}", bind, cfg.gvcp_port))?;
        log::info!("GVCP on {}", socket.local_addr()?);

        // No error can come after this line.
        let Device {
            cameras,
            state,
            stats,
            status,
            ..
        } = device;
        let state = Arc::new(Mutex::new(state));
        let senders = channels.iter().map(|c| c.spawn(state.clone())).collect();
        #[cfg(target_os = "linux")]
        let ptp = device
            .ptp_clock
            .zip(device.interface.clone())
            .map(|(c, i)| crate::ptp::PtpRunner::spawn(c, i, state.clone()));

        let cameras_found = cameras.iter().flatten().count();
        let appeared = Arc::new(AtomicBool::new(false));
        let mut runners = Vec::new();
        for (i, cam) in cameras.into_iter().enumerate() {
            let c = cfg.cameras[i].clone();
            let config_error = matches!(c.source, CameraSource::Off(_));
            // The kernel finds a CSI sensor only when the board starts, and it logs an error each
            // time that a program opens a CSI port with no sensor.
            let opener: Opener = if cam.is_none() && matches!(c.source, CameraSource::Csi(_)) {
                Box::new(|| bail!("a CSI camera is found only when the board starts"))
            } else {
                Box::new(move || open_camera(&c))
            };
            runners.push(spawn_runner(RunnerParts {
                index: i,
                expected_model: cam.as_ref().map(|c| c.info().model.clone()),
                appeared: appeared.clone(),
                camera: cam,
                config_error,
                opener,
                queue: channels[i].queue.clone(),
                stats: stats[i].clone(),
                status: status[i].clone(),
            }));
        }
        let streams = Arc::new(Streams {
            channels: channels.clone(),
            runners: runners.iter().map(|r| r.tx.clone()).collect(),
        });
        let gvcp = GvcpServer::new(socket, state.clone(), streams);

        let stats_stop = Arc::new(AtomicBool::new(false));
        let stats_thread = (cfg.stats_interval_s > 0).then(|| {
            let stop = stats_stop.clone();
            let interval = Duration::from_secs(cfg.stats_interval_s);
            let stats = stats.clone();
            let status = status.clone();
            std::thread::spawn(move || {
                let mut slept = Duration::ZERO;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    slept += Duration::from_millis(100);
                    if slept < interval {
                        continue;
                    }
                    slept = Duration::ZERO;
                    for (i, s) in stats.iter().enumerate() {
                        let line = serde_json::json!({
                            "stats": i,
                            "status": status[i].load(Ordering::Relaxed),
                            "values": s.snapshot(),
                        });
                        log::info!("{line}");
                    }
                }
            })
        });

        Ok(Self {
            state,
            channels,
            runners,
            senders,
            gvcp,
            stats_stop,
            stats_thread,
            #[cfg(target_os = "linux")]
            ptp,
            cameras_found,
            appeared,
            interface: device.interface,
        })
    }

    pub fn gvcp_addr(&self) -> SocketAddrV4 {
        self.gvcp.local_addr().expect("GVCP socket address")
    }

    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        self.gvcp.stop_handle()
    }

    /// Whether a new camera appeared and no application has control. The bridge then starts again.
    pub fn wants_restart(&self) -> bool {
        self.appeared.load(Ordering::Relaxed) && !self.is_controlled()
    }

    /// Whether the interface has a different address than the registers give. An interface with no
    /// address, for example with no cable, is no change.
    pub fn address_changed(&self) -> bool {
        let Some(name) = &self.interface else {
            return false;
        };
        let now = net::interface_info(name);
        let old = &self.state.lock().unwrap().network;
        now.is_ok_and(|n| (n.ip, n.netmask, n.gateway) != (old.ip, old.subnet, old.gateway))
    }

    fn is_controlled(&self) -> bool {
        self.state.lock().unwrap().controller.is_some()
    }

    /// Serves GVCP until the stop handle is set.
    pub fn run(&self) {
        self.gvcp.run();
    }

    /// Stops every thread.
    pub fn shutdown(mut self) {
        self.gvcp.stop_handle().store(true, Ordering::Relaxed);
        self.stats_stop.store(true, Ordering::Relaxed);
        #[cfg(target_os = "linux")]
        if let Some(p) = &mut self.ptp {
            p.quit();
        }
        for r in &mut self.runners {
            r.quit();
        }
        for c in &self.channels {
            c.stop();
        }
        for h in self.senders.drain(..) {
            let _ = h.join();
        }
        if let Some(t) = self.stats_thread.take() {
            let _ = t.join();
        }
    }
}
