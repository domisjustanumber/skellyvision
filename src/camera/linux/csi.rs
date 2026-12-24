//! CSI cameras on a Rockchip SoC: capture through VICAP (the `rkcif` driver) with no ISP, into
//! NV12 DMA buffers with flat chroma (spec `phase2-csi.md`, sections 3 and 5).
//!
//! The bridge allocates each capture buffer from a DMA heap at NV12 size: a luma plane of
//! stride x aligned height, then a chroma plane of half that. It fills the chroma with 128
//! once. VICAP writes only the 8-bit luma (`GREY`) at the start of the buffer, so each
//! filled buffer is an NV12 picture with flat chroma, and the encoder reads it with no copy.
//!
//! The sensor controls are on the sensor subdevice: exposure (`V4L2_CID_EXPOSURE`, in lines),
//! analogue gain, and the frame rate through vertical blanking (`V4L2_CID_VBLANK`) or the
//! frame interval of the subdevice. This module is for sensor drivers in the style of the
//! mainline `ov9282` driver. The VEYE `mvcam` driver comes in build step 3.
//!
//! An OV9281 on the LuckFox Aura uses this path (decision BDC0). The facts marked "verify" in the
//! spec still apply.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use v4l::v4l_sys::{
    v4l2_buffer, v4l2_capability, v4l2_control, v4l2_ext_control, v4l2_ext_controls, v4l2_format,
    v4l2_plane, v4l2_queryctrl, v4l2_requestbuffers,
};
use v4l::v4l2;

use crate::camera::encoded::{RawCamera, RawFrame};
use crate::camera::{CameraInfo, Controls, StartParams};
use crate::clock::monotonic_ns;
use crate::config::{CsiClock, CsiSource};
use crate::encode::{Nv12Layout, PictureData};
use crate::frame::{PayloadKind, TimestampSource, VideoMode};

const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const BUF_TYPE_VIDEO_CAPTURE_MPLANE: u32 = 9;
const MEMORY_DMABUF: u32 = 4;
const CAP_VIDEO_CAPTURE: u32 = 0x1;
const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x1000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const BUF_FLAG_ERROR: u32 = 0x40;
/// `V4L2_PIX_FMT_GREY`.
const PIX_FMT_GREY: u32 = u32::from_le_bytes(*b"GREY");
/// `MEDIA_BUS_FMT_Y8_1X8`.
const MBUS_Y8_1X8: u32 = 0x2001;
const SUBDEV_FORMAT_ACTIVE: u32 = 1;

/// Control ids (linux/v4l2-controls.h).
pub mod cid {
    pub const EXPOSURE: u32 = 0x0098_0911;
    pub const GAIN: u32 = 0x0098_0913;
    pub const VBLANK: u32 = 0x009e_0901;
    pub const HBLANK: u32 = 0x009e_0902;
    pub const ANALOGUE_GAIN: u32 = 0x009e_0903;
    pub const PIXEL_RATE: u32 = 0x009f_0902;
}

/// Ioctl numbers that the v4l crate does not have (linux/v4l2-subdev.h, linux/dma-heap.h,
/// linux/dma-buf.h), for 64-bit Linux.
mod ioc {
    pub const SUBDEV_G_FMT: u64 = 0xc058_5604;
    pub const SUBDEV_S_FMT: u64 = 0xc058_5605;
    pub const SUBDEV_S_FRAME_INTERVAL: u64 = 0xc030_5616;
    pub const SUBDEV_ENUM_FRAME_SIZE: u64 = 0xc040_564a;
    pub const DMA_HEAP_ALLOC: u64 = 0xc018_4800;
    pub const DMA_BUF_SYNC: u64 = 0x4008_6200;
}

/// `struct v4l2_mbus_framefmt`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MbusFrameFmt {
    width: u32,
    height: u32,
    code: u32,
    field: u32,
    colorspace: u32,
    enc: u16,
    quantization: u16,
    xfer_func: u16,
    flags: u16,
    reserved: [u16; 10],
}

/// `struct v4l2_subdev_format`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SubdevFormat {
    which: u32,
    pad: u32,
    format: MbusFrameFmt,
    stream: u32,
    reserved: [u32; 7],
}

/// `struct v4l2_subdev_frame_size_enum`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SubdevFrameSizeEnum {
    index: u32,
    pad: u32,
    code: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
    which: u32,
    stream: u32,
    reserved: [u32; 7],
}

/// `struct v4l2_subdev_frame_interval`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SubdevFrameInterval {
    pad: u32,
    numerator: u32,
    denominator: u32,
    stream: u32,
    which: u32,
    reserved: [u32; 7],
}

/// `struct dma_heap_allocation_data`.
#[repr(C)]
#[derive(Default)]
struct HeapAlloc {
    len: u64,
    fd: u32,
    fd_flags: u32,
    heap_flags: u64,
}

const _: () = {
    assert!(std::mem::size_of::<SubdevFormat>() == 88);
    assert!(std::mem::size_of::<SubdevFrameSizeEnum>() == 64);
    assert!(std::mem::size_of::<SubdevFrameInterval>() == 48);
    assert!(std::mem::size_of::<HeapAlloc>() == 24);
};

/// The DMA heaps to try, in order, when the config names none (verify on the Aura).
pub const DEFAULT_HEAPS: [&str; 3] = [
    "/dev/dma_heap/system-dma32",
    "/dev/dma_heap/system",
    "/dev/dma_heap/cma",
];

/// The frame rates that the bridge offers, up to the fastest rate of the sensor.
pub const RATE_STEPS: [f64; 8] = [30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0];

fn xioctl<T>(fd: RawFd, req: u64, arg: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: `arg` is the struct that `req` names, and it lives for the call.
        let r = unsafe { libc::ioctl(fd, req as _, arg as *mut T as *mut libc::c_void) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// The ioctl number type is `c_ulong` on glibc and `c_int` on musl; the cast keeps the bits.
#[allow(clippy::unnecessary_cast)]
fn vioctl<T>(fd: RawFd, req: v4l2::vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
    xioctl(fd, req as u64, arg)
}

fn open_rw(path: &Path) -> Result<OwnedFd> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: a plain open of a device node.
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error()).with_context(|| format!("open {}", path.display()));
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn zeroed<T>() -> T {
    // SAFETY: the V4L2 structs are plain C data, valid when all zero.
    unsafe { std::mem::zeroed() }
}

/// The time of `clock` now, in nanoseconds.
fn clock_ns(clock: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is valid for the call.
    unsafe { libc::clock_gettime(clock, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// CLOCK_BOOTTIME minus CLOCK_MONOTONIC: the time the system was suspended.
pub fn boottime_offset_ns() -> i64 {
    let m0 = clock_ns(libc::CLOCK_MONOTONIC);
    let b = clock_ns(libc::CLOCK_BOOTTIME);
    let m1 = clock_ns(libc::CLOCK_MONOTONIC);
    b as i64 - (m0 / 2 + m1 / 2) as i64
}

/// Start of exposure from the frame-start time of VICAP (spec `phase2-csi.md`, section 5):
/// the frame start in CLOCK_MONOTONIC, minus the exposure, plus the per-model offset that the
/// timing test measures.
pub fn start_of_exposure_ns(
    frame_start_ns: u64,
    clock: CsiClock,
    boottime_offset_ns: i64,
    exposure_us: f64,
    model_offset_ns: i64,
) -> u64 {
    let mono = match clock {
        CsiClock::Boottime => frame_start_ns as i64 - boottime_offset_ns,
        CsiClock::Monotonic => frame_start_ns as i64,
    };
    (mono - (exposure_us * 1000.0).round() as i64 + model_offset_ns).max(0) as u64
}

/// The frame rates to offer for a mode, up to `max_fps`. Each mode offers at least 30 fps
/// (the floor of the spec), and its fastest rate.
pub fn rates_up_to(max_fps: f64) -> Vec<f64> {
    let max = (max_fps * 100.0).floor() / 100.0;
    let mut v: Vec<f64> = RATE_STEPS.iter().copied().filter(|r| *r <= max).collect();
    if v.last().is_none_or(|l| max - l >= 1.0) && max >= 30.0 {
        v.push(max.floor());
    }
    if v.is_empty() {
        v.push(30.0);
    }
    v.sort_by(|a, b| b.total_cmp(a));
    v.dedup();
    v
}

/// The timing facts of a sensor that the controls need.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineTiming {
    /// Pixels per second.
    pub pixel_rate: f64,
    /// Pixels of horizontal blanking.
    pub hblank: u32,
    /// The lowest vertical blanking, in lines.
    pub vblank_min: u32,
    pub vblank_max: u32,
}

impl LineTiming {
    /// Seconds per line for a width.
    pub fn line_s(&self, width: u32) -> f64 {
        (width + self.hblank) as f64 / self.pixel_rate
    }

    /// The fastest frame rate of a mode.
    pub fn max_fps(&self, width: u32, height: u32) -> f64 {
        1.0 / (self.line_s(width) * (height + self.vblank_min) as f64)
    }

    /// The vertical blanking for a frame rate.
    pub fn vblank_for(&self, width: u32, height: u32, fps: f64) -> u32 {
        let lines = (1.0 / (fps * self.line_s(width))).round() as i64 - height as i64;
        lines.clamp(self.vblank_min as i64, self.vblank_max as i64) as u32
    }

    /// Exposure lines for a time in microseconds.
    pub fn exposure_lines(&self, width: u32, us: f64) -> i32 {
        (us * 1e-6 / self.line_s(width)).round().max(1.0) as i32
    }
}

/// One capture buffer: a DMA buffer at NV12 size.
struct DmaBuffer {
    fd: OwnedFd,
    len: usize,
}

impl DmaBuffer {
    /// Allocates a buffer and fills it: black luma and flat chroma.
    fn new(heap: RawFd, layout: &Nv12Layout) -> Result<Self> {
        let len = layout.size();
        let mut a = HeapAlloc {
            len: len as u64,
            fd_flags: (libc::O_RDWR | libc::O_CLOEXEC) as u32,
            ..Default::default()
        };
        xioctl(heap, ioc::DMA_HEAP_ALLOC, &mut a).context("allocate a DMA buffer")?;
        // SAFETY: the heap gave a new descriptor that nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(a.fd as RawFd) };
        // SAFETY: the mapping covers the buffer and is removed before the function returns.
        unsafe {
            let p = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            );
            if p == libc::MAP_FAILED {
                return Err(io::Error::last_os_error()).context("map a DMA buffer");
            }
            // DMA_BUF_SYNC_START | WRITE, then DMA_BUF_SYNC_END | WRITE.
            let mut sync: u64 = 2;
            let _ = xioctl(fd.as_raw_fd(), ioc::DMA_BUF_SYNC, &mut sync);
            let bytes = std::slice::from_raw_parts_mut(p as *mut u8, len);
            bytes[..layout.chroma_offset()].fill(0);
            bytes[layout.chroma_offset()..].fill(crate::encode::FLAT_CHROMA);
            sync = 4 | 2;
            let _ = xioctl(fd.as_raw_fd(), ioc::DMA_BUF_SYNC, &mut sync);
            libc::munmap(p, len);
        }
        Ok(Self { fd, len })
    }
}

/// The sensor subdevice node of a video node: the first subdevice in sysfs whose name holds a
/// known sensor driver name.
pub fn find_sensor_subdev(sys_v4l: &Path) -> Option<(PathBuf, String)> {
    let mut found: Vec<(PathBuf, String)> = std::fs::read_dir(sys_v4l)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("v4l-subdev"))
        .filter_map(|e| {
            let name = std::fs::read_to_string(e.path().join("name")).ok()?;
            let name = name.trim().to_string();
            let lower = name.to_ascii_lowercase();
            ["ov9281", "ov9282", "mvcam", "veye"]
                .iter()
                .any(|k| lower.contains(k))
                .then(|| (Path::new("/dev").join(e.file_name()), name))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// A CSI camera.
pub struct CsiCamera {
    info: CameraInfo,
    video: OwnedFd,
    video_path: PathBuf,
    subdev: Option<OwnedFd>,
    mplane: bool,
    timing: Option<LineTiming>,
    clock: CsiClock,
    model_offset_ns: i64,
    heap_path: Option<PathBuf>,
    buffers: Vec<DmaBuffer>,
    layout: Option<Nv12Layout>,
    streaming: bool,
    width: u32,
    controls: Controls,
    first_sequence: Option<u32>,
    boottime_offset_ns: i64,
}

impl CsiCamera {
    /// Opens the video node and the sensor subdevice, and reads the modes of the sensor.
    /// Opens the camera. It starts with this exposure and gain.
    pub fn open(source: &CsiSource, exposure_us: f64, gain: f64) -> Result<Self> {
        let video = source.video.as_path();
        let vfd = open_rw(video)?;
        let mut cap: v4l2_capability = zeroed();
        vioctl(vfd.as_raw_fd(), v4l2::vidioc::VIDIOC_QUERYCAP, &mut cap)
            .with_context(|| format!("{} is not a V4L2 device", video.display()))?;
        let caps = if cap.capabilities & CAP_DEVICE_CAPS != 0 {
            cap.device_caps
        } else {
            cap.capabilities
        };
        let mplane = caps & CAP_VIDEO_CAPTURE_MPLANE != 0;
        if !mplane && caps & CAP_VIDEO_CAPTURE == 0 {
            bail!("{} is not a capture node", video.display());
        }
        let (sub_path, sub_name) = match &source.subdev {
            Some(p) => {
                // The path can be a link, for example a fixed name that udev makes.
                let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let name = real
                    .file_name()
                    .and_then(|n| {
                        std::fs::read_to_string(
                            Path::new("/sys/class/video4linux").join(n).join("name"),
                        )
                        .ok()
                    })
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| p.display().to_string());
                (Some(p.to_path_buf()), name)
            }
            None => match find_sensor_subdev(Path::new("/sys/class/video4linux")) {
                Some((p, n)) => (Some(p), n),
                None => (
                    None,
                    String::from_utf8_lossy(&cap.card)
                        .trim_end_matches('\0')
                        .into(),
                ),
            },
        };
        let sfd = sub_path.as_deref().map(open_rw).transpose()?;
        let sizes = sfd
            .as_ref()
            .map(|s| enum_sizes(s.as_raw_fd()))
            .unwrap_or_default();
        if sizes.is_empty() {
            bail!(
                "the sensor of {} gives no 8-bit mono frame size; check the device tree and csi_subdev",
                video.display()
            );
        }
        // The pixel rate and the blanking depend on the format, so set each mode to read them. The
        // largest mode is last, and its timing gives the exposure range.
        let mut timing = None;
        let mut modes: Vec<VideoMode> = Vec::new();
        for &(w, h) in sizes.iter().rev() {
            if let Some(s) = &sfd {
                set_sensor_format(s.as_raw_fd(), w, h)?;
                timing = read_timing(s.as_raw_fd());
            }
            modes.push(VideoMode {
                width: w,
                height: h,
                fps: timing
                    .map(|t| rates_up_to(t.max_fps(w, h)))
                    .unwrap_or_else(|| vec![30.0]),
            });
        }
        modes.reverse();
        let (exp_range, gain_range) = match &sfd {
            Some(s) => {
                let w = sizes[0].0;
                let exp = query(s.as_raw_fd(), cid::EXPOSURE).map(|q| match timing {
                    Some(t) => (
                        q.minimum.max(1) as f64 * t.line_s(w) * 1e6,
                        q.maximum as f64 * t.line_s(w) * 1e6,
                    ),
                    None => (q.minimum as f64, q.maximum as f64),
                });
                let gain = query(s.as_raw_fd(), cid::ANALOGUE_GAIN)
                    .or_else(|| query(s.as_raw_fd(), cid::GAIN))
                    .map(|q| (q.minimum as f64, q.maximum as f64));
                (exp.unwrap_or((10.0, 100_000.0)), gain.unwrap_or((0.0, 0.0)))
            }
            None => ((10.0, 100_000.0), (0.0, 0.0)),
        };
        log::info!(
            "CSI camera {} ({sub_name}): {} modes, {}",
            video.display(),
            modes.len(),
            if mplane {
                "multi-plane"
            } else {
                "single-plane"
            }
        );
        Ok(Self {
            info: CameraInfo {
                model: sub_name,
                serial: String::new(),
                modes,
                exposure_range: exp_range,
                exposure_steps_us: Vec::new(),
                gain_range,
                usb_port: None,
                device: Some(video.to_path_buf()),
                camera_id: None,
                payload: PayloadKind::H264,
            },
            video: vfd,
            video_path: video.to_path_buf(),
            subdev: sfd,
            mplane,
            timing,
            clock: source.clock,
            model_offset_ns: source.model_offset_ns,
            heap_path: source.dma_heap.clone(),
            buffers: Vec::new(),
            layout: None,
            streaming: false,
            width: sizes[0].0,
            controls: Controls {
                exposure_us,
                gain,
                exposure_auto: false,
            },
            first_sequence: None,
            boottime_offset_ns: 0,
        })
    }

    fn buf_type(&self) -> u32 {
        if self.mplane {
            BUF_TYPE_VIDEO_CAPTURE_MPLANE
        } else {
            BUF_TYPE_VIDEO_CAPTURE
        }
    }

    fn open_heap(&self) -> Result<OwnedFd> {
        match &self.heap_path {
            Some(p) => open_rw(p),
            None => {
                for p in DEFAULT_HEAPS {
                    if let Ok(fd) = open_rw(Path::new(p)) {
                        return Ok(fd);
                    }
                }
                bail!("no DMA heap in /dev/dma_heap; set dma_heap in the config")
            }
        }
    }

    /// Sets the format of the sensor and of the video node. Returns the bytes per line.
    fn set_format(&mut self, width: u32, height: u32) -> Result<u32> {
        if let Some(s) = &self.subdev {
            set_sensor_format(s.as_raw_fd(), width, height)?;
            self.timing = read_timing(s.as_raw_fd());
        }
        let mut fmt: v4l2_format = zeroed();
        fmt.type_ = self.buf_type();
        // SAFETY: the union member matches the buffer type.
        unsafe {
            if self.mplane {
                let p = &mut fmt.fmt.pix_mp;
                p.width = width;
                p.height = height;
                p.pixelformat = PIX_FMT_GREY;
                p.num_planes = 1;
            } else {
                let p = &mut fmt.fmt.pix;
                p.width = width;
                p.height = height;
                p.pixelformat = PIX_FMT_GREY;
            }
        }
        vioctl(self.video.as_raw_fd(), v4l2::vidioc::VIDIOC_S_FMT, &mut fmt)
            .context("set the capture format to GREY")?;
        // SAFETY: as above.
        let (w, h, pf, bpl) = unsafe {
            if self.mplane {
                let p = &fmt.fmt.pix_mp;
                (
                    p.width,
                    p.height,
                    p.pixelformat,
                    p.plane_fmt[0].bytesperline,
                )
            } else {
                let p = &fmt.fmt.pix;
                (p.width, p.height, p.pixelformat, p.bytesperline)
            }
        };
        if (w, h, pf) != (width, height, PIX_FMT_GREY) {
            bail!("VICAP gave {w}x{h} in format {pf:#x}, not {width}x{height} GREY");
        }
        Ok(bpl.max(width))
    }

    fn set_rate(&self, width: u32, height: u32, fps: f64) -> Result<()> {
        let Some(s) = &self.subdev else { return Ok(()) };
        if let Some(t) = &self.timing {
            let v = t.vblank_for(width, height, fps);
            return set_ctrl(s.as_raw_fd(), cid::VBLANK, v as i32)
                .context("set the vertical blanking for the frame rate");
        }
        let mut fi = SubdevFrameInterval {
            numerator: 1000,
            denominator: (fps * 1000.0).round() as u32,
            which: SUBDEV_FORMAT_ACTIVE,
            ..Default::default()
        };
        xioctl(s.as_raw_fd(), ioc::SUBDEV_S_FRAME_INTERVAL, &mut fi)
            .context("set the frame interval of the sensor")
    }

    fn queue(&self, index: usize) -> io::Result<()> {
        let b = &self.buffers[index];
        let mut plane: v4l2_plane = zeroed();
        let mut buf: v4l2_buffer = zeroed();
        buf.type_ = self.buf_type();
        buf.memory = MEMORY_DMABUF;
        buf.index = index as u32;
        if self.mplane {
            plane.m.fd = b.fd.as_raw_fd();
            plane.length = b.len as u32;
            buf.m.planes = &mut plane;
            buf.length = 1;
        } else {
            buf.m.fd = b.fd.as_raw_fd();
            buf.length = b.len as u32;
        }
        vioctl(self.video.as_raw_fd(), v4l2::vidioc::VIDIOC_QBUF, &mut buf)
    }

    fn release_buffers(&mut self) {
        if self.streaming {
            let mut t = self.buf_type();
            let _ = vioctl(
                self.video.as_raw_fd(),
                v4l2::vidioc::VIDIOC_STREAMOFF,
                &mut t,
            );
            self.streaming = false;
        }
        let mut req: v4l2_requestbuffers = zeroed();
        req.type_ = self.buf_type();
        req.memory = MEMORY_DMABUF;
        let _ = vioctl(
            self.video.as_raw_fd(),
            v4l2::vidioc::VIDIOC_REQBUFS,
            &mut req,
        );
        self.buffers.clear();
    }
}

/// Sets a sensor subdevice to 8-bit mono at one frame size.
fn set_sensor_format(fd: RawFd, width: u32, height: u32) -> Result<()> {
    let mut f = SubdevFormat {
        which: SUBDEV_FORMAT_ACTIVE,
        ..Default::default()
    };
    let _ = xioctl(fd, ioc::SUBDEV_G_FMT, &mut f);
    f.format.width = width;
    f.format.height = height;
    f.format.code = MBUS_Y8_1X8;
    xioctl(fd, ioc::SUBDEV_S_FMT, &mut f).context("set the sensor format to 8-bit mono")?;
    let got = (f.format.width, f.format.height, f.format.code);
    if got != (width, height, MBUS_Y8_1X8) {
        bail!(
            "the sensor gave {}x{} in format {:#x}, not {width}x{height} in 8-bit mono",
            got.0,
            got.1,
            got.2
        );
    }
    // A driver keeps the horizontal blanking of the mode before, when the new mode allows it. The
    // lowest value gives the shortest line, so the highest frame rate.
    if let Some(q) = query(fd, cid::HBLANK)
        && get_ctrl(fd, cid::HBLANK) != Some(q.minimum as i64)
    {
        set_ctrl(fd, cid::HBLANK, q.minimum).context("set the horizontal blanking")?;
    }
    Ok(())
}

/// Sets a control.
fn set_ctrl(fd: RawFd, id: u32, value: i32) -> io::Result<()> {
    let mut c = v4l2_control { id, value };
    vioctl(fd, v4l2::vidioc::VIDIOC_S_CTRL, &mut c)
}

/// Reads a control.
fn get_ctrl(fd: RawFd, id: u32) -> Option<i64> {
    let mut c = v4l2_control { id, value: 0 };
    vioctl(fd, v4l2::vidioc::VIDIOC_G_CTRL, &mut c).ok()?;
    Some(c.value as i64)
}

/// Reads a 64-bit control. `VIDIOC_G_CTRL` refuses one, and `VIDIOC_QUERYCTRL` gives it as 0.
fn get_ctrl_i64(fd: RawFd, id: u32) -> Option<i64> {
    let mut c: v4l2_ext_control = zeroed();
    c.id = id;
    let mut all: v4l2_ext_controls = zeroed();
    all.count = 1;
    all.controls = &mut c;
    vioctl(fd, v4l2::vidioc::VIDIOC_G_EXT_CTRLS, &mut all).ok()?;
    // SAFETY: the kernel fills `value64` for a 64-bit control.
    Some(unsafe { c.__bindgen_anon_1.value64 })
}

fn query(fd: RawFd, id: u32) -> Option<v4l2_queryctrl> {
    let mut q: v4l2_queryctrl = zeroed();
    q.id = id;
    vioctl(fd, v4l2::vidioc::VIDIOC_QUERYCTRL, &mut q).ok()?;
    Some(q)
}

/// The pixel rate, blanking and vertical blanking range of a sensor, where its driver has
/// them. They are for the format that the sensor has now.
fn read_timing(fd: RawFd) -> Option<LineTiming> {
    let pixel_rate = get_ctrl_i64(fd, cid::PIXEL_RATE)?;
    let hblank = get_ctrl(fd, cid::HBLANK)?;
    let vb = query(fd, cid::VBLANK)?;
    if pixel_rate <= 0 {
        return None;
    }
    Some(LineTiming {
        pixel_rate: pixel_rate as f64,
        hblank: hblank.max(0) as u32,
        vblank_min: vb.minimum.max(0) as u32,
        vblank_max: vb.maximum.max(0) as u32,
    })
}

/// The 8-bit mono frame sizes of pad 0 of a sensor subdevice, largest first.
fn enum_sizes(fd: RawFd) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for index in 0..32 {
        let mut e = SubdevFrameSizeEnum {
            index,
            code: MBUS_Y8_1X8,
            which: SUBDEV_FORMAT_ACTIVE,
            ..Default::default()
        };
        if xioctl(fd, ioc::SUBDEV_ENUM_FRAME_SIZE, &mut e).is_err() {
            break;
        }
        if e.max_width > 0 && e.max_height > 0 {
            out.push((e.max_width, e.max_height));
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.0 * s.1));
    out.dedup();
    out
}

impl RawCamera for CsiCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, params: &StartParams) -> Result<Nv12Layout> {
        self.release_buffers();
        let bpl = self.set_format(params.width, params.height)?;
        if bpl % 16 != 0 {
            bail!(
                "VICAP uses {bpl} bytes per line, which is not a multiple of 16; the encoder cannot read the buffer in place"
            );
        }
        let layout = Nv12Layout::new(params.width, params.height, bpl);
        if layout.hor_stride != bpl {
            bail!(
                "the NV12 stride {} differs from the VICAP stride {bpl}",
                layout.hor_stride
            );
        }
        self.width = params.width;
        self.set_rate(params.width, params.height, params.fps)?;
        self.apply(&params.controls)?;

        let heap = self.open_heap()?;
        let count = 4;
        let mut req: v4l2_requestbuffers = zeroed();
        req.count = count;
        req.type_ = self.buf_type();
        req.memory = MEMORY_DMABUF;
        vioctl(
            self.video.as_raw_fd(),
            v4l2::vidioc::VIDIOC_REQBUFS,
            &mut req,
        )
        .context("ask VICAP for DMA buffer import")?;
        for _ in 0..req.count {
            self.buffers
                .push(DmaBuffer::new(heap.as_raw_fd(), &layout)?);
        }
        for i in 0..self.buffers.len() {
            self.queue(i).context("queue a capture buffer")?;
        }
        let mut t = self.buf_type();
        vioctl(
            self.video.as_raw_fd(),
            v4l2::vidioc::VIDIOC_STREAMON,
            &mut t,
        )
        .with_context(|| format!("start streaming on {}", self.video_path.display()))?;
        self.streaming = true;
        self.layout = Some(layout);
        self.first_sequence = None;
        self.boottime_offset_ns = boottime_offset_ns();
        Ok(layout)
    }

    fn stop(&mut self) {
        self.release_buffers();
        self.layout = None;
    }

    fn apply(&mut self, controls: &Controls) -> Result<()> {
        self.controls = controls.clone();
        let Some(s) = &self.subdev else { return Ok(()) };
        let lines = match &self.timing {
            Some(t) => t.exposure_lines(self.width, controls.exposure_us),
            None => controls.exposure_us.round() as i32,
        };
        set_ctrl(s.as_raw_fd(), cid::EXPOSURE, lines).context("set the exposure")?;
        let gain = controls.gain.round() as i32;
        if set_ctrl(s.as_raw_fd(), cid::ANALOGUE_GAIN, gain).is_err() {
            let _ = set_ctrl(s.as_raw_fd(), cid::GAIN, gain);
        }
        // Report the exposure that the lines give.
        if let Some(t) = &self.timing {
            self.controls.exposure_us = lines as f64 * t.line_s(self.width) * 1e6;
        }
        Ok(())
    }

    fn next_picture(
        &mut self,
        timeout: Duration,
        f: &mut dyn FnMut(RawFrame, PictureData<'_>) -> Result<()>,
    ) -> Result<bool> {
        if !self.streaming {
            std::thread::sleep(timeout);
            return Ok(false);
        }
        let mut pfd = libc::pollfd {
            fd: self.video.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        let n = unsafe {
            libc::poll(
                &mut pfd,
                1,
                timeout.as_millis().min(i32::MAX as u128) as i32,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(e).context("wait for a CSI frame");
        }
        if n == 0 {
            return Ok(false);
        }
        let mut plane: v4l2_plane = zeroed();
        let mut buf: v4l2_buffer = zeroed();
        buf.type_ = self.buf_type();
        buf.memory = MEMORY_DMABUF;
        if self.mplane {
            buf.m.planes = &mut plane;
            buf.length = 1;
        }
        match vioctl(self.video.as_raw_fd(), v4l2::vidioc::VIDIOC_DQBUF, &mut buf) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e).context("take a CSI frame"),
        }
        let arrival = monotonic_ns();
        let index = buf.index as usize;
        if buf.flags & BUF_FLAG_ERROR != 0 || index >= self.buffers.len() {
            log::warn!("VICAP marked a frame as bad; it is not sent");
            if index < self.buffers.len() {
                self.queue(index)?;
            }
            return Ok(false);
        }
        let first = *self.first_sequence.get_or_insert(buf.sequence);
        let fs_ns =
            buf.timestamp.tv_sec as u64 * 1_000_000_000 + buf.timestamp.tv_usec as u64 * 1000;
        let meta = RawFrame {
            sequence: buf.sequence.wrapping_sub(first) as u64,
            timestamp_ns: start_of_exposure_ns(
                fs_ns,
                self.clock,
                self.boottime_offset_ns,
                self.controls.exposure_us,
                self.model_offset_ns,
            ),
            timestamp_source: TimestampSource::CsiFrameStart,
            exposure_us: self.controls.exposure_us,
            gain: self.controls.gain,
            arrival_ns: arrival,
        };
        let b = &self.buffers[index];
        let r = f(
            meta,
            PictureData::DmaBuf {
                fd: b.fd.as_raw_fd(),
                len: b.len,
            },
        );
        self.queue(index).context("give a CSI buffer back")?;
        r?;
        Ok(true)
    }
}

impl Drop for CsiCamera {
    fn drop(&mut self) {
        self.release_buffers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Example numbers in the range of an OV9281: 160 MHz pixel rate, 1280x800 with 176 pixels
    /// of blanking (a line of 1456 pixels, about 9.1 us). The real values come from the driver.
    fn ov9281() -> LineTiming {
        LineTiming {
            pixel_rate: 160_000_000.0,
            hblank: 176,
            vblank_min: 22,
            vblank_max: 0xFFFF - 800,
        }
    }

    #[test]
    fn ov9281_rates_at_the_shortest_line() {
        // The 8-bit timing of the OV9281, measured on the Aura (decision BDC0).
        let t = LineTiming {
            pixel_rate: 192e6,
            hblank: 176,
            vblank_min: 110,
            vblank_max: 51540,
        };
        assert_eq!(t.max_fps(1280, 800).floor(), 144.0);
        let lines = 800 + t.vblank_for(1280, 800, 120.0);
        let fps = 1.0 / (t.line_s(1280) * lines as f64);
        assert!((fps - 120.0).abs() < 0.1, "{fps}");
    }

    #[test]
    fn line_timing_gives_rates_blanking_and_lines() {
        let t = ov9281();
        let max = t.max_fps(1280, 800);
        assert!((max - 133.7).abs() < 0.5, "{max}");
        let vb = t.vblank_for(1280, 800, 30.0);
        let fps = 1.0 / (t.line_s(1280) * (800 + vb) as f64);
        assert!((fps - 30.0).abs() < 0.05, "{fps}");
        assert_eq!(t.exposure_lines(1280, 1000.0), 110);
        assert_eq!(t.vblank_for(1280, 800, 500.0), 22);
    }

    #[test]
    fn rates_include_the_floor_and_the_top() {
        assert_eq!(rates_up_to(133.7), vec![133.0, 120.0, 90.0, 60.0, 30.0]);
        assert_eq!(rates_up_to(120.4), vec![120.0, 90.0, 60.0, 30.0]);
        assert_eq!(rates_up_to(20.0), vec![30.0]);
    }

    #[test]
    fn start_of_exposure_takes_off_suspend_time_and_exposure() {
        // Frame start at 10 s of boot time, after 2 s of suspend.
        let t = start_of_exposure_ns(
            10_000_000_000,
            CsiClock::Boottime,
            2_000_000_000,
            1000.0,
            -500,
        );
        assert_eq!(t, 8_000_000_000 - 1_000_000 - 500);
        let t = start_of_exposure_ns(10_000_000_000, CsiClock::Monotonic, 2_000_000_000, 0.0, 0);
        assert_eq!(t, 10_000_000_000);
    }

    #[test]
    fn finds_the_sensor_subdevice_by_name() {
        let d = tempfile::tempdir().unwrap();
        for (node, name) in [
            ("v4l-subdev0", "rockchip-csi2-dphy0"),
            ("v4l-subdev2", "m00_b_ov9281 4-0060"),
            ("video0", "stream_cif_mipi_id0"),
        ] {
            std::fs::create_dir(d.path().join(node)).unwrap();
            std::fs::write(d.path().join(node).join("name"), format!("{name}\n")).unwrap();
        }
        let (p, n) = find_sensor_subdev(d.path()).unwrap();
        assert_eq!(p, Path::new("/dev/v4l-subdev2"));
        assert_eq!(n, "m00_b_ov9281 4-0060");
    }
}
