//! Cameras: the [`Camera`] trait, and one runner thread for each source that starts, stops and
//! reopens its camera and feeds the send queue (spec section 9).

pub mod replay;
pub mod usb;
pub mod uvc_clock;
pub mod uvc_meta;
#[cfg(all(target_os = "linux", feature = "v4l2"))]
pub mod v4l2;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::frame::{Frame, FrameQueue, SourceStats, TimestampSource, VideoMode};
use crate::gev::regs::CameraStatus;

/// What the bridge knows about a camera when it opens it.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraInfo {
    /// The USB product string or the V4L2 card name.
    pub model: String,
    pub serial: String,
    pub modes: Vec<VideoMode>,
    /// Exposure in microseconds.
    pub exposure_range: (f64, f64),
    pub gain_range: (f64, f64),
    pub usb_port: Option<String>,
    pub device: Option<PathBuf>,
}

/// Exposure and gain as GenICam sets them.
#[derive(Debug, Clone, PartialEq)]
pub struct Controls {
    pub exposure_us: f64,
    pub gain: f64,
    pub exposure_auto: bool,
}

/// The mode to start in.
#[derive(Debug, Clone, PartialEq)]
pub struct StartParams {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub controls: Controls,
}

/// One camera.
pub trait Camera: Send {
    fn info(&self) -> &CameraInfo;
    /// Starts streaming MJPEG in this mode. The sequence numbers of the frames start at 0.
    fn start(&mut self, params: &StartParams) -> Result<()>;
    fn stop(&mut self);
    fn apply(&mut self, controls: &Controls) -> Result<()>;
    /// The next frame. `Ok(None)` on a timeout. An error means that the camera is gone.
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>>;
}

/// Opens the camera of a source again, for hot-plug.
pub type Opener = Box<dyn Fn() -> Result<Box<dyn Camera>> + Send>;

#[derive(Debug, Clone)]
pub enum SourceCmd {
    Start(StartParams),
    Stop,
    Apply(Controls),
    Quit,
}

/// The handle of a runner thread.
pub struct SourceRunner {
    pub tx: Sender<SourceCmd>,
    pub handle: Option<JoinHandle<()>>,
}

impl SourceRunner {
    pub fn send(&self, cmd: SourceCmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn quit(&mut self) {
        self.send(SourceCmd::Quit);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// What a runner needs.
pub struct RunnerParts {
    pub index: usize,
    pub camera: Option<Box<dyn Camera>>,
    pub opener: Opener,
    pub expected_model: String,
    pub queue: Arc<FrameQueue>,
    pub stats: Arc<SourceStats>,
    pub status: Arc<AtomicU32>,
}

/// Starts the runner thread of one source.
pub fn spawn_runner(parts: RunnerParts) -> SourceRunner {
    let (tx, rx) = channel();
    let name = format!("source-{}", parts.index);
    let handle = std::thread::Builder::new()
        .name(name)
        .spawn(move || run(parts, rx))
        .expect("spawn the source thread");
    SourceRunner {
        tx,
        handle: Some(handle),
    }
}

fn set_status(s: &AtomicU32, v: CameraStatus) {
    s.store(v as u32, Ordering::Relaxed);
}

fn run(p: RunnerParts, rx: Receiver<SourceCmd>) {
    let RunnerParts {
        index,
        mut camera,
        opener,
        expected_model,
        queue,
        stats,
        status,
    } = p;
    let mut wanted: Option<StartParams> = None;
    let mut streaming = false;
    let mut last_try = Instant::now();
    set_status(
        &status,
        if camera.is_some() {
            CameraStatus::Ready
        } else {
            CameraStatus::Absent
        },
    );
    loop {
        // Commands. Wait for one only when there is nothing to read from a camera.
        let cmd = if streaming && camera.is_some() {
            rx.try_recv().ok()
        } else {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(SourceCmd::Quit),
            }
        };
        match cmd {
            Some(SourceCmd::Quit) => {
                if let Some(c) = camera.as_mut() {
                    c.stop();
                }
                return;
            }
            Some(SourceCmd::Start(params)) => {
                wanted = Some(params);
                streaming = false;
            }
            Some(SourceCmd::Stop) => {
                wanted = None;
                if streaming {
                    if let Some(c) = camera.as_mut() {
                        c.stop();
                    }
                }
                streaming = false;
                if camera.is_some() {
                    set_status(&status, CameraStatus::Ready);
                }
            }
            Some(SourceCmd::Apply(ctrl)) => {
                if let Some(w) = wanted.as_mut() {
                    w.controls = ctrl.clone();
                }
                if let Some(c) = camera.as_mut() {
                    if let Err(e) = c.apply(&ctrl) {
                        log::warn!("source {index}: set exposure and gain failed: {e:#}");
                    }
                }
            }
            None => {}
        }

        // Hot-plug: reopen a missing camera once a second.
        if camera.is_none() && last_try.elapsed() >= Duration::from_secs(1) {
            last_try = Instant::now();
            match opener() {
                Ok(c) if c.info().model == expected_model => {
                    log::info!("source {index}: camera {} is back", c.info().model);
                    set_status(&status, CameraStatus::Ready);
                    camera = Some(c);
                }
                Ok(c) => {
                    log::error!(
                        "source {index}: found camera {:?}, expected {:?}. Restart the bridge to use it.",
                        c.info().model,
                        expected_model
                    );
                    set_status(&status, CameraStatus::WrongModel);
                }
                Err(_) => {}
            }
        }

        let Some(cam) = camera.as_mut() else {
            continue;
        };
        if let (Some(params), false) = (&wanted, streaming) {
            match cam.start(params) {
                Ok(()) => {
                    streaming = true;
                    set_status(&status, CameraStatus::Streaming);
                    log::info!(
                        "source {index}: streaming {}x{} at {} fps",
                        params.width,
                        params.height,
                        params.fps
                    );
                }
                Err(e) => {
                    log::error!("source {index}: start failed: {e:#}");
                    set_status(&status, CameraStatus::Error);
                    wanted = None;
                }
            }
        }
        if !streaming {
            continue;
        }
        match cam.next_frame(Duration::from_millis(50)) {
            Ok(Some(mut f)) => {
                stats.frames_captured.fetch_add(1, Ordering::Relaxed);
                if f.timestamp_source == TimestampSource::Fallback {
                    stats.timestamp_fallbacks.fetch_add(1, Ordering::Relaxed);
                }
                if wanted.as_ref().is_some_and(|w| w.controls.exposure_auto) {
                    f.timestamp_source = TimestampSource::AutoExposure;
                }
                if queue.push(f).is_some() {
                    stats.frames_dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(None) => {}
            Err(e) => {
                log::error!("source {index}: camera lost: {e:#}");
                camera = None;
                streaming = false;
                set_status(&status, CameraStatus::Absent);
                last_try = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::replay::ReplayCamera;
    use crate::camera::replay::tests::fake_jpeg;

    #[test]
    fn runner_feeds_the_queue_and_drops_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..3 {
            std::fs::write(
                dir.path().join(format!("{i:03}.jpg")),
                fake_jpeg(64, 48, 200),
            )
            .unwrap();
        }
        let cam = ReplayCamera::open(dir.path(), &[200.0]).unwrap();
        let model = cam.info().model.clone();
        let queue = Arc::new(FrameQueue::new(2));
        let stats = Arc::new(SourceStats::default());
        let status = Arc::new(AtomicU32::new(0));
        let mut r = spawn_runner(RunnerParts {
            index: 0,
            camera: Some(Box::new(cam)),
            opener: Box::new(|| anyhow::bail!("no camera")),
            expected_model: model,
            queue: queue.clone(),
            stats: stats.clone(),
            status: status.clone(),
        });
        r.send(SourceCmd::Start(StartParams {
            width: 64,
            height: 48,
            fps: 200.0,
            controls: Controls {
                exposure_us: 500.0,
                gain: 1.0,
                exposure_auto: false,
            },
        }));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            status.load(Ordering::Relaxed),
            CameraStatus::Streaming as u32
        );
        let captured = stats.frames_captured.load(Ordering::Relaxed);
        assert!(captured >= 10, "captured {captured}");
        // Nobody takes from the queue, so all but 2 are dropped.
        assert_eq!(stats.frames_dropped.load(Ordering::Relaxed), captured - 2);
        let f = queue.pop(Duration::from_millis(10)).unwrap();
        assert_eq!(f.exposure_us, 500.0);
        r.send(SourceCmd::Stop);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(status.load(Ordering::Relaxed), CameraStatus::Ready as u32);
        r.quit();
    }
}
