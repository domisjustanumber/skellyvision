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

mod dma_heap;
mod sensor;

use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use v4l::v4l_sys::{v4l2_capability, v4l2_format};
use v4l::v4l2;

use super::ioctl::{query_control, vioctl, zeroed};
use super::queue::{BUF_TYPE_VIDEO_CAPTURE, BUF_TYPE_VIDEO_CAPTURE_MPLANE, CaptureQueue};
use crate::camera::encoded::{RawCamera, RawFrame};
use crate::camera::{CameraInfo, Controls, StartParams};
use crate::clock::{clock_ns, monotonic_ns};
use crate::config::{CsiClock, CsiSource};
use crate::encode::{ENCODER_BUDGET_PX_PER_S, Nv12Layout, PictureData};
use crate::frame::{PayloadKind, TimestampSource, VideoMode};
use dma_heap::{allocate, open_heap};
use sensor::{
    LineTiming, cid, enum_sizes, find_sensor_subdev, rates_up_to, read_timing, set_ctrl, set_rate,
    set_sensor_format,
};

const CAP_VIDEO_CAPTURE: u32 = 0x1;
const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x1000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
/// `V4L2_PIX_FMT_GREY`.
const PIX_FMT_GREY: u32 = u32::from_le_bytes(*b"GREY");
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

/// CLOCK_BOOTTIME minus CLOCK_MONOTONIC: the time the system was suspended.
pub fn boottime_offset_ns() -> i64 {
    let m0 = monotonic_ns();
    let b = clock_ns(libc::CLOCK_BOOTTIME);
    let m1 = monotonic_ns();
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
    queue: Option<CaptureQueue>,
    width: u32,
    controls: Controls,
    first_sequence: Option<u32>,
    boottime_offset_ns: i64,
}

impl CsiCamera {
    /// Opens the video node and the sensor subdevice, and reads the modes of the sensor. The camera
    /// starts with this exposure and gain.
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
                    .map(|t| {
                        rates_up_to(
                            t.max_fps(w, h)
                                .min(ENCODER_BUDGET_PX_PER_S / (w * h) as f64),
                        )
                    })
                    .unwrap_or_else(|| vec![30.0]),
            });
        }
        modes.reverse();
        let (exp_range, gain_range) = match &sfd {
            Some(s) => {
                let w = sizes[0].0;
                let exp = query_control(s.as_raw_fd(), cid::EXPOSURE).map(|q| match timing {
                    Some(t) => (
                        q.minimum.max(1) as f64 * t.line_s(w) * 1e6,
                        q.maximum as f64 * t.line_s(w) * 1e6,
                    ),
                    None => (q.minimum as f64, q.maximum as f64),
                });
                let gain = query_control(s.as_raw_fd(), cid::ANALOGUE_GAIN)
                    .or_else(|| query_control(s.as_raw_fd(), cid::GAIN))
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
            queue: None,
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
}

impl RawCamera for CsiCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, params: &StartParams) -> Result<Nv12Layout> {
        self.stop();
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
        if let Some(s) = &self.subdev {
            let timing = self.timing.as_ref();
            set_rate(
                s.as_raw_fd(),
                timing,
                params.width,
                params.height,
                params.fps,
            )?;
        }
        self.apply(&params.controls)?;

        let heap = open_heap(self.heap_path.as_ref())?;
        let new_buffer = || allocate(heap.as_raw_fd(), &layout);
        let mut queue = CaptureQueue::dma(self.video.as_fd(), self.buf_type(), 4, new_buffer)
            .context("make the capture buffers of VICAP")?;
        queue
            .start()
            .with_context(|| format!("start streaming on {}", self.video_path.display()))?;
        self.queue = Some(queue);
        self.first_sequence = None;
        self.boottime_offset_ns = boottime_offset_ns();
        Ok(layout)
    }

    fn stop(&mut self) {
        self.queue = None;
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
        let Some(queue) = &self.queue else {
            std::thread::sleep(timeout);
            return Ok(false);
        };
        let Some(d) = queue.dequeue(timeout).context("take a CSI frame")? else {
            return Ok(false);
        };
        let arrival = monotonic_ns();
        let buffer = queue.dma_buffer(d.index).context("not a DMA buffer")?;
        if d.bad {
            log::warn!("VICAP marked a frame as bad; it is not sent");
            queue.queue(d.index)?;
            return Ok(false);
        }
        let first = *self.first_sequence.get_or_insert(d.sequence);
        let meta = RawFrame {
            sequence: d.sequence.wrapping_sub(first) as u64,
            timestamp_ns: start_of_exposure_ns(
                d.timestamp_ns,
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
        let r = f(
            meta,
            PictureData::DmaBuf {
                fd: buffer.fd.as_raw_fd(),
                len: buffer.len,
            },
        );
        queue.queue(d.index).context("give a CSI buffer back")?;
        r?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
