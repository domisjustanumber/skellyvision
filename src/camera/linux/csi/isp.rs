//! The ISP of the RV1126B with fixed parameters, for a colour CSI camera (spec `phase2-csi.md`,
//! section 3, "Colour cameras").
//!
//! The bridge sends one buffer of parameters before the stream starts: black level, white-balance
//! gains, colour matrix and gamma. The debayer and the conversion to full-range BT.601 work with the
//! defaults of the driver (ADR-1JD7).

use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::open_rw;
use super::sensor::{set_subdev_crop, set_subdev_format};
use crate::camera::linux::queue::{BUF_TYPE_META_OUTPUT, CaptureQueue};

/// The fixed values of a colour sensor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColourSensor {
    /// A part of the name of its subdevice.
    pub name: &'static str,
    /// The media bus code of its 8-bit Bayer format.
    pub mbus: u32,
    /// The one mode that the bridge offers.
    pub size: (u32, u32),
    /// The black level, in 12-bit units.
    pub black: u16,
    /// The white-balance gains of red and blue when the config has none.
    pub white_balance: [f64; 2],
    /// From linear camera RGB to linear sRGB, row by row.
    pub matrix: [f64; 9],
}

/// The values of the IMX219 are those of Raspberry Pi for light of 4600 K (ADR-8WXC).
pub const COLOUR_SENSORS: [ColourSensor; 1] = [ColourSensor {
    name: "imx219",
    mbus: 0x3014, // MEDIA_BUS_FMT_SRGGB8_1X8
    size: (1920, 1080),
    black: 256,
    white_balance: [1.65, 1.49],
    matrix: [
        2.18174, -0.70887, -0.47287, //
        -0.70196, 2.76426, -1.06231, //
        -0.25157, -0.71978, 1.97135,
    ],
}];

/// The byte positions in `struct isp35_isp_params_cfg` (linux/rk-isp35-config.h). The struct is
/// packed, and its size is `SIZE`.
mod at {
    pub const SIZE: usize = 13065;
    pub const EN_UPDATE: usize = 0;
    pub const ENS: usize = 8;
    pub const CFG_UPDATE: usize = 16;
    pub const BLACK: usize = 1765;
    pub const OB_PREDGAIN: usize = 1785;
    pub const OB_MAX: usize = 1787;
    pub const GAINS: usize = 1791;
    pub const CCM: usize = 6197;
    pub const CCM_COEFF: usize = 6201;
    pub const CCM_LUMA: usize = 6225;
    pub const CCM_ALPHA: usize = 6231;
    pub const CCM_ENHANCE: usize = 6269;
    pub const CCM_HF_FACTOR: usize = 6281;
    pub const GAMMA_DENSE: usize = 6316;
    pub const GAMMA_Y: usize = 6319;
}

/// Black level, white-balance gains, colour matrix and gamma: `ISP35_MODULE_*`.
const MODULES: u64 = 1 << 1 | 1 << 5 | 1 << 8 | 1 << 9;

/// The parameters of a sensor with these white-balance gains, in the form of the driver.
pub fn parameters(sensor: &ColourSensor, white_balance: [f64; 2]) -> Vec<u8> {
    let mut p = vec![0u8; at::SIZE];
    let mut put = |at: usize, values: &[u16]| {
        for (i, v) in values.iter().enumerate() {
            p[at + 2 * i..][..2].copy_from_slice(&v.to_le_bytes());
        }
    };

    put(at::BLACK, &[sensor.black; 4]);
    put(at::OB_PREDGAIN, &[256]);
    put(at::OB_MAX, &[0xfff, 0]);

    // The black level takes a part of the range. All gains give it back, so that white stays white.
    let full = 4095.0 / (4095 - sensor.black) as f64;
    let gain = |v: f64| (v * full * 256.0).round() as u16;
    let (green, red, blue) = (gain(1.0), gain(white_balance[0]), gain(white_balance[1]));
    put(at::GAINS, &[256; 4]);
    for i in 0..3 {
        put(at::GAINS + 8 + 8 * i, &[green, green, blue, red]);
    }

    // The register holds the difference to the identity matrix. Each row has an offset after it.
    for (i, v) in sensor.matrix.iter().enumerate() {
        let identity = if i % 4 == 0 { 1.0 } else { 0.0 };
        let v = ((v - identity) * 128.0).round() as i16 as u16;
        put(at::CCM_COEFF + 2 * (i + i / 3), &[v]);
    }
    put(at::CCM_LUMA, &[38, 75, 15]);
    put(at::CCM_ALPHA, &[1024; 18]); // the full matrix at each brightness
    put(at::CCM_ENHANCE, &[38, 75, 15, 1024]);
    put(at::CCM_HF_FACTOR, &[1024; 17]);
    put(at::GAMMA_Y, &gamma_table());

    p[at::CCM] = 1; // highy_adjust_dis
    p[at::GAMMA_DENSE] = 1;
    for at in [at::EN_UPDATE, at::ENS, at::CFG_UPDATE] {
        p[at..at + 8].copy_from_slice(&MODULES.to_le_bytes());
    }
    p
}

/// The 49 points of the sRGB curve, in 12 bits. The steps of the input are 1 up to 8. Then they double
/// after each 4 points, up to 256.
fn gamma_table() -> [u16; 49] {
    let (mut x, mut step) = (0u32, 1u32);
    std::array::from_fn(|i| {
        let v = x.min(4095) as f64 / 4095.0;
        let y = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        if (8..40).contains(&i) && i % 4 == 0 {
            step *= 2;
        }
        x += step;
        (y * 4095.0).round() as u16
    })
}

/// The node of the entity `name` of the same ISP as the video node `video`.
fn find_node(sys_v4l: &Path, video: &Path, name: &str) -> Result<PathBuf> {
    let device = |node: &Path| std::fs::canonicalize(node.join("device")).ok();
    // The path can be a link, for example a fixed name that udev makes.
    let real = std::fs::canonicalize(video).unwrap_or_else(|_| video.to_path_buf());
    let isp = device(&sys_v4l.join(real.file_name().unwrap_or_default()));
    std::fs::read_dir(sys_v4l)?
        .filter_map(|e| e.ok())
        .find(|e| {
            std::fs::read_to_string(e.path().join("name")).is_ok_and(|n| n.trim() == name)
                && isp.is_some()
                && device(&e.path()) == isp
        })
        .map(|e| Path::new("/dev").join(e.file_name()))
        .with_context(|| {
            format!(
                "{} has no {name}; a colour camera needs the main path of the ISP as csi_video",
                video.display()
            )
        })
}

/// The ISP of one colour camera.
pub struct Isp {
    subdev: OwnedFd,
    params: OwnedFd,
    pub sensor: ColourSensor,
    white_balance: [f64; 2],
    /// The parameters of the running stream.
    queue: Option<CaptureQueue>,
}

impl Isp {
    /// Opens the ISP of the main path `video`, for the sensor subdevice with this name.
    pub fn open(video: &Path, sensor_name: &str, white_balance: [Option<f64>; 2]) -> Result<Self> {
        let lower = sensor_name.to_ascii_lowercase();
        let Some(sensor) = COLOUR_SENSORS.iter().find(|s| lower.contains(s.name)) else {
            bail!("the bridge has no colour values for the sensor {sensor_name}");
        };
        let sys = Path::new("/sys/class/video4linux");
        let open = |name| find_node(sys, video, name).and_then(|p| open_rw(&p));
        Ok(Self {
            subdev: open("rkisp-isp-subdev")?,
            params: open("rkisp-input-params")?,
            sensor: *sensor,
            white_balance: std::array::from_fn(|i| {
                white_balance[i].unwrap_or(sensor.white_balance[i])
            }),
            queue: None,
        })
    }

    /// Sets the size of the picture. The sensor must have its format first.
    pub fn set_format(&self, width: u32, height: u32) -> Result<()> {
        let fd: RawFd = self.subdev.as_raw_fd();
        set_subdev_format(fd, self.sensor.mbus, width, height).context("the input of the ISP")?;
        set_subdev_crop(fd, 0, width, height).context("the input of the ISP")?;
        set_subdev_crop(fd, 2, width, height).context("the output of the ISP")
    }

    /// Sends the parameters. The driver uses them from the first picture of the next stream.
    pub fn send_parameters(&mut self) -> Result<()> {
        self.queue = None;
        let p = parameters(&self.sensor, self.white_balance);
        let mut queue = CaptureQueue::mapped(self.params.as_fd(), BUF_TYPE_META_OUTPUT, 1)
            .context("make the parameter buffer of the ISP")?;
        let buffer = queue.data_mut(0);
        if buffer.len() < p.len() || buffer.len() - p.len() >= 4096 {
            bail!(
                "the ISP driver has parameters of {} bytes, not {}",
                buffer.len(),
                p.len()
            );
        }
        buffer.fill(0);
        buffer[..p.len()].copy_from_slice(&p);
        queue.start().context("send the parameters to the ISP")?;
        self.queue = Some(queue);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.queue = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(p: &[u8], at: usize) -> i16 {
        i16::from_le_bytes([p[at], p[at + 1]])
    }

    #[test]
    fn parameters_have_the_form_of_the_driver() {
        let p = parameters(&COLOUR_SENSORS[0], [1.2, 1.3]);
        assert_eq!(read(&p, at::BLACK), 256);
        // Green, blue and red of the first gain set: value x 4095 / 3839 x 256.
        assert_eq!(read(&p, at::GAINS + 8), 273);
        assert_eq!(read(&p, at::GAINS + 12), 355);
        assert_eq!(read(&p, at::GAINS + 14), 328);
        // The first row, its offset, and the start of the second row.
        let row: Vec<i16> = (0..6).map(|i| read(&p, at::CCM_COEFF + 2 * i)).collect();
        assert_eq!(row, [151, -91, -61, 0, -90, 226]);
        // The last coefficient of blue. The luma weights come after its offset.
        assert_eq!(read(&p, at::CCM_COEFF + 20), 124);
        assert_eq!(read(&p, at::CCM_COEFF + 22), 0);
    }

    #[test]
    fn the_gamma_table_is_the_srgb_curve() {
        let t = gamma_table();
        assert_eq!((t[0], t[48]), (0, 4095));
        // Point 36 is the input 1024: a quarter gives 0.5371 (sRGB).
        assert!((t[36] as i32 - 2199).abs() <= 1, "{}", t[36]);
        assert!(t.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn finds_the_nodes_of_the_same_isp() {
        let d = tempfile::tempdir().unwrap();
        for (node, name, isp) in [
            ("video29", "rkisp-input-params", "rkisp-vir0"),
            ("video31", "rkisp_mainpath", "rkisp-vir1"),
            ("video37", "rkisp-input-params", "rkisp-vir1"),
        ] {
            let n = d.path().join(node);
            std::fs::create_dir(&n).unwrap();
            std::fs::create_dir_all(d.path().join("devices").join(isp)).unwrap();
            std::fs::write(n.join("name"), format!("{name}\n")).unwrap();
            std::os::unix::fs::symlink(d.path().join("devices").join(isp), n.join("device"))
                .unwrap();
        }
        let find = |v: &str, n| find_node(d.path(), Path::new(v), n);
        let p = find("/dev/video31", "rkisp-input-params").unwrap();
        assert_eq!(p, Path::new("/dev/video37"));
        assert!(find("/dev/video31", "rkisp-isp-subdev").is_err());
        assert!(find("/dev/video99", "rkisp-input-params").is_err());
    }
}
