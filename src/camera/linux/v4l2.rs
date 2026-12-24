//! UVC cameras through V4L2: MJPEG capture, the UVC metadata node, and the controls.
//!
//! The bridge copies each MJPEG buffer as it is (no decode). It reads the metadata node of the
//! same camera to get the PTS and SCR of each frame, and turns the PTS into start of exposure
//! with [`UvcClock`]. The buffer queues are written here on the raw ioctls, not with the `v4l`
//! crate's stream type, because that type queues a buffer twice after a poll timeout.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use v4l::control::{Control, Value};
use v4l::device::{Device, Handle};
use v4l::format::{Format, FourCC};
use v4l::fraction::Fraction;
use v4l::frameinterval::FrameIntervalEnum;
use v4l::framesize::FrameSizeEnum;
use v4l::v4l_sys::{v4l2_buffer, v4l2_queryctrl, v4l2_querymenu, v4l2_requestbuffers};
use v4l::v4l2;
use v4l::video::Capture;
use v4l::video::capture::Parameters;

use super::usb::{self, SYS_USB, SYS_V4L};
use super::uvc_meta;
use crate::camera::uvc_clock::{ClockConfig, ClockSample, UvcClock, next_timestamp};
use crate::camera::{Camera, CameraInfo, Controls, StartParams};
use crate::clock::monotonic_ns;
use crate::config::{CameraConfig, CameraSource};
use crate::frame::{Frame, PayloadKind, TimestampSource, UvcDebug, VideoMode};

/// V4L2 control ids (linux/v4l2-controls.h).
pub mod cid {
    pub const EXPOSURE_AUTO: u32 = 0x009a_0901;
    pub const EXPOSURE_ABSOLUTE: u32 = 0x009a_0902;
    pub const EXPOSURE_AUTO_PRIORITY: u32 = 0x009a_0903;
    pub const GAIN: u32 = 0x0098_0913;
    pub const BACKLIGHT_COMPENSATION: u32 = 0x0098_091c;
}

/// V4L2_EXPOSURE_* menu values.
const EXPOSURE_AUTO_MODE: i64 = 0;
const EXPOSURE_MANUAL: i64 = 1;
const EXPOSURE_APERTURE_PRIORITY: i64 = 3;

const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const BUF_TYPE_META_CAPTURE: u32 = 13;
const MEMORY_MMAP: u32 = 1;
const BUF_FLAG_ERROR: u32 = 0x40;
const CTRL_FLAG_DISABLED: u32 = 0x1;
const CTRL_TYPE_MENU: u32 = 3;

/// The capture buffers. To set the controls takes up to 44 ms, and the camera fills buffers in
/// that time: 4 buffers lose frames at 120 fps, 8 do not.
const VIDEO_BUFFERS: u32 = 8;
/// The frames that the bridge discards after it sets the exposure and the gain at the start. A
/// change shows in the image after 0 to 4 frames.
const SETTLE_FRAMES: u32 = 4;

fn mjpg() -> FourCC {
    FourCC::new(b"MJPG")
}

/// One dequeued buffer.
#[derive(Debug, Clone, Copy)]
struct Dequeued {
    index: usize,
    bytesused: usize,
    sequence: u32,
    flags: u32,
    timestamp_ns: u64,
}

/// A queue of mmap buffers on one node.
struct MmapQueue {
    handle: Arc<Handle>,
    typ: u32,
    bufs: Vec<(*mut u8, usize)>,
    streaming: bool,
}

// The mapped buffers belong to this queue alone.
unsafe impl Send for MmapQueue {}

impl MmapQueue {
    fn desc(&self) -> v4l2_buffer {
        v4l2_buffer {
            type_: self.typ,
            memory: MEMORY_MMAP,
            ..unsafe { std::mem::zeroed() }
        }
    }

    fn ioctl<T>(&self, req: v4l2::vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
        unsafe {
            v4l2::ioctl(
                self.handle.fd(),
                req,
                arg as *mut T as *mut std::ffi::c_void,
            )
        }
    }

    fn new(dev: &Device, typ: u32, count: u32) -> io::Result<Self> {
        let mut q = Self {
            handle: dev.handle(),
            typ,
            bufs: Vec::new(),
            streaming: false,
        };
        let mut req = v4l2_requestbuffers {
            count,
            type_: typ,
            memory: MEMORY_MMAP,
            ..unsafe { std::mem::zeroed() }
        };
        q.ioctl(v4l2::vidioc::VIDIOC_REQBUFS, &mut req)?;
        for index in 0..req.count {
            let mut b = v4l2_buffer { index, ..q.desc() };
            q.ioctl(v4l2::vidioc::VIDIOC_QUERYBUF, &mut b)?;
            let len = b.length as usize;
            let ptr = unsafe {
                v4l2::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    q.handle.fd(),
                    b.m.offset as libc::off_t,
                )?
            };
            q.bufs.push((ptr as *mut u8, len));
        }
        Ok(q)
    }

    fn queue(&self, index: usize) -> io::Result<()> {
        let mut b = v4l2_buffer {
            index: index as u32,
            ..self.desc()
        };
        self.ioctl(v4l2::vidioc::VIDIOC_QBUF, &mut b)
    }

    fn start(&mut self) -> io::Result<()> {
        for i in 0..self.bufs.len() {
            self.queue(i)?;
        }
        let mut t = self.typ;
        self.ioctl(v4l2::vidioc::VIDIOC_STREAMON, &mut t)?;
        self.streaming = true;
        Ok(())
    }

    /// Waits up to `timeout` for a filled buffer. The caller gives it back with `queue`.
    fn dequeue(&self, timeout: Duration) -> io::Result<Option<Dequeued>> {
        let n = self.handle.poll(
            libc::POLLIN,
            timeout.as_millis().min(i32::MAX as u128) as i32,
        )?;
        if n == 0 {
            return Ok(None);
        }
        let mut b = self.desc();
        match self.ioctl(v4l2::vidioc::VIDIOC_DQBUF, &mut b) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        }
        Ok(Some(Dequeued {
            index: b.index as usize,
            bytesused: b.bytesused as usize,
            sequence: b.sequence,
            flags: b.flags,
            timestamp_ns: b.timestamp.tv_sec as u64 * 1_000_000_000
                + b.timestamp.tv_usec as u64 * 1_000,
        }))
    }

    fn data(&self, d: &Dequeued) -> &[u8] {
        let (p, len) = self.bufs[d.index];
        unsafe { std::slice::from_raw_parts(p, d.bytesused.min(len)) }
    }
}

impl Drop for MmapQueue {
    fn drop(&mut self) {
        if self.streaming {
            let mut t = self.typ;
            let _ = self.ioctl(v4l2::vidioc::VIDIOC_STREAMOFF, &mut t);
        }
        for (p, len) in self.bufs.drain(..) {
            unsafe {
                let _ = v4l2::munmap(p as *mut std::ffi::c_void, len);
            }
        }
        let mut req = v4l2_requestbuffers {
            count: 0,
            type_: self.typ,
            memory: MEMORY_MMAP,
            ..unsafe { std::mem::zeroed() }
        };
        let _ = self.ioctl(v4l2::vidioc::VIDIOC_REQBUFS, &mut req);
    }
}

/// The nodes of one camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nodes {
    pub capture: PathBuf,
    pub meta: Option<PathBuf>,
    pub port: Option<String>,
}

fn has_mjpeg(dev: &Device) -> bool {
    dev.enum_formats()
        .map(|f| f.iter().any(|f| f.fourcc == mjpg()))
        .unwrap_or(false)
}

/// Picks the MJPEG capture node and the metadata node from the nodes of one device.
pub fn pick_nodes(candidates: &[PathBuf], port: Option<String>) -> Result<Nodes> {
    let mut capture = None;
    let mut meta = None;
    for p in candidates {
        let Ok(d) = Device::with_path(p) else {
            continue;
        };
        let Ok(caps) = d.query_caps() else { continue };
        let f = caps.capabilities;
        if capture.is_none() && f.contains(v4l::capability::Flags::VIDEO_CAPTURE) && has_mjpeg(&d) {
            capture = Some(p.clone());
        } else if meta.is_none() && f.contains(v4l::capability::Flags::META_CAPTURE) {
            meta = Some(p.clone());
        }
    }
    let capture = capture
        .with_context(|| format!("no MJPEG capture node among {candidates:?} (port {port:?})"))?;
    Ok(Nodes {
        capture,
        meta,
        port,
    })
}

/// Finds the nodes of a configured camera.
pub fn find_nodes(src: &CameraSource) -> Result<Nodes> {
    let class = Path::new(SYS_V4L);
    match src {
        CameraSource::UsbPort(port) => {
            let n = usb::video_nodes_of_port(class, port);
            if n.is_empty() {
                bail!("no video node on USB port {port}");
            }
            pick_nodes(&n, Some(port.clone()))
        }
        CameraSource::Device(path) => {
            let port = usb::port_of_video(class, path);
            let mut n = match &port {
                Some(p) => usb::video_nodes_of_port(class, p),
                None => vec![],
            };
            // The configured node goes first.
            n.retain(|x| x != path);
            n.insert(0, path.clone());
            pick_nodes(&n, port)
        }
        CameraSource::Replay(_)
        | CameraSource::Y8Replay(_)
        | CameraSource::Csi { .. }
        | CameraSource::CameraId(_) => {
            bail!("a replay source or a camera ID is not a V4L2 camera")
        }
    }
}

/// The MJPEG sizes and frame intervals of a capture node, biggest size first.
fn read_modes(dev: &Device) -> Result<Vec<(VideoMode, Vec<Fraction>)>> {
    let mut out: Vec<(VideoMode, Vec<Fraction>)> = Vec::new();
    for fs in dev.enum_framesizes(mjpg())? {
        let sizes: Vec<(u32, u32)> = match fs.size {
            FrameSizeEnum::Discrete(d) => vec![(d.width, d.height)],
            FrameSizeEnum::Stepwise(s) => vec![(s.max_width, s.max_height)],
        };
        for (w, h) in sizes {
            let mut intervals: Vec<Fraction> = dev
                .enum_frameintervals(mjpg(), w, h)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|i| match i.interval {
                    FrameIntervalEnum::Discrete(f) if f.numerator > 0 => Some(f),
                    FrameIntervalEnum::Stepwise(s) if s.min.numerator > 0 => Some(s.min),
                    _ => None,
                })
                .collect();
            intervals.sort_by(|a, b| {
                (b.denominator as f64 / b.numerator as f64)
                    .total_cmp(&(a.denominator as f64 / a.numerator as f64))
            });
            intervals.dedup_by(|a, b| a.numerator * b.denominator == b.numerator * a.denominator);
            if intervals.is_empty() || out.iter().any(|(m, _)| m.width == w && m.height == h) {
                continue;
            }
            let fps = intervals
                .iter()
                .map(|f| f.denominator as f64 / f.numerator as f64)
                .collect();
            out.push((
                VideoMode {
                    width: w,
                    height: h,
                    fps,
                },
                intervals,
            ));
        }
    }
    out.sort_by_key(|(m, _)| std::cmp::Reverse(m.width as u64 * m.height as u64));
    if out.is_empty() {
        bail!("the camera offers no MJPEG mode");
    }
    Ok(out)
}

/// The parts of a control description that the bridge uses.
#[derive(Debug, Clone)]
struct Ctrl {
    id: u32,
    minimum: i64,
    maximum: i64,
    default: i64,
    /// The values of a menu control.
    items: Vec<i64>,
}

/// Reads the description of one control. `None` when the camera does not have it.
///
/// The bridge asks only for the controls that it uses. `Device::query_controls` of the `v4l` crate
/// asks for all of them, and panics on a type that it does not know, for example the rectangle
/// type of new kernels.
fn query_control(dev: &Device, id: u32) -> Option<Ctrl> {
    let fd = dev.handle().fd();
    let mut q = v4l2_queryctrl {
        id,
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_QUERYCTRL,
            &mut q as *mut _ as *mut std::ffi::c_void,
        )
    }
    .ok()?;
    if q.flags & CTRL_FLAG_DISABLED != 0 {
        return None;
    }
    let mut items = Vec::new();
    if q.type_ == CTRL_TYPE_MENU {
        for index in q.minimum.max(0)..=q.maximum {
            let mut m = v4l2_querymenu {
                id,
                index: index as u32,
                ..unsafe { std::mem::zeroed() }
            };
            let r = unsafe {
                v4l2::ioctl(
                    fd,
                    v4l2::vidioc::VIDIOC_QUERYMENU,
                    &mut m as *mut _ as *mut std::ffi::c_void,
                )
            };
            // The driver gives an error for an item that the camera does not have.
            if r.is_ok() {
                items.push(index as i64);
            }
        }
    }
    Some(Ctrl {
        id,
        minimum: q.minimum as i64,
        maximum: q.maximum as i64,
        default: q.default_value as i64,
        items,
    })
}

/// What `cameras` prints for one camera.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraReport {
    pub port: Option<String>,
    pub capture: PathBuf,
    pub meta: Option<PathBuf>,
    pub product: String,
    pub serial: String,
    pub usb_speed_mbps: u32,
    pub clock_hz: Option<u32>,
    pub modes: Vec<VideoMode>,
    pub exposure_us: Option<(f64, f64)>,
    pub gain: Option<(i64, i64)>,
}

/// Every USB camera with an MJPEG node.
pub fn list_cameras() -> Vec<CameraReport> {
    let mut out = Vec::new();
    for (port, nodes) in usb::video_devices(Path::new(SYS_V4L)) {
        let Ok(n) = pick_nodes(&nodes, Some(port.clone())) else {
            continue;
        };
        let Ok(dev) = Device::with_path(&n.capture) else {
            continue;
        };
        let u = usb::read_device(Path::new(SYS_USB), &port).unwrap_or_default();
        out.push(CameraReport {
            port: Some(port),
            capture: n.capture.clone(),
            meta: n.meta.clone(),
            product: u.product,
            serial: u.serial,
            usb_speed_mbps: u.speed_mbps,
            clock_hz: u.clock_hz,
            modes: read_modes(&dev)
                .map(|m| m.into_iter().map(|(m, _)| m).collect())
                .unwrap_or_default(),
            exposure_us: query_control(&dev, cid::EXPOSURE_ABSOLUTE)
                .map(|d| (d.minimum as f64 * 100.0, d.maximum as f64 * 100.0)),
            gain: query_control(&dev, cid::GAIN).map(|d| (d.minimum, d.maximum)),
        });
    }
    out
}

/// The timing facts of a frame, from its metadata buffer.
#[derive(Debug, Clone, Copy, Default)]
struct FrameMeta {
    pts: Option<u32>,
    scr: Option<(u32, u16)>,
}

/// The start of a stream. Some cameras ignore an exposure that is set before the stream, and still
/// read it back as set. So the bridge sets the exposure and the gain after the first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starting {
    FirstFrame,
    /// The controls are set. This number of frames can still have the old values.
    Settle(u32),
    Done,
}

pub struct V4l2Camera {
    info: CameraInfo,
    nodes: Nodes,
    dev: Device,
    meta_dev: Option<Device>,
    video: Option<MmapQueue>,
    meta: Option<MmapQueue>,
    intervals: Vec<(u32, u32, Vec<Fraction>)>,
    exposure: Option<Ctrl>,
    exposure_auto: Option<Ctrl>,
    auto_priority: Option<Ctrl>,
    backlight: Option<Ctrl>,
    gain: Option<Ctrl>,
    clock: UvcClock,
    controls: Controls,
    model_offset_ns: i64,
    fallback_latency_ns: u64,
    pending_meta: VecDeque<(u32, FrameMeta)>,
    seq0: Option<u32>,
    last_ts: u64,
    clock_reported: bool,
    starting: Starting,
}

impl V4l2Camera {
    pub fn open_config(cfg: &CameraConfig) -> Result<Self> {
        let nodes = find_nodes(&cfg.source()?)?;
        Self::open(nodes, cfg.model_offset_ns, cfg.fallback_latency_ns)
    }

    pub fn open(nodes: Nodes, model_offset_ns: i64, fallback_latency_ns: u64) -> Result<Self> {
        let dev = Device::with_path(&nodes.capture)
            .with_context(|| format!("open {}", nodes.capture.display()))?;
        let caps = dev.query_caps()?;
        let usb = nodes
            .port
            .as_deref()
            .and_then(|p| usb::read_device(Path::new(SYS_USB), p));
        let modes = read_modes(&dev)?;
        let exposure = query_control(&dev, cid::EXPOSURE_ABSOLUTE);
        let gain = query_control(&dev, cid::GAIN);
        let meta_dev = match &nodes.meta {
            Some(m) => match Device::with_path(m) {
                Ok(d) => Some(d),
                Err(e) => {
                    log::warn!("cannot open the metadata node {}: {e}", m.display());
                    None
                }
            },
            None => {
                log::warn!(
                    "{}: no UVC metadata node: every frame uses the fallback timestamp",
                    nodes.capture.display()
                );
                None
            }
        };
        let model = usb
            .as_ref()
            .map(|u| u.product.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or(caps.card.clone());
        let clock_hz = usb.as_ref().and_then(|u| u.clock_hz);
        if let Some(u) = &usb {
            log::info!(
                "{}: {:?} on port {} at {} Mbit/s, dwClockFrequency {:?}",
                nodes.capture.display(),
                model,
                u.port,
                u.speed_mbps,
                clock_hz
            );
            if let Some(w) = usb::slow_link_warning(u, &model) {
                log::warn!("{w}");
            }
        }
        Ok(Self {
            info: CameraInfo {
                model,
                serial: usb.as_ref().map(|u| u.serial.clone()).unwrap_or_default(),
                modes: modes.iter().map(|(m, _)| m.clone()).collect(),
                exposure_range: exposure
                    .as_ref()
                    .map(|d| (d.minimum.max(1) as f64 * 100.0, d.maximum as f64 * 100.0))
                    .unwrap_or((100.0, 1_000_000.0)),
                exposure_steps_us: Vec::new(),
                gain_range: gain
                    .as_ref()
                    .map(|d| (d.minimum as f64, d.maximum as f64))
                    .unwrap_or((0.0, 0.0)),
                usb_port: nodes.port.clone(),
                device: Some(nodes.capture.clone()),
                camera_id: None,
                payload: PayloadKind::Jpeg,
            },
            intervals: modes
                .into_iter()
                .map(|(m, f)| (m.width, m.height, f))
                .collect(),
            exposure,
            exposure_auto: query_control(&dev, cid::EXPOSURE_AUTO),
            auto_priority: query_control(&dev, cid::EXPOSURE_AUTO_PRIORITY),
            backlight: query_control(&dev, cid::BACKLIGHT_COMPENSATION),
            starting: Starting::Done,
            gain,
            clock: UvcClock::new(ClockConfig {
                nominal_hz: clock_hz.map(f64::from),
                ..Default::default()
            }),
            controls: Controls {
                exposure_us: 1000.0,
                gain: 0.0,
                exposure_auto: false,
            },
            model_offset_ns,
            fallback_latency_ns,
            nodes,
            dev,
            meta_dev,
            video: None,
            meta: None,
            pending_meta: VecDeque::new(),
            seq0: None,
            last_ts: 0,
            clock_reported: false,
        })
    }

    fn set(&self, id: u32, v: i64) -> io::Result<()> {
        self.dev.set_control(Control {
            id,
            value: Value::Integer(v),
        })
    }

    /// Sets the controls that select how the camera exposes. They work before the stream starts.
    fn set_modes(&self, auto: bool) -> Result<()> {
        if let Some(d) = &self.exposure_auto {
            let items = &d.items;
            let v = if !auto {
                EXPOSURE_MANUAL
            } else if items.contains(&EXPOSURE_APERTURE_PRIORITY) || items.is_empty() {
                EXPOSURE_APERTURE_PRIORITY
            } else {
                EXPOSURE_AUTO_MODE
            };
            self.set(d.id, v)
                .with_context(|| format!("set exposure auto to {v}"))?;
        }
        // The camera must not lower its frame rate in dim light.
        if let Some(d) = &self.auto_priority
            && let Err(e) = self.set(d.id, 0)
        {
            log::debug!("exposure auto priority: {e}");
        }
        // On the DECXIN OV9281 (1bcf:2cd1), 1 lowers the frame rate and 2 to 4 stop the images. On
        // other cameras it is a brightness control of auto exposure, so auto uses the default.
        if let Some(d) = &self.backlight {
            let v = if auto { d.default } else { 0 }.clamp(d.minimum, d.maximum);
            if let Err(e) = self.set(d.id, v) {
                log::warn!("set backlight compensation to {v}: {e}");
            }
        }
        Ok(())
    }

    /// Sets the exposure and the gain. `controls` then holds the values that the camera got.
    /// The clamp is necessary: the driver changes a value outside the range with no error.
    fn set_values(&mut self, c: &Controls) -> Result<()> {
        let mut used = c.clone();
        if !c.exposure_auto
            && let Some(d) = &self.exposure
        {
            let v = ((c.exposure_us / 100.0).round() as i64).clamp(d.minimum, d.maximum);
            self.set(d.id, v)
                .with_context(|| format!("set exposure_time_absolute to {v}"))?;
            used.exposure_us = v as f64 * 100.0;
        }
        if let Some(d) = &self.gain {
            let v = (c.gain.round() as i64).clamp(d.minimum, d.maximum);
            self.set(d.id, v)
                .with_context(|| format!("set gain to {v}"))?;
            used.gain = v as f64;
        }
        self.controls = used;
        Ok(())
    }

    fn interval_for(&self, w: u32, h: u32, fps: f64) -> Option<Fraction> {
        let (_, _, f) = self.intervals.iter().find(|(a, b, _)| *a == w && *b == h)?;
        f.iter()
            .min_by(|a, b| {
                let fa = a.denominator as f64 / a.numerator as f64;
                let fb = b.denominator as f64 / b.numerator as f64;
                (fa - fps).abs().total_cmp(&(fb - fps).abs())
            })
            .copied()
    }

    /// Reads every metadata buffer that is ready. Each SCR goes to the clock model.
    fn drain_meta(&mut self, wait: Duration) -> io::Result<()> {
        let Some(q) = &self.meta else { return Ok(()) };
        let mut wait = wait;
        while let Some(d) = q.dequeue(wait)? {
            wait = Duration::ZERO;
            let blocks = uvc_meta::parse(q.data(&d));
            q.queue(d.index)?;
            let (pts, scr) = uvc_meta::frame_times(&blocks);
            for b in &blocks {
                if let Some((stc, dev_sof)) = b.scr {
                    self.clock.add(ClockSample {
                        host_ns: b.host_ns,
                        host_sof: b.host_sof & 0x7FF,
                        stc,
                        dev_sof,
                    });
                }
            }
            self.pending_meta
                .push_back((d.sequence, FrameMeta { pts, scr }));
            while self.pending_meta.len() > 16 {
                self.pending_meta.pop_front();
            }
        }
        Ok(())
    }

    fn take_meta(&mut self, seq: u32) -> Option<FrameMeta> {
        while let Some((s, _)) = self.pending_meta.front() {
            if *s < seq {
                self.pending_meta.pop_front();
            } else {
                break;
            }
        }
        match self.pending_meta.front() {
            Some((s, m)) if *s == seq => {
                let m = *m;
                self.pending_meta.pop_front();
                Some(m)
            }
            _ => None,
        }
    }
}

impl Camera for V4l2Camera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, p: &StartParams) -> Result<()> {
        self.stop();
        let f = self
            .dev
            .set_format(&Format::new(p.width, p.height, mjpg()))
            .context("set the MJPEG format")?;
        if f.fourcc != mjpg() || f.width != p.width || f.height != p.height {
            bail!(
                "the camera chose {}x{} {} for {}x{} MJPG",
                f.width,
                f.height,
                f.fourcc,
                p.width,
                p.height
            );
        }
        if let Some(i) = self.interval_for(p.width, p.height, p.fps) {
            let got = self
                .dev
                .set_params(&Parameters::new(i))
                .context("set the frame interval")?;
            log::info!(
                "{}: {}x{} MJPG at {}/{} s",
                self.nodes.capture.display(),
                p.width,
                p.height,
                got.interval.numerator,
                got.interval.denominator
            );
            if got.interval.numerator as u64 * i.denominator as u64
                != i.numerator as u64 * got.interval.denominator as u64
            {
                log::warn!(
                    "{}: the camera did not take {}/{} s",
                    self.nodes.capture.display(),
                    i.numerator,
                    i.denominator
                );
            }
        }
        self.set_modes(p.controls.exposure_auto)?;
        self.controls = p.controls.clone();
        self.starting = Starting::FirstFrame;
        self.clock.reset();
        self.pending_meta.clear();
        self.seq0 = None;
        self.last_ts = 0;
        // The metadata queue starts first, so the first frame has its blocks.
        if let Some(md) = &self.meta_dev {
            match MmapQueue::new(md, BUF_TYPE_META_CAPTURE, 16).and_then(|mut q| {
                q.start()?;
                Ok(q)
            }) {
                Ok(q) => self.meta = Some(q),
                Err(e) => log::warn!("cannot stream the metadata node: {e}"),
            }
        }
        let mut q = MmapQueue::new(&self.dev, BUF_TYPE_VIDEO_CAPTURE, VIDEO_BUFFERS)
            .context("allocate the capture buffers")?;
        q.start().context("start streaming")?;
        self.video = Some(q);
        Ok(())
    }

    fn stop(&mut self) {
        self.video = None;
        self.meta = None;
    }

    /// The kernel answers ENODEV for each call on the node of a camera that was unplugged.
    fn is_present(&self) -> bool {
        const ENODEV: i32 = 19;
        !matches!(self.dev.query_caps(), Err(e) if e.raw_os_error() == Some(ENODEV))
    }

    fn apply(&mut self, c: &Controls) -> Result<()> {
        if self.starting == Starting::FirstFrame {
            // The first frame sets the values.
            self.set_modes(c.exposure_auto)?;
            self.controls = c.clone();
            return Ok(());
        }
        self.set_modes(c.exposure_auto)?;
        self.set_values(c)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let end = Instant::now() + timeout;
        loop {
            let Some(q) = &self.video else {
                std::thread::sleep(timeout);
                return Ok(None);
            };
            let left = end.saturating_duration_since(Instant::now());
            let Some(d) = q.dequeue(left).context("capture")? else {
                return Ok(None);
            };
            let arrival_ns = monotonic_ns();
            let jpeg = q.data(&d).to_vec();
            q.queue(d.index).context("requeue a capture buffer")?;
            if d.flags & BUF_FLAG_ERROR != 0 || jpeg.len() < 4 {
                log::debug!("dropped a damaged frame (sequence {})", d.sequence);
                if Instant::now() >= end {
                    return Ok(None);
                }
                continue;
            }
            // The metadata buffer of this frame is done with the frame, or very soon after.
            self.drain_meta(Duration::ZERO)?;
            if self.meta.is_some()
                && self
                    .pending_meta
                    .back()
                    .is_none_or(|(s, _)| *s < d.sequence)
            {
                self.drain_meta(Duration::from_millis(5))?;
            }
            let fm = self.take_meta(d.sequence).unwrap_or_default();
            match self.starting {
                Starting::FirstFrame => {
                    let c = self.controls.clone();
                    self.set_values(&c)?;
                    self.starting = Starting::Settle(SETTLE_FRAMES);
                    continue;
                }
                Starting::Settle(n) if n > 0 => {
                    self.starting = Starting::Settle(n - 1);
                    continue;
                }
                _ => self.starting = Starting::Done,
            }
            let seq0 = *self.seq0.get_or_insert(d.sequence);

            let recovered = fm.pts.and_then(|pts| self.clock.convert(pts));
            let time = recovered
                .map(|(host, _)| (host as i64 + self.model_offset_ns).max(0) as u64)
                .filter(|t| *t <= arrival_ns && arrival_ns - t < 2_000_000_000);
            let fallback = d.timestamp_ns.saturating_sub(self.fallback_latency_ns);
            let (ts, ok) = next_timestamp(self.last_ts, fallback, time);
            let source = if ok {
                TimestampSource::Recovered
            } else {
                TimestampSource::Fallback
            };
            if let (true, false, Some((_, method))) = (ok, self.clock_reported, recovered) {
                self.clock_reported = true;
                log::info!(
                    "{}: UVC clock recovered ({:?}), fitted rate {:?} Hz",
                    self.nodes.capture.display(),
                    method,
                    self.clock.clock_hz()
                );
            }
            self.last_ts = ts;
            return Ok(Some(Frame {
                sequence: d.sequence.wrapping_sub(seq0) as u64,
                kind: PayloadKind::Jpeg,
                data: jpeg,
                timestamp_ns: ts,
                timestamp_source: source,
                exposure_us: self.controls.exposure_us,
                gain: self.controls.gain,
                arrival_ns,
                uvc_debug: Some(UvcDebug {
                    pts: fm.pts.unwrap_or(0),
                    scr_stc: fm.scr.map(|s| s.0).unwrap_or(0),
                    scr_sof: fm.scr.map(|s| s.1).unwrap_or(0),
                }),
            }));
        }
    }
}
