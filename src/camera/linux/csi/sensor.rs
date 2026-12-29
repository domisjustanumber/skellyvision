//! The sensor of a CSI camera: its subdevice node, its frame sizes, its timing and its controls.

use std::io;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use v4l::v4l_sys::{v4l2_control, v4l2_ext_control, v4l2_ext_controls};
use v4l::v4l2;

use crate::camera::linux::ioctl::{query_control, vioctl, xioctl, zeroed};

/// `MEDIA_BUS_FMT_Y8_1X8`.
pub const MBUS_Y8_1X8: u32 = 0x2001;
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

/// Ioctl numbers that the v4l crate does not have (linux/v4l2-subdev.h), for 64-bit Linux.
mod ioc {
    pub const SUBDEV_G_FMT: u64 = 0xc058_5604;
    pub const SUBDEV_S_FMT: u64 = 0xc058_5605;
    pub const SUBDEV_S_FRAME_INTERVAL: u64 = 0xc030_5616;
    pub const SUBDEV_S_SELECTION: u64 = 0xc040_563e;
    pub const SUBDEV_ENUM_FRAME_SIZE: u64 = 0xc040_564a;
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

/// `struct v4l2_subdev_selection`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SubdevSelection {
    which: u32,
    pad: u32,
    target: u32,
    flags: u32,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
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

const _: () = {
    assert!(std::mem::size_of::<SubdevFormat>() == 88);
    assert!(std::mem::size_of::<SubdevSelection>() == 64);
    assert!(std::mem::size_of::<SubdevFrameSizeEnum>() == 64);
    assert!(std::mem::size_of::<SubdevFrameInterval>() == 48);
};

/// The frame rates that the bridge offers, up to the fastest rate of the sensor.
pub const RATE_STEPS: [f64; 8] = [30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0];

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
            ["ov9281", "ov9282", "mvcam", "veye", "imx219"]
                .iter()
                .any(|k| lower.contains(k))
                .then(|| (Path::new("/dev").join(e.file_name()), name))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Sets pad 0 of a subdevice to a media bus format and a frame size.
pub fn set_subdev_format(fd: RawFd, mbus: u32, width: u32, height: u32) -> Result<()> {
    let mut f = SubdevFormat {
        which: SUBDEV_FORMAT_ACTIVE,
        ..Default::default()
    };
    let _ = xioctl(fd, ioc::SUBDEV_G_FMT, &mut f);
    f.format.width = width;
    f.format.height = height;
    f.format.code = mbus;
    xioctl(fd, ioc::SUBDEV_S_FMT, &mut f)
        .with_context(|| format!("set the media bus format {mbus:#x}"))?;
    let got = (f.format.width, f.format.height, f.format.code);
    if got != (width, height, mbus) {
        bail!(
            "the driver gave {}x{} in format {:#x}, not {width}x{height} in format {mbus:#x}",
            got.0,
            got.1,
            got.2
        );
    }
    Ok(())
}

/// Sets the crop of a pad of a subdevice to a size at 0,0.
pub fn set_subdev_crop(fd: RawFd, pad: u32, width: u32, height: u32) -> Result<()> {
    let mut s = SubdevSelection {
        which: SUBDEV_FORMAT_ACTIVE,
        pad,
        width,
        height,
        ..Default::default()
    };
    xioctl(fd, ioc::SUBDEV_S_SELECTION, &mut s)
        .with_context(|| format!("set the crop of pad {pad}"))?;
    if (s.left, s.top, s.width, s.height) != (0, 0, width, height) {
        bail!(
            "the driver gave a crop of {}x{} at {},{} on pad {pad}, not {width}x{height} at 0,0",
            s.width,
            s.height,
            s.left,
            s.top
        );
    }
    Ok(())
}

/// Sets a sensor subdevice to an 8-bit format at one frame size.
pub fn set_sensor_format(fd: RawFd, mbus: u32, width: u32, height: u32) -> Result<()> {
    set_subdev_format(fd, mbus, width, height).context("set the format of the sensor")?;
    // A driver keeps the horizontal blanking of the mode before, when the new mode allows it. The
    // lowest value gives the shortest line, so the highest frame rate.
    if let Some(q) = query_control(fd, cid::HBLANK)
        && get_ctrl(fd, cid::HBLANK) != Some(q.minimum as i64)
    {
        set_ctrl(fd, cid::HBLANK, q.minimum).context("set the horizontal blanking")?;
    }
    Ok(())
}

/// Sets a control.
pub fn set_ctrl(fd: RawFd, id: u32, value: i32) -> io::Result<()> {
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

/// The pixel rate, blanking and vertical blanking range of a sensor, where its driver has
/// them. They are for the format that the sensor has now.
pub fn read_timing(fd: RawFd) -> Option<LineTiming> {
    let pixel_rate = get_ctrl_i64(fd, cid::PIXEL_RATE)?;
    let hblank = get_ctrl(fd, cid::HBLANK)?;
    let vb = query_control(fd, cid::VBLANK)?;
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

/// The frame sizes of pad 0 of a sensor subdevice in a media bus format, largest first.
pub fn enum_sizes(fd: RawFd, mbus: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for index in 0..32 {
        let mut e = SubdevFrameSizeEnum {
            index,
            code: mbus,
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

/// Sets the frame rate of a sensor.
pub fn set_rate(
    fd: RawFd,
    timing: Option<&LineTiming>,
    width: u32,
    height: u32,
    fps: f64,
) -> Result<()> {
    if let Some(t) = timing {
        let v = t.vblank_for(width, height, fps);
        return set_ctrl(fd, cid::VBLANK, v as i32)
            .context("set the vertical blanking for the frame rate");
    }
    let mut fi = SubdevFrameInterval {
        numerator: 1000,
        denominator: (fps * 1000.0).round() as u32,
        which: SUBDEV_FORMAT_ACTIVE,
        ..Default::default()
    };
    xioctl(fd, ioc::SUBDEV_S_FRAME_INTERVAL, &mut fi)
        .context("set the frame interval of the sensor")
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
