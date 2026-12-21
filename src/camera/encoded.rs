//! Sources that send raw frames, and the camera that encodes them (spec `phase2-csi.md`,
//! section 3).
//!
//! A [`RawCamera`] gives one NV12 picture for each frame: 8-bit luma and flat chroma. An
//! [`EncodedCamera`] gives each picture to an [`Encoder`], and gives the runner one H.264
//! [`Frame`] for each access unit, with the timing of its picture. To the rest of the bridge it
//! is a [`Camera`] like a UVC camera.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{Context, Result};

use super::{Camera, CameraInfo, Controls, StartParams};
use crate::clock::monotonic_ns;
use crate::encode::{EncodeParams, Encoder, Nv12Layout, Picture, PictureData};
use crate::frame::{Frame, PayloadKind, TimestampSource};

/// The facts of one raw picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawFrame {
    /// The capture sequence number. It starts at 0 for each acquisition.
    pub sequence: u64,
    /// Start of exposure, in CLOCK_MONOTONIC nanoseconds.
    pub timestamp_ns: u64,
    pub timestamp_source: TimestampSource,
    pub exposure_us: f64,
    pub gain: f64,
    /// When the bridge got the picture from the driver, in CLOCK_MONOTONIC nanoseconds.
    pub arrival_ns: u64,
}

/// A source of raw NV12 pictures.
pub trait RawCamera: Send {
    /// The facts of the source. `payload` is [`PayloadKind::H264`] for the camera that wraps it.
    fn info(&self) -> &CameraInfo;
    /// Starts streaming. Returns the layout of its pictures.
    fn start(&mut self, params: &StartParams) -> Result<Nv12Layout>;
    fn stop(&mut self);
    fn apply(&mut self, controls: &Controls) -> Result<()>;
    /// Waits at most `timeout` for the next picture. When one comes, calls `f` with its facts
    /// and pixels, then gives the buffer back to the driver. Returns whether a picture came. An
    /// error means that the camera is gone.
    fn next_picture(
        &mut self,
        timeout: Duration,
        f: &mut dyn FnMut(RawFrame, PictureData<'_>) -> Result<()>,
    ) -> Result<bool>;
}

/// A raw source and its encoder, as one camera.
pub struct EncodedCamera {
    raw: Box<dyn RawCamera>,
    encoder: Box<dyn Encoder>,
    info: CameraInfo,
    /// The facts of the pictures that have no access unit yet, oldest first.
    pending: VecDeque<RawFrame>,
    ready: VecDeque<Frame>,
}

impl EncodedCamera {
    pub fn new(raw: Box<dyn RawCamera>, encoder: Box<dyn Encoder>) -> Self {
        let mut info = raw.info().clone();
        info.payload = PayloadKind::H264;
        Self {
            raw,
            encoder,
            info,
            pending: VecDeque::new(),
            ready: VecDeque::new(),
        }
    }

    /// The name of the encoder, for logs.
    pub fn encoder_name(&self) -> &'static str {
        self.encoder.name()
    }

    fn take_units(&mut self, units: Vec<crate::encode::Encoded>) {
        for u in units {
            // The encoders give the units in picture order, so the facts of the unit are the
            // oldest pending facts with its tag.
            while let Some(meta) = self.pending.pop_front() {
                if meta.sequence == u.tag {
                    self.ready.push_back(Frame {
                        sequence: meta.sequence,
                        kind: PayloadKind::H264,
                        data: u.data,
                        timestamp_ns: meta.timestamp_ns,
                        timestamp_source: meta.timestamp_source,
                        exposure_us: meta.exposure_us,
                        gain: meta.gain,
                        arrival_ns: meta.arrival_ns,
                        uvc_debug: None,
                    });
                    break;
                }
                log::warn!("the encoder gave no unit for frame {}", meta.sequence);
            }
        }
    }
}

impl Camera for EncodedCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, params: &StartParams) -> Result<()> {
        self.pending.clear();
        self.ready.clear();
        let layout = self.raw.start(params)?;
        let enc = EncodeParams {
            layout,
            fps: params.fps,
            settings: params.encoder.clamped(),
        };
        if let Err(e) = self.encoder.start(&enc) {
            self.raw.stop();
            return Err(e).with_context(|| format!("start the {} encoder", self.encoder.name()));
        }
        Ok(())
    }

    fn stop(&mut self) {
        self.raw.stop();
        self.encoder.stop();
        self.pending.clear();
        self.ready.clear();
    }

    fn apply(&mut self, controls: &Controls) -> Result<()> {
        self.raw.apply(controls)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        if let Some(f) = self.ready.pop_front() {
            return Ok(Some(f));
        }
        let encoder = &mut self.encoder;
        let pending = &mut self.pending;
        let mut units = Vec::new();
        self.raw.next_picture(timeout, &mut |meta, data| {
            pending.push_back(meta);
            units.extend(encoder.encode(Picture {
                tag: meta.sequence,
                data,
            })?);
            Ok(())
        })?;
        self.take_units(units);
        Ok(self.ready.pop_front())
    }
}

/// The time now, for a source that stamps a picture when it gets it.
pub fn arrival_now() -> u64 {
    monotonic_ns()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{Encoded, EncoderSettings};
    use crate::frame::VideoMode;

    /// A source that gives blank pictures with no wait.
    struct Blank {
        info: CameraInfo,
        layout: Nv12Layout,
        seq: u64,
    }

    impl RawCamera for Blank {
        fn info(&self) -> &CameraInfo {
            &self.info
        }
        fn start(&mut self, _: &StartParams) -> Result<Nv12Layout> {
            self.seq = 0;
            Ok(self.layout)
        }
        fn stop(&mut self) {}
        fn apply(&mut self, _: &Controls) -> Result<()> {
            Ok(())
        }
        fn next_picture(
            &mut self,
            _: Duration,
            f: &mut dyn FnMut(RawFrame, PictureData<'_>) -> Result<()>,
        ) -> Result<bool> {
            let pic = self.layout.blank();
            f(
                RawFrame {
                    sequence: self.seq,
                    timestamp_ns: 1000 * self.seq,
                    timestamp_source: TimestampSource::CsiFrameStart,
                    exposure_us: 500.0,
                    gain: 1.0,
                    arrival_ns: 0,
                },
                PictureData::Cpu(&pic),
            )?;
            self.seq += 1;
            Ok(true)
        }
    }

    /// An encoder that gives the unit of each picture one picture late, as x264 does.
    struct Late {
        held: Option<u64>,
    }

    impl Encoder for Late {
        fn name(&self) -> &'static str {
            "late"
        }
        fn start(&mut self, _: &EncodeParams) -> Result<()> {
            Ok(())
        }
        fn encode(&mut self, p: Picture<'_>) -> Result<Vec<Encoded>> {
            let out = self.held.replace(p.tag).map(|t| Encoded {
                tag: t,
                data: vec![t as u8],
            });
            Ok(out.into_iter().collect())
        }
        fn flush(&mut self) -> Result<Vec<Encoded>> {
            Ok(Vec::new())
        }
        fn stop(&mut self) {}
    }

    #[test]
    fn units_keep_the_timing_of_their_picture() {
        let raw = Blank {
            info: CameraInfo {
                model: "blank".into(),
                modes: vec![VideoMode {
                    width: 16,
                    height: 16,
                    fps: vec![30.0],
                }],
                ..Default::default()
            },
            layout: Nv12Layout::new(16, 16, 0),
            seq: 0,
        };
        let mut cam = EncodedCamera::new(Box::new(raw), Box::new(Late { held: None }));
        assert_eq!(cam.info().payload, PayloadKind::H264);
        cam.start(&StartParams {
            width: 16,
            height: 16,
            fps: 30.0,
            controls: Controls {
                exposure_us: 500.0,
                gain: 1.0,
                exposure_auto: false,
            },
            encoder: EncoderSettings::default(),
        })
        .unwrap();
        assert!(cam.next_frame(Duration::ZERO).unwrap().is_none());
        for want in 0..3u64 {
            let f = cam.next_frame(Duration::ZERO).unwrap().unwrap();
            assert_eq!(f.sequence, want);
            assert_eq!(f.data, vec![want as u8]);
            assert_eq!(f.timestamp_ns, 1000 * want);
            assert_eq!(f.kind, PayloadKind::H264);
            assert_eq!(f.timestamp_source, TimestampSource::CsiFrameStart);
        }
    }
}
