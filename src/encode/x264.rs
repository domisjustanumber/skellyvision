//! The test encoder: x264 through the `ffmpeg` program (spec `phase2-csi.md`, section 4).
//!
//! It is set to match the MPP encoder as closely as x264 can: High profile, 4:2:0 with the same
//! flat chroma, an IDR frame every `gop` frames with SPS and PPS before each one, CABAC and the
//! 8x8 transform, no B-frames, and the same QP range and bitrate cap. The bridge removes the
//! AUD and SEI units that x264 writes, because the MPP stream has none.
//!
//! `ffmpeg` runs as a separate program. The bridge does not link x264 (GPL-2.0), and this back
//! end is only in a build with the feature `test-x264`.
//!
//! `ffmpeg` writes the access unit of a frame after it reads the next frame, and the bridge
//! knows that a unit is complete when the AUD of the next unit arrives. So
//! [`Encoder::encode`] returns the unit of the frame two frames before, and
//! [`Encoder::flush`] returns the last ones.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::h264::{nal, nal_type, split_nal_units};
use super::{EncodeParams, Encoded, Encoder, Nv12Layout, Picture, PictureData};

/// How long to wait for the access unit of a frame.
const UNIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The `ffmpeg` program. The environment variable `GIGE_BRIDGE_FFMPEG` can name another.
fn ffmpeg_program() -> String {
    std::env::var("GIGE_BRIDGE_FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

/// Whether `ffmpeg` runs and has libx264. Tests skip when it does not.
pub fn available() -> bool {
    Command::new(ffmpeg_program())
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("libx264"))
        .unwrap_or(false)
}

/// The `ffmpeg` arguments of a session.
pub fn ffmpeg_args(p: &EncodeParams) -> Vec<String> {
    let s = p.settings.clamped();
    let kbps = (s.max_bitrate_bps / 1000).max(1);
    // The buffer holds about 4 frames at the highest rate.
    let buf_kbit = ((kbps as f64 / p.fps.max(1.0)) * 4.0).ceil().max(1000.0) as u64;
    let params = [
        format!("keyint={}", s.gop),
        format!("min-keyint={}", s.gop),
        "scenecut=0".into(),
        "bframes=0".into(),
        "rc-lookahead=0".into(),
        "sync-lookahead=0".into(),
        "sliced-threads=0".into(),
        "threads=1".into(),
        "repeat-headers=1".into(),
        "aud=1".into(),
        "cabac=1".into(),
        "8x8dct=1".into(),
        "fullrange=on".into(),
        "colormatrix=bt470bg".into(),
        "nal-hrd=none".into(),
        format!("qpmin={}", s.qp_min),
        format!("qpmax={}", s.qp_max),
        format!("bitrate={kbps}"),
        format!("vbv-maxrate={kbps}"),
        format!("vbv-bufsize={buf_kbit}"),
    ]
    .join(":");
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "nv12".into(),
        "-video_size".into(),
        format!("{}x{}", p.layout.width, p.layout.height),
        "-framerate".into(),
        format!("{}", p.fps),
        "-i".into(),
        "pipe:0".into(),
        "-an".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-profile:v".into(),
        "high".into(),
        "-pix_fmt".into(),
        "nv12".into(),
        "-x264-params".into(),
        params,
        "-flush_packets".into(),
        "1".into(),
        "-f".into(),
        "h264".into(),
        "pipe:1".into(),
    ]
}

/// One `ffmpeg` process.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    units: Receiver<Vec<u8>>,
    reader: Option<JoinHandle<()>>,
    layout: Nv12Layout,
    /// The tags of the frames that have no access unit yet, oldest first.
    pending: VecDeque<u64>,
    packed: Vec<u8>,
}

/// x264 through `ffmpeg`.
#[derive(Default)]
pub struct X264Encoder {
    session: Option<Session>,
}

impl X264Encoder {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Removes the AUD and SEI units of an access unit, and writes each unit with a 4-byte start
/// code.
pub fn clean_unit(au: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(au.len());
    for u in split_nal_units(au) {
        if matches!(nal_type(u), nal::AUD | nal::SEI) {
            continue;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(u);
    }
    out
}

/// Splits a byte stream into access units at each AUD. Keeps the bytes after the last AUD.
#[derive(Default)]
pub struct AudSplitter {
    buf: Vec<u8>,
}

impl AudSplitter {
    /// Adds bytes. Returns each access unit that is now complete.
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let starts = aud_starts(&self.buf);
        let mut out = Vec::new();
        if starts.len() >= 2 {
            let last = *starts.last().unwrap();
            for w in starts.windows(2) {
                out.push(self.buf[w[0]..w[1]].to_vec());
            }
            self.buf.drain(..last);
        }
        out
    }

    /// The last access unit, at the end of the stream.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        let rest = std::mem::take(&mut self.buf);
        (!split_nal_units(&rest).is_empty()).then_some(rest)
    }
}

/// The positions of the start codes (3 bytes) of each AUD unit.
fn aud_starts(d: &[u8]) -> Vec<usize> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 4 <= d.len() {
        if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 && d[i + 3] & 0x1F == nal::AUD {
            // A 4-byte start code starts one byte earlier.
            v.push(if i > 0 && d[i - 1] == 0 { i - 1 } else { i });
            i += 4;
        } else {
            i += 1;
        }
    }
    v
}

impl Session {
    fn open(p: &EncodeParams) -> Result<Self> {
        if p.layout.width % 2 != 0 || p.layout.height % 2 != 0 {
            bail!("x264 needs an even width and height");
        }
        let mut child = Command::new(ffmpeg_program())
            .args(ffmpeg_args(p))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("start ffmpeg for the x264 test encoder")?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        let reader = std::thread::Builder::new()
            .name("x264-reader".into())
            .spawn(move || {
                let mut split = AudSplitter::default();
                let mut buf = vec![0u8; 1 << 16];
                loop {
                    match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            for au in split.push(&buf[..n]) {
                                if tx.send(clean_unit(&au)).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                if let Some(au) = split.finish() {
                    let _ = tx.send(clean_unit(&au));
                }
            })?;
        Ok(Self {
            child,
            stdin,
            units: rx,
            reader: Some(reader),
            layout: p.layout,
            pending: VecDeque::new(),
            packed: Vec::new(),
        })
    }

    /// The NV12 picture without stride padding, as `rawvideo` reads it.
    fn pack(&mut self, data: &[u8]) -> Result<()> {
        let l = self.layout;
        let (w, h, s) = (l.width as usize, l.height as usize, l.hor_stride as usize);
        if data.len() < l.size() {
            bail!("the picture is smaller than its layout");
        }
        self.packed.clear();
        for y in 0..h {
            self.packed.extend_from_slice(&data[y * s..y * s + w]);
        }
        let c = l.chroma_offset();
        for y in 0..h / 2 {
            self.packed
                .extend_from_slice(&data[c + y * s..c + y * s + w]);
        }
        Ok(())
    }

    fn take(&mut self, wait: bool) -> Result<Vec<Encoded>> {
        let mut out = Vec::new();
        loop {
            let unit = if wait && out.is_empty() {
                match self.units.recv_timeout(UNIT_TIMEOUT) {
                    Ok(u) => Some(u),
                    Err(RecvTimeoutError::Timeout) => bail!("x264 gave no access unit"),
                    Err(RecvTimeoutError::Disconnected) => None,
                }
            } else {
                self.units.try_recv().ok()
            };
            let Some(data) = unit else { break };
            let Some(tag) = self.pending.pop_front() else {
                bail!("x264 gave more access units than frames");
            };
            out.push(Encoded { tag, data });
        }
        Ok(out)
    }

    fn close(mut self) -> Result<Vec<Encoded>> {
        drop(self.stdin.take());
        let mut out = Vec::new();
        while !self.pending.is_empty() {
            match self.units.recv_timeout(UNIT_TIMEOUT) {
                Ok(data) => {
                    let tag = self.pending.pop_front().unwrap();
                    out.push(Encoded { tag, data });
                }
                Err(_) => break,
            }
        }
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        let _ = self.child.wait();
        Ok(out)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Encoder for X264Encoder {
    fn name(&self) -> &'static str {
        "x264"
    }

    fn start(&mut self, params: &EncodeParams) -> Result<()> {
        self.stop();
        self.session = Some(Session::open(params)?);
        Ok(())
    }

    fn encode(&mut self, picture: Picture<'_>) -> Result<Vec<Encoded>> {
        let s = self
            .session
            .as_mut()
            .context("the x264 encoder is not started")?;
        let PictureData::Cpu(data) = picture.data else {
            bail!("the x264 encoder takes pictures in memory only");
        };
        s.pack(data)?;
        s.stdin
            .as_mut()
            .context("ffmpeg input is closed")?
            .write_all(&s.packed)
            .context("write a frame to ffmpeg")?;
        s.pending.push_back(picture.tag);
        // The unit of a frame is complete two frames later.
        let wait = s.pending.len() >= 3;
        s.take(wait)
    }

    fn flush(&mut self) -> Result<Vec<Encoded>> {
        match self.session.take() {
            Some(s) => s.close(),
            None => Ok(Vec::new()),
        }
    }

    fn stop(&mut self) {
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::h264::{is_self_contained_idr, sps_info};
    use crate::encode::{EncoderSettings, FLAT_CHROMA, colour_patches};

    fn au(units: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }

    #[test]
    fn splitter_cuts_at_each_aud() {
        let a: &[u8] = &[0x09, 0xF0];
        let mut s = AudSplitter::default();
        let stream = [
            au(&[a, &[0x67, 1]]),
            au(&[a, &[0x65, 2]]),
            au(&[a, &[0x65, 3]]),
        ]
        .concat();
        let (first, second) = stream.split_at(9);
        assert!(s.push(first).is_empty());
        let units = s.push(second);
        assert_eq!(units, vec![au(&[a, &[0x67, 1]]), au(&[a, &[0x65, 2]])]);
        assert_eq!(s.finish().unwrap(), au(&[a, &[0x65, 3]]));
    }

    #[test]
    fn clean_unit_removes_aud_and_sei() {
        let au = au(&[
            &[0x09, 0xF0],
            &[0x67, 100],
            &[0x68, 1],
            &[0x06, 5],
            &[0x65, 7],
        ]);
        assert_eq!(
            clean_unit(&au),
            super::tests::au(&[&[0x67, 100], &[0x68, 1], &[0x65, 7]])
        );
    }

    #[test]
    fn args_match_the_aura_encoder_settings() {
        let p = EncodeParams {
            layout: Nv12Layout::new(1280, 720, 0),
            fps: 60.0,
            settings: EncoderSettings::default(),
        };
        let a = ffmpeg_args(&p).join(" ");
        for want in [
            "-profile:v high",
            "-pix_fmt nv12",
            "keyint=1:min-keyint=1",
            "bframes=0",
            "repeat-headers=1",
            "cabac=1:8x8dct=1",
            "fullrange=on:colormatrix=bt470bg",
            "qpmin=10:qpmax=40",
            "vbv-maxrate=200000",
        ] {
            assert!(a.contains(want), "{want} not in {a}");
        }
    }

    /// Runs `ffmpeg` when it is there with libx264.
    #[test]
    fn keeps_the_colours_of_a_picture() {
        if !available() {
            eprintln!("skip: no ffmpeg with libx264");
            return;
        }
        let layout = Nv12Layout::new(320, 240, 336);
        let mut picture = layout.blank();
        colour_patches::paint(&layout, &mut picture);
        let mut e = X264Encoder::new();
        e.start(&EncodeParams {
            layout,
            fps: 30.0,
            settings: EncoderSettings::default(),
        })
        .unwrap();
        for tag in 0..2 {
            let data = PictureData::Cpu(&picture);
            assert!(e.encode(Picture { tag, data }).unwrap().is_empty());
        }
        let units = e.flush().unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), [&units[0].data[..], &units[1].data].concat()).unwrap();
        colour_patches::check_file(&layout, file.path(), 2);
    }

    /// Runs `ffmpeg` when it is there with libx264.
    #[test]
    fn encodes_flat_chroma_pictures_as_idr_units() {
        if !available() {
            eprintln!("skip: no ffmpeg with libx264");
            return;
        }
        let layout = Nv12Layout::new(64, 48, 80);
        let mut e = X264Encoder::new();
        e.start(&EncodeParams {
            layout,
            fps: 30.0,
            settings: EncoderSettings::default(),
        })
        .unwrap();
        let mut got = Vec::new();
        for i in 0..5u64 {
            let mut pic = layout.blank();
            for y in 0..48usize {
                for x in 0..64usize {
                    pic[y * 80 + x] = ((x + y) as u64 * 3 + i * 20) as u8;
                }
            }
            assert_eq!(pic[layout.chroma_offset()], FLAT_CHROMA);
            got.extend(
                e.encode(Picture {
                    tag: 100 + i,
                    data: PictureData::Cpu(&pic),
                })
                .unwrap(),
            );
        }
        got.extend(e.flush().unwrap());
        let tags: Vec<u64> = got.iter().map(|u| u.tag).collect();
        assert_eq!(tags, vec![100, 101, 102, 103, 104]);
        for u in &got {
            assert!(is_self_contained_idr(&u.data));
            let info = sps_info(&u.data).unwrap();
            assert_eq!(info.profile_idc, 100);
            assert_eq!(info.chroma_format_idc, 1);
            assert!(
                !split_nal_units(&u.data)
                    .iter()
                    .any(|n| matches!(nal_type(n), nal::AUD | nal::SEI))
            );
        }
    }
}
