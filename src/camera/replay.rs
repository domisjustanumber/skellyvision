//! A camera that replays a folder of JPEG files (spec section 11: the loopback test). It stands
//! in for a UVC camera on a laptop with no cameras, and in CI.
//!
//! The files are sent as they are. The frame size of the mode is the size in the first file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::{Camera, CameraInfo, Controls, StartParams};
use crate::clock::{monotonic_ns, sleep_until_ns};
use crate::frame::{Frame, PayloadKind, TimestampSource, VideoMode};

/// The JPEG files of a folder, in name order. At most `limit` files are read.
pub fn read_jpeg_folder(dir: &Path, limit: usize) -> Result<Vec<Vec<u8>>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("read the folder {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
        })
        .collect();
    paths.sort();
    paths.truncate(limit);
    let mut out = Vec::with_capacity(paths.len());
    for p in &paths {
        let d = std::fs::read(p).with_context(|| format!("read {}", p.display()))?;
        if d.len() < 4 || d[0] != 0xFF || d[1] != 0xD8 {
            bail!("{} is not a JPEG file", p.display());
        }
        out.push(d);
    }
    if out.is_empty() {
        bail!("no .jpg files in {}", dir.display());
    }
    Ok(out)
}

/// The width and height in the first SOF marker of a JPEG.
pub fn jpeg_dimensions(d: &[u8]) -> Option<(u32, u32)> {
    if d.len() < 4 || d[0] != 0xFF || d[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 <= d.len() {
        if d[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = d[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        let is_sof = matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC);
        if is_sof && i + 9 <= d.len() {
            let h = u16::from_be_bytes([d[i + 5], d[i + 6]]) as u32;
            let w = u16::from_be_bytes([d[i + 7], d[i + 8]]) as u32;
            return Some((w, h));
        }
        if m == 0xDA {
            return None;
        }
        i += 2 + len;
    }
    None
}

pub struct ReplayCamera {
    info: CameraInfo,
    files: Vec<Vec<u8>>,
    params: Option<StartParams>,
    controls: Controls,
    next_ns: u64,
    sequence: u64,
}

impl ReplayCamera {
    pub fn open(dir: &Path, rates: &[f64]) -> Result<Self> {
        let files = read_jpeg_folder(dir, 5000)?;
        let (w, h) = jpeg_dimensions(&files[0])
            .with_context(|| format!("no frame size in the first JPEG of {}", dir.display()))?;
        let mut fps: Vec<f64> = if rates.is_empty() {
            vec![30.0]
        } else {
            rates.to_vec()
        };
        fps.sort_by(|a, b| b.total_cmp(a));
        Ok(Self {
            info: CameraInfo {
                model: "Replay".into(),
                serial: dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                modes: vec![VideoMode {
                    width: w,
                    height: h,
                    fps,
                }],
                exposure_range: (1.0, 1_000_000.0),
                exposure_steps_us: Vec::new(),
                gain_range: (0.0, 100.0),
                usb_port: None,
                device: Some(dir.to_path_buf()),
                camera_id: None,
                payload: PayloadKind::Jpeg,
            },
            files,
            params: None,
            controls: Controls {
                exposure_us: 1000.0,
                gain: 0.0,
                exposure_auto: false,
            },
            next_ns: 0,
            sequence: 0,
        })
    }
}

impl Camera for ReplayCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, params: &StartParams) -> Result<()> {
        self.controls = params.controls.clone();
        self.params = Some(params.clone());
        self.sequence = 0;
        self.next_ns = monotonic_ns();
        Ok(())
    }

    fn stop(&mut self) {
        self.params = None;
    }

    fn apply(&mut self, controls: &Controls) -> Result<()> {
        self.controls = controls.clone();
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let Some(p) = &self.params else {
            std::thread::sleep(timeout);
            return Ok(None);
        };
        let now = monotonic_ns();
        if self.next_ns > now + timeout.as_nanos() as u64 {
            sleep_until_ns(now + timeout.as_nanos() as u64);
            return Ok(None);
        }
        sleep_until_ns(self.next_ns);
        let interval = (1e9 / p.fps.max(0.1)) as u64;
        let i = (self.sequence as usize) % self.files.len();
        // Start of exposure: one exposure before the end, which is the scheduled time.
        let exposure_ns = (self.controls.exposure_us * 1000.0) as u64;
        let f = Frame {
            sequence: self.sequence,
            kind: PayloadKind::Jpeg,
            data: self.files[i].clone(),
            timestamp_ns: self.next_ns.saturating_sub(exposure_ns),
            timestamp_source: TimestampSource::Recovered,
            exposure_us: self.controls.exposure_us,
            gain: self.controls.gain,
            arrival_ns: monotonic_ns(),
            uvc_debug: None,
        };
        self.sequence += 1;
        self.next_ns += interval;
        // After a long stall, do not send a burst to catch up.
        let now = monotonic_ns();
        if self.next_ns + 4 * interval < now {
            self.next_ns = now;
        }
        Ok(Some(f))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A JPEG-shaped file: SOI, a SOF0 with the size, filler, EOI. It is not a decodable image;
    /// the bridge never decodes.
    pub fn fake_jpeg(w: u16, h: u16, len: usize) -> Vec<u8> {
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        d.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        d.extend_from_slice(&h.to_be_bytes());
        d.extend_from_slice(&w.to_be_bytes());
        d.extend_from_slice(&[0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        while d.len() + 2 < len {
            d.push((d.len() % 251) as u8 & 0x7F);
        }
        d.extend_from_slice(&[0xFF, 0xD9]);
        d
    }

    #[test]
    fn dimensions_come_from_the_sof() {
        assert_eq!(
            jpeg_dimensions(&fake_jpeg(1280, 720, 300)),
            Some((1280, 720))
        );
        assert_eq!(jpeg_dimensions(&[0xFF, 0xD8, 0xFF, 0xD9]), None);
        assert_eq!(jpeg_dimensions(b"not a jpeg"), None);
    }

    #[test]
    fn replay_paces_frames_at_the_rate() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), fake_jpeg(320, 240, 1000)).unwrap();
        std::fs::write(dir.path().join("b.jpg"), fake_jpeg(320, 240, 2000)).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        let mut c = ReplayCamera::open(dir.path(), &[100.0, 50.0]).unwrap();
        assert_eq!(c.info().modes[0].width, 320);
        assert_eq!(c.info().modes[0].fps, vec![100.0, 50.0]);
        c.start(&StartParams {
            width: 320,
            height: 240,
            fps: 100.0,
            controls: Controls {
                exposure_us: 2000.0,
                gain: 0.0,
                exposure_auto: false,
            },
            encoder: Default::default(),
        })
        .unwrap();
        let t0 = monotonic_ns();
        let mut frames = Vec::new();
        while frames.len() < 11 {
            if let Some(f) = c.next_frame(Duration::from_millis(50)).unwrap() {
                frames.push(f);
            }
        }
        let dt = monotonic_ns() - t0;
        assert!((95_000_000..200_000_000).contains(&dt), "{dt}");
        assert_eq!(frames[1].data.len(), 2000);
        assert_eq!(frames[10].sequence, 10);
        let step = frames[10].timestamp_ns - frames[0].timestamp_ns;
        assert_eq!(step, 100_000_000);
    }
}
