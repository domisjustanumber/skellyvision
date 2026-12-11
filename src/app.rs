//! Puts the bridge together: the cameras, the device state and XML, one sender for each stream
//! channel, and the GVCP server.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::camera::replay::ReplayCamera;
use crate::camera::{
    Camera, CameraInfo, Controls, Opener, RunnerParts, SourceCmd, SourceRunner, StartParams,
    spawn_runner,
};
use crate::config::{CameraConfig, CameraSource, Config};
use crate::frame::{FrameQueue, SourceStats, mode_is_valid, nearest_rate};
use crate::gev::gvcp::{GvcpServer, StreamControl};
use crate::gev::pacing::interface_has_fq;
use crate::gev::regs::{DeviceState, Effect, Identity, NetworkInfo, SourceRegs};
use crate::gev::sender::Channel;
use crate::gev::xml::{self, XML_FILE_NAME, pfnc};
use crate::net;

/// Opens the camera of one config entry.
pub fn open_camera(cfg: &CameraConfig) -> Result<Box<dyn Camera>> {
    match cfg.source()? {
        CameraSource::Replay(dir) => Ok(Box::new(ReplayCamera::open(
            &dir,
            cfg.replay_rates.as_deref().unwrap_or(&[]),
        )?)),
        #[cfg(all(target_os = "linux", feature = "v4l2"))]
        CameraSource::UsbPort(_) | CameraSource::Device(_) => {
            crate::camera::v4l2::V4l2Camera::open_config(cfg)
                .map(|c| Box::new(c) as Box<dyn Camera>)
        }
        #[cfg(not(all(target_os = "linux", feature = "v4l2")))]
        CameraSource::UsbPort(_) | CameraSource::Device(_) => {
            bail!("this build has no V4L2 support (feature v4l2)")
        }
    }
}

/// The source registers of a camera, with the config defaults. A default that the camera does
/// not offer falls back to its first mode.
fn source_regs(cfg: &CameraConfig, info: &CameraInfo) -> Result<SourceRegs> {
    if info.modes.is_empty() {
        bail!("camera on channel {} offers no MJPEG mode", cfg.channel);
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
    let exposure = cfg
        .exposure_us
        .clamp(info.exposure_range.0, info.exposure_range.1);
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
        pfnc::from_name(&cfg.pixel_format).unwrap_or(pfnc::YCBCR422_8),
    );
    s.exposure_auto = cfg.exposure_auto;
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
                            },
                            st.channels[i].destination(),
                        )
                    };
                    self.channels[i].set_destination(dest);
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
                Effect::ModeChanged(_) => {}
                Effect::FireTestPacket(i) => {
                    let (dest, size, dnf) = {
                        let st = state.lock().unwrap();
                        let c = &st.channels[i];
                        (c.destination(), c.packet_size, c.do_not_fragment)
                    };
                    self.channels[i].set_destination(dest);
                    self.channels[i].fire_test_packet(size, dnf);
                }
                Effect::ChannelChanged(i) => {
                    let dest = state.lock().unwrap().channels[i].destination();
                    self.channels[i].set_destination(dest);
                }
                Effect::ControlReleased => log::info!("control released"),
            }
        }
    }

    fn resend(&self, from: SocketAddrV4, channel: u16, block_id: u64, first: u32, last: u32) {
        // Aravis sends the request from the stream socket with channel 0, so match the source
        // address first (spec section 5, verify).
        let ch = self
            .channels
            .iter()
            .find(|c| c.destination() == Some(from))
            .or_else(|| self.channels.get(channel as usize));
        match ch {
            Some(c) => c.resend(block_id, first, last),
            None => log::warn!("resend for unknown channel {channel} from {from}"),
        }
    }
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
}

impl Bridge {
    /// Opens every camera and socket. Nothing is sent until a controller starts acquisition.
    pub fn start(cfg: &Config) -> Result<Self> {
        let (netinfo, stream_ip, iface) = network(cfg)?;
        let fq = iface.as_deref().and_then(interface_has_fq);
        match (&iface, fq) {
            (Some(i), Some(false)) => log::warn!(
                "interface {i} has no fq qdisc: the bridge paces in userspace. To use fq: sudo tc qdisc replace dev {i} root fq"
            ),
            (Some(i), None) => log::warn!("could not read the qdisc of {i} (no tc?)"),
            _ => {}
        }

        let mut cameras = Vec::new();
        let mut sources = Vec::new();
        for c in &cfg.cameras {
            let cam = open_camera(c)
                .with_context(|| format!("open the camera of channel {}", c.channel))?;
            log::info!(
                "channel {}: {} (serial {:?}) with {} sizes",
                c.channel,
                cam.info().model,
                cam.info().serial,
                cam.info().modes.len()
            );
            sources.push(source_regs(c, cam.info())?);
            cameras.push(cam);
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
        let x = xml::generate(&st);
        st.set_xml(x.into_bytes(), XML_FILE_NAME);

        let mut channels = Vec::new();
        for (i, stat) in stats.iter().enumerate() {
            let q = Arc::new(FrameQueue::new(cfg.queue_frames));
            let ch = Channel::open(
                i,
                SocketAddrV4::new(stream_ip, 0),
                q,
                stat.clone(),
                cfg.resend_frames,
                cfg.pacing,
                fq,
            )?;
            st.channels[i].source_port = ch.local_port();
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
        let state = Arc::new(Mutex::new(st));
        let senders = channels.iter().map(|c| c.spawn(state.clone())).collect();

        let mut runners = Vec::new();
        for (i, cam) in cameras.into_iter().enumerate() {
            let c = cfg.cameras[i].clone();
            let opener: Opener = Box::new(move || open_camera(&c));
            runners.push(spawn_runner(RunnerParts {
                index: i,
                expected_model: cam.info().model.clone(),
                camera: Some(cam),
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
        let bind: Ipv4Addr = cfg.gvcp_bind.parse()?;
        let gvcp = GvcpServer::bind(
            SocketAddrV4::new(bind, cfg.gvcp_port),
            state.clone(),
            streams,
        )
        .with_context(|| format!("bind GVCP on {}:{}", bind, cfg.gvcp_port))?;
        log::info!("GVCP on {}", gvcp.local_addr()?);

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
        })
    }

    pub fn gvcp_addr(&self) -> SocketAddrV4 {
        self.gvcp.local_addr().expect("GVCP socket address")
    }

    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        self.gvcp.stop_handle()
    }

    /// Serves GVCP until the stop handle is set.
    pub fn run(&self) {
        self.gvcp.run();
    }

    /// Stops every thread.
    pub fn shutdown(mut self) {
        self.gvcp.stop_handle().store(true, Ordering::Relaxed);
        self.stats_stop.store(true, Ordering::Relaxed);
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
