//! A source that replays a folder of 8-bit greyscale images (binary PGM, `P5`) as raw frames,
//! for tests of the encode path on any system (spec `phase2-csi.md`, section 9). It stands in
//! for a CSI camera: each picture is the luma plane of an NV12 picture with flat chroma, and
//! its timestamp source is "CSI frame start".

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::encoded::{RawCamera, RawFrame, arrival_now};
use super::{CameraInfo, Controls, StartParams};
use crate::clock::{monotonic_ns, sleep_until_ns};
use crate::encode::{Nv12Layout, PictureData};
use crate::frame::{PayloadKind, TimestampSource, VideoMode};

/// One 8-bit greyscale image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreyImage {
    pub width: u32,
    pub height: u32,
    /// `width * height` bytes, row by row.
    pub pixels: Vec<u8>,
}

/// Reads a binary PGM file with a maximum value of 255.
pub fn parse_pgm(d: &[u8]) -> Result<GreyImage> {
    if d.len() < 2 || &d[..2] != b"P5" {
        bail!("not a binary PGM (P5) file");
    }
    let mut pos = 2;
    let mut fields = [0u32; 3];
    for f in &mut fields {
        // Skip white space and comments.
        loop {
            while pos < d.len() && d[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos < d.len() && d[pos] == b'#' {
                while pos < d.len() && d[pos] != b'\n' {
                    pos += 1;
                }
            } else {
                break;
            }
        }
        let start = pos;
        while pos < d.len() && d[pos].is_ascii_digit() {
            pos += 1;
        }
        *f = std::str::from_utf8(&d[start..pos])?
            .parse()
            .context("a PGM header field")?;
    }
    // One white space byte ends the header.
    pos += 1;
    let [width, height, maxval] = fields;
    if maxval != 255 {
        bail!("only 8-bit PGM files (maximum value 255) are supported");
    }
    let n = width as usize * height as usize;
    if width == 0 || height == 0 || d.len() < pos + n {
        bail!("the PGM data is shorter than {width}x{height}");
    }
    Ok(GreyImage {
        width,
        height,
        pixels: d[pos..pos + n].to_vec(),
    })
}

/// Writes a binary PGM file.
pub fn write_pgm(img: &GreyImage) -> Vec<u8> {
    let mut v = format!("P5\n{} {}\n255\n", img.width, img.height).into_bytes();
    v.extend_from_slice(&img.pixels);
    v
}

/// The PGM files of a folder, in name order. At most `limit` files are read. All must have the
/// size of the first.
pub fn read_pgm_folder(dir: &Path, limit: usize) -> Result<Vec<GreyImage>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("read the folder {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pgm"))
        })
        .collect();
    paths.sort();
    paths.truncate(limit);
    let mut out: Vec<GreyImage> = Vec::with_capacity(paths.len());
    for p in &paths {
        let d = std::fs::read(p).with_context(|| format!("read {}", p.display()))?;
        let img = parse_pgm(&d).with_context(|| format!("read {}", p.display()))?;
        if let Some(first) = out.first() {
            if (img.width, img.height) != (first.width, first.height) {
                bail!("{} has another size than the first image", p.display());
            }
        }
        out.push(img);
    }
    if out.is_empty() {
        bail!("no .pgm files in {}", dir.display());
    }
    Ok(out)
}

/// The Y8 replay source.
pub struct Y8Replay {
    info: CameraInfo,
    images: Vec<GreyImage>,
    layout: Nv12Layout,
    nv12: Vec<u8>,
    fps: Option<f64>,
    controls: Controls,
    next_ns: u64,
    sequence: u64,
}

impl Y8Replay {
    pub fn open(dir: &Path, rates: &[f64]) -> Result<Self> {
        let images = read_pgm_folder(dir, 2000)?;
        let (w, h) = (images[0].width, images[0].height);
        let mut fps: Vec<f64> = if rates.is_empty() {
            vec![30.0]
        } else {
            rates.to_vec()
        };
        fps.sort_by(|a, b| b.total_cmp(a));
        let layout = Nv12Layout::new(w, h, 0);
        Ok(Self {
            info: CameraInfo {
                model: "Y8 replay".into(),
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
                payload: PayloadKind::H264,
            },
            images,
            layout,
            nv12: layout.blank(),
            fps: None,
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

impl RawCamera for Y8Replay {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, params: &StartParams) -> Result<Nv12Layout> {
        if (params.width, params.height) != (self.layout.width, self.layout.height) {
            bail!(
                "the Y8 replay is {}x{}, not {}x{}",
                self.layout.width,
                self.layout.height,
                params.width,
                params.height
            );
        }
        self.controls = params.controls.clone();
        self.fps = Some(params.fps);
        self.sequence = 0;
        self.next_ns = monotonic_ns();
        Ok(self.layout)
    }

    fn stop(&mut self) {
        self.fps = None;
    }

    fn apply(&mut self, controls: &Controls) -> Result<()> {
        self.controls = controls.clone();
        Ok(())
    }

    fn next_picture(
        &mut self,
        timeout: Duration,
        f: &mut dyn FnMut(RawFrame, PictureData<'_>) -> Result<()>,
    ) -> Result<bool> {
        let Some(fps) = self.fps else {
            std::thread::sleep(timeout);
            return Ok(false);
        };
        let now = monotonic_ns();
        if self.next_ns > now + timeout.as_nanos() as u64 {
            sleep_until_ns(now + timeout.as_nanos() as u64);
            return Ok(false);
        }
        sleep_until_ns(self.next_ns);
        let interval = (1e9 / fps.max(0.1)) as u64;
        let img = &self.images[(self.sequence as usize) % self.images.len()];
        self.layout
            .put_luma(&mut self.nv12, &img.pixels, img.width as usize)?;
        // As for a CSI camera: the scheduled time is the frame start, after the exposure.
        let exposure_ns = (self.controls.exposure_us * 1000.0) as u64;
        let meta = RawFrame {
            sequence: self.sequence,
            timestamp_ns: self.next_ns.saturating_sub(exposure_ns),
            timestamp_source: TimestampSource::CsiFrameStart,
            exposure_us: self.controls.exposure_us,
            gain: self.controls.gain,
            arrival_ns: arrival_now(),
        };
        f(meta, PictureData::Cpu(&self.nv12))?;
        self.sequence += 1;
        self.next_ns += interval;
        let now = monotonic_ns();
        if self.next_ns + 4 * interval < now {
            self.next_ns = now;
        }
        Ok(true)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test pattern: a ramp that moves with `phase`.
    pub fn ramp(width: u32, height: u32, phase: u32) -> GreyImage {
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.push(((x + 2 * y + 7 * phase) % 256) as u8);
            }
        }
        GreyImage {
            width,
            height,
            pixels,
        }
    }

    pub fn write_folder(dir: &Path, width: u32, height: u32, n: u32) {
        for i in 0..n {
            std::fs::write(
                dir.join(format!("{i:04}.pgm")),
                write_pgm(&ramp(width, height, i)),
            )
            .unwrap();
        }
    }

    #[test]
    fn pgm_round_trips_with_comments() {
        let img = ramp(5, 3, 1);
        assert_eq!(parse_pgm(&write_pgm(&img)).unwrap(), img);
        let mut d = b"P5 # made by a test\n5 3\n255\n".to_vec();
        d.extend_from_slice(&img.pixels);
        assert_eq!(parse_pgm(&d).unwrap(), img);
        assert!(parse_pgm(b"P5\n2 2\n65535\n12345678").is_err());
        assert!(parse_pgm(b"P2\n").is_err());
    }

    #[test]
    fn replay_gives_flat_chroma_pictures_at_the_rate() {
        let dir = tempfile::tempdir().unwrap();
        write_folder(dir.path(), 32, 16, 3);
        let mut r = Y8Replay::open(dir.path(), &[100.0]).unwrap();
        let layout = r
            .start(&StartParams {
                width: 32,
                height: 16,
                fps: 100.0,
                controls: Controls {
                    exposure_us: 1000.0,
                    gain: 0.0,
                    exposure_auto: false,
                },
                encoder: Default::default(),
            })
            .unwrap();
        let mut got = Vec::new();
        while got.len() < 4 {
            r.next_picture(Duration::from_millis(50), &mut |m, d| {
                let PictureData::Cpu(p) = d else { panic!() };
                assert!(p[layout.chroma_offset()..].iter().all(|b| *b == 128));
                got.push((m, p[layout.hor_stride as usize + 1]));
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(got[3].0.sequence, 3);
        assert_eq!(got[3].0.timestamp_ns - got[0].0.timestamp_ns, 30_000_000);
        // Pixel (1, 1) of image i is 1 + 2 + 7 i.
        assert_eq!(got[1].1, 10);
        assert_eq!(got[3].1, 3);
    }
}
