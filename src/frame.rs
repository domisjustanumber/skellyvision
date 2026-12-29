//! Frames, video modes, the per-stream send queue and the per-source statistics.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How the start-of-exposure timestamp of a frame was made. The value is the value of
/// `ChunkBridgeTimestampSource` (spec section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[repr(u32)]
pub enum TimestampSource {
    /// Recovered from the camera clock (UVC PTS and SCR).
    Recovered = 0,
    /// First-packet host time minus a per-model latency.
    Fallback = 1,
    /// Auto exposure: the exposure in the chunk is the last commanded value.
    AutoExposure = 2,
    /// CSI camera: the frame-start time of the capture interface, minus the exposure and the
    /// per-model delay (spec `phase2-csi.md`, section 5).
    CsiFrameStart = 3,
}

/// The state of the camera of a source, as `BridgeCameraStatus` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CameraStatus {
    Absent = 0,
    Ready = 1,
    Streaming = 2,
    /// A different camera model is on the port. It stays an error until restart.
    WrongModel = 3,
    Error = 4,
    /// The bridge cannot use the config of the camera. It stays until a restart.
    ConfigError = 5,
}

/// What the bytes of a [`Frame`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub enum PayloadKind {
    /// A JPEG frame, exactly as a UVC camera sent it.
    #[default]
    Jpeg,
    /// One H.264 access unit in Annex B form: SPS, PPS and one IDR picture (spec
    /// `phase2-csi.md`, section 4).
    H264,
}

impl PayloadKind {
    /// The file extension of a saved frame.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::H264 => "h264",
        }
    }
}

/// One frame from a camera, with its timing.
#[derive(Debug, Clone)]
pub struct Frame {
    /// The capture sequence number of the camera. It starts at 0 for each acquisition.
    pub sequence: u64,
    /// What [`Frame::data`] is.
    pub kind: PayloadKind,
    /// The JPEG bytes exactly as the camera sent them, or the H.264 access unit of the encoder.
    pub data: Vec<u8>,
    /// Start of exposure, in CLOCK_MONOTONIC nanoseconds.
    pub timestamp_ns: u64,
    pub timestamp_source: TimestampSource,
    /// The exposure, in microseconds. Under auto exposure, the last commanded value.
    pub exposure_us: f64,
    pub gain: f64,
    /// When the bridge got the frame from the driver, in CLOCK_MONOTONIC nanoseconds.
    pub arrival_ns: u64,
    /// The raw UVC PTS and SCR of the frame, for the debug chunk.
    pub uvc_debug: Option<UvcDebug>,
}

/// The raw UVC timing fields of one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UvcDebug {
    pub pts: u32,
    pub scr_stc: u32,
    pub scr_sof: u16,
}

/// One frame size that a camera advertises, with its frame rates.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VideoMode {
    pub width: u32,
    pub height: u32,
    /// The frame rates for this size, highest first.
    pub fps: Vec<f64>,
}

/// Finds the frame rate of `modes` for `width` x `height` that is nearest to `fps`.
pub fn nearest_rate(modes: &[VideoMode], width: u32, height: u32, fps: f64) -> Option<f64> {
    let m = modes
        .iter()
        .find(|m| m.width == width && m.height == height)?;
    m.fps
        .iter()
        .copied()
        .min_by(|a, b| (a - fps).abs().total_cmp(&(b - fps).abs()))
}

/// Whether `modes` contains this exact combination. Rates compare with a small tolerance.
pub fn mode_is_valid(modes: &[VideoMode], width: u32, height: u32, fps: f64) -> bool {
    modes.iter().any(|m| {
        m.width == width && m.height == height && m.fps.iter().any(|r| (r - fps).abs() < 0.01)
    })
}

/// The send queue of one stream channel: at most `capacity` frames. When it is full, the oldest
/// frame is dropped and counted (spec section 9).
pub struct FrameQueue {
    inner: Mutex<QueueInner>,
    ready: Condvar,
    capacity: usize,
}

struct QueueInner {
    frames: VecDeque<Frame>,
    closed: bool,
}

impl FrameQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                frames: VecDeque::new(),
                closed: false,
            }),
            ready: Condvar::new(),
            capacity: capacity.max(1),
        }
    }

    /// Adds a frame. Returns the frame that was dropped to make room, if one was.
    pub fn push(&self, frame: Frame) -> Option<Frame> {
        let mut q = self.inner.lock().unwrap();
        let dropped = if q.frames.len() >= self.capacity {
            q.frames.pop_front()
        } else {
            None
        };
        q.frames.push_back(frame);
        drop(q);
        self.ready.notify_one();
        dropped
    }

    /// Takes the oldest frame. Waits at most `timeout`. Returns `None` on timeout or when the
    /// queue is closed.
    pub fn pop(&self, timeout: Duration) -> Option<Frame> {
        let mut q = self.inner.lock().unwrap();
        if q.frames.is_empty() && !q.closed {
            q = self.ready.wait_timeout(q, timeout).unwrap().0;
        }
        q.frames.pop_front()
    }

    /// Removes each queued frame. Used when acquisition stops.
    pub fn clear(&self) -> usize {
        let mut q = self.inner.lock().unwrap();
        let n = q.frames.len();
        q.frames.clear();
        n
    }

    pub fn close(&self) {
        self.inner.lock().unwrap().closed = true;
        self.ready.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap().closed
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The statistics of one source (spec section 7, bridge statistics).
#[derive(Debug, Default)]
pub struct SourceStats {
    pub frames_captured: AtomicU64,
    /// Frames lost between the camera and the bridge. Only the log has this count.
    pub frames_skipped: AtomicU64,
    pub frames_sent: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub timestamp_fallbacks: AtomicU64,
    /// Measured bitrate of the stream on the wire, in bits per second.
    pub bitrate_bps: AtomicU64,
    pub packets_sent: AtomicU64,
    pub packets_resent: AtomicU64,
    pub resend_unavailable: AtomicU64,
    /// The sum and the maximum of the bridge latency (frame arrival to last packet sent), ns.
    pub latency_sum_ns: AtomicU64,
    pub latency_max_ns: AtomicU64,
    /// The pacing rate in force, in bytes per second.
    pub pacing_rate_bps: AtomicU64,
}

impl SourceStats {
    pub fn add_latency(&self, ns: u64) {
        self.latency_sum_ns.fetch_add(ns, Ordering::Relaxed);
        self.latency_max_ns.fetch_max(ns, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> StatsSnapshot {
        let sent = self.frames_sent.load(Ordering::Relaxed);
        let sum = self.latency_sum_ns.load(Ordering::Relaxed);
        StatsSnapshot {
            frames_captured: self.frames_captured.load(Ordering::Relaxed),
            frames_skipped: self.frames_skipped.load(Ordering::Relaxed),
            frames_sent: sent,
            frames_dropped: self.frames_dropped.load(Ordering::Relaxed),
            timestamp_fallbacks: self.timestamp_fallbacks.load(Ordering::Relaxed),
            bitrate_bps: self.bitrate_bps.load(Ordering::Relaxed),
            packets_sent: self.packets_sent.load(Ordering::Relaxed),
            packets_resent: self.packets_resent.load(Ordering::Relaxed),
            resend_unavailable: self.resend_unavailable.load(Ordering::Relaxed),
            latency_mean_us: if sent > 0 {
                sum as f64 / sent as f64 / 1000.0
            } else {
                0.0
            },
            latency_max_us: self.latency_max_ns.load(Ordering::Relaxed) as f64 / 1000.0,
            pacing_rate_mbps: self.pacing_rate_bps.load(Ordering::Relaxed) as f64 * 8.0 / 1e6,
        }
    }
}

/// A copy of [`SourceStats`] for the log.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StatsSnapshot {
    pub frames_captured: u64,
    pub frames_skipped: u64,
    pub frames_sent: u64,
    pub frames_dropped: u64,
    pub timestamp_fallbacks: u64,
    pub bitrate_bps: u64,
    pub packets_sent: u64,
    pub packets_resent: u64,
    pub resend_unavailable: u64,
    pub latency_mean_us: f64,
    pub latency_max_us: f64,
    pub pacing_rate_mbps: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u64) -> Frame {
        Frame {
            sequence: seq,
            kind: PayloadKind::Jpeg,
            data: vec![],
            timestamp_ns: 0,
            timestamp_source: TimestampSource::Recovered,
            exposure_us: 0.0,
            gain: 0.0,
            arrival_ns: 0,
            uvc_debug: None,
        }
    }

    #[test]
    fn a_full_queue_drops_the_oldest() {
        let q = FrameQueue::new(2);
        assert!(q.push(frame(1)).is_none());
        assert!(q.push(frame(2)).is_none());
        assert_eq!(q.push(frame(3)).unwrap().sequence, 1);
        assert_eq!(q.pop(Duration::ZERO).unwrap().sequence, 2);
        assert_eq!(q.pop(Duration::ZERO).unwrap().sequence, 3);
        assert!(q.pop(Duration::from_millis(1)).is_none());
    }

    #[test]
    fn modes_validate_and_round() {
        let modes = vec![
            VideoMode {
                width: 1920,
                height: 1080,
                fps: vec![120.0, 60.0, 30.0],
            },
            VideoMode {
                width: 1280,
                height: 720,
                fps: vec![120.0, 60.0],
            },
        ];
        assert!(mode_is_valid(&modes, 1280, 720, 60.0));
        assert!(!mode_is_valid(&modes, 1280, 720, 30.0));
        assert_eq!(nearest_rate(&modes, 1920, 1080, 50.0), Some(60.0));
        assert_eq!(nearest_rate(&modes, 640, 480, 50.0), None);
    }
}
