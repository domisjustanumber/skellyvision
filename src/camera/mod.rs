//! Cameras: the [`Camera`] trait, the [`Backend`] trait of each capture module, and one runner
//! thread for each source that starts, stops and reopens its camera and feeds the send queue
//! (spec section 9).
//!
//! Each capture module is built only on its own platform:
//!
//! | Module      | Platform | Capture                                      |
//! |-------------|----------|----------------------------------------------|
//! | [`linux`]   | Linux    | V4L2, with the UVC metadata node             |
//! | [`windows`] | Windows  | Media Foundation, with the source reader     |
//! | [`replay`]  | all      | A folder of JPEG files, for tests            |
//! | [`y8_replay`] | all    | A folder of 8-bit PGM files, encoded to H.264, for tests |
//! | [`linux::csi`] | Linux, feature `rockchip` | CSI cameras through VICAP, encoded to H.264 |
//!
//! The raw sources ([`y8_replay`], [`linux::csi`]) give NV12 pictures, and
//! [`encoded::EncodedCamera`] turns them into H.264 frames (spec `phase2-csi.md`).
//!
//! The rest of the bridge sees only [`Backend`] and [`Camera`]. A new module (for example macOS
//! AVFoundation) adds one folder and one line in [`native_backend`].

pub mod encoded;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod replay;
pub mod skips;
pub mod uvc_clock;
#[cfg(any(windows, test))]
pub mod windows;
pub mod y8_replay;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::config::{CameraConfig, CameraSource};
use crate::encode::{EncoderKind, EncoderSettings, new_encoder};
use crate::frame::{Frame, FrameQueue, PayloadKind, SourceStats, TimestampSource, VideoMode};
use crate::gev::regs::CameraStatus;
use skips::{SkipCounter, SkipLog};

/// What the bridge knows about a camera when it opens it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraInfo {
    /// The USB product string, the V4L2 card name or the Windows friendly name.
    pub model: String,
    pub serial: String,
    pub modes: Vec<VideoMode>,
    /// Exposure in microseconds.
    pub exposure_range: (f64, f64),
    /// The exposure values that the camera can set, in microseconds, lowest first. Empty when
    /// any value in the range is good (to the step of the driver).
    pub exposure_steps_us: Vec<f64>,
    pub gain_range: (f64, f64),
    pub usb_port: Option<String>,
    pub device: Option<PathBuf>,
    /// The Windows camera ID (spec section 9), if the camera has one.
    pub camera_id: Option<String>,
    /// What the frames of the camera are: JPEG from a UVC camera, or H.264 from an encoder.
    pub payload: PayloadKind,
}

impl CameraInfo {
    /// `us` moved to the nearest exposure that the camera can set.
    pub fn snap_exposure(&self, us: f64) -> f64 {
        snap_to_steps(&self.exposure_steps_us, us)
    }
}

/// `v` moved to the nearest value of `steps`, or `v` when `steps` is empty.
pub fn snap_to_steps(steps: &[f64], v: f64) -> f64 {
    steps
        .iter()
        .copied()
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or(v)
}

/// The capture module of one platform.
pub trait Backend: Sync {
    /// A short name for logs, for example "v4l2".
    fn name(&self) -> &'static str;
    /// The cameras that the module can open, as `cameras` prints them.
    fn list(&self) -> Result<Vec<serde_json::Value>>;
    /// Opens the camera of a config entry. The entry is not a replay entry.
    fn open(&self, cfg: &CameraConfig) -> Result<Box<dyn Camera>>;
}

/// The capture module of this platform, if this build has one.
pub fn native_backend() -> Option<&'static dyn Backend> {
    #[cfg(all(target_os = "linux", feature = "v4l2"))]
    {
        return Some(&linux::LinuxBackend);
    }
    #[cfg(windows)]
    {
        return Some(&windows::WindowsBackend);
    }
    #[allow(unreachable_code)]
    None
}

/// Opens the camera of one config entry: a replay folder, or a real camera through the
/// capture module of this platform.
pub fn open_camera(cfg: &CameraConfig) -> Result<Box<dyn Camera>> {
    match cfg.source()? {
        CameraSource::Replay(dir) => Ok(Box::new(replay::ReplayCamera::open(
            &dir,
            cfg.replay_rates.as_deref().unwrap_or(&[]),
        )?)),
        CameraSource::Y8Replay(dir) => {
            let raw = y8_replay::Y8Replay::open(&dir, cfg.replay_rates.as_deref().unwrap_or(&[]))?;
            Ok(Box::new(encoded::EncodedCamera::new(
                Box::new(raw),
                new_encoder(encoder_kind(cfg)?)?,
            )))
        }
        CameraSource::Csi { video, subdev } => {
            #[cfg(all(target_os = "linux", feature = "rockchip"))]
            {
                let raw = linux::csi::CsiCamera::open(&video, subdev.as_deref(), cfg)?;
                return Ok(Box::new(encoded::EncodedCamera::new(
                    Box::new(raw),
                    new_encoder(encoder_kind(cfg)?)?,
                )));
            }
            #[allow(unreachable_code)]
            {
                let _ = (video, subdev);
                bail!("this build has no CSI capture: build with the feature `rockchip` on Linux")
            }
        }
        _ => match native_backend() {
            Some(b) => b.open(cfg),
            None => bail!("this build has no camera capture module, only replay"),
        },
    }
}

/// The encoder of a config entry: the one it names, else the one of this build.
fn encoder_kind(cfg: &CameraConfig) -> Result<EncoderKind> {
    match cfg.encoder.or_else(EncoderKind::default_for_build) {
        Some(k) => Ok(k),
        None => bail!(
            "camera on channel {}: this build has no H.264 encoder (features `rockchip` or `test-x264`)",
            cfg.channel
        ),
    }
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
    /// The encoder settings. Only a source that encodes uses them.
    pub encoder: EncoderSettings,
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
    /// Whether the camera is still there. The runner asks each second while the camera does not
    /// stream. A capture module that cannot tell says `true`.
    fn is_present(&self) -> bool {
        true
    }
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
    /// The model from the start of the bridge. `None`: no camera was there at the start, so the
    /// XML does not have its modes.
    pub expected_model: Option<String>,
    /// The runner sets this when a camera appears that was not there at the start. The bridge
    /// must then start again to use it.
    pub appeared: Arc<AtomicBool>,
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

/// How long a streaming camera can give no frame before the bridge opens it again: 10 frames, and
/// 2 s or more.
fn stall_limit(p: &StartParams) -> Duration {
    let frame_s = (1.0 / p.fps.max(0.1)).max(p.controls.exposure_us * 1e-6);
    Duration::from_secs_f64((10.0 * frame_s).clamp(2.0, 100.0))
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
        appeared,
        queue,
        stats,
        status,
    } = p;
    let mut wanted: Option<StartParams> = None;
    let mut streaming = false;
    let mut last_try = Instant::now();
    let mut last_frame = Instant::now();
    let mut start_error = String::new();
    let mut skips = SkipCounter::default();
    let mut skip_log = SkipLog::default();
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
        if camera.is_none()
            && !appeared.load(Ordering::Relaxed)
            && last_try.elapsed() >= Duration::from_secs(1)
        {
            last_try = Instant::now();
            match opener() {
                Ok(c) if expected_model.is_none() => {
                    log::info!(
                        "source {index}: camera {} appeared. The bridge starts again to use it when no receiver has control",
                        c.info().model
                    );
                    appeared.store(true, Ordering::Relaxed);
                }
                Ok(c) if expected_model.as_ref() == Some(&c.info().model) => {
                    log::info!("source {index}: camera {} is back", c.info().model);
                    set_status(&status, CameraStatus::Ready);
                    camera = Some(c);
                }
                Ok(c) => {
                    log::error!(
                        "source {index}: found camera {:?}, expected {:?}. Restart the bridge to use it.",
                        c.info().model,
                        expected_model.as_deref().unwrap_or_default()
                    );
                    set_status(&status, CameraStatus::WrongModel);
                }
                Err(_) => set_status(&status, CameraStatus::Absent),
            }
        }

        // A camera that does not stream gives no error when it is unplugged, so ask.
        if !streaming && wanted.is_none() && last_try.elapsed() >= Duration::from_secs(1) {
            if let Some(c) = &camera {
                last_try = Instant::now();
                if !c.is_present() {
                    log::error!("source {index}: camera {} is gone", c.info().model);
                    camera = None;
                    set_status(&status, CameraStatus::Absent);
                }
            }
        }

        let Some(cam) = camera.as_mut() else {
            continue;
        };
        if let (Some(params), false) = (&wanted, streaming) {
            match cam.start(params) {
                Ok(()) => {
                    streaming = true;
                    last_frame = Instant::now();
                    skips = SkipCounter::default();
                    start_error.clear();
                    set_status(&status, CameraStatus::Streaming);
                    log::info!(
                        "source {index}: streaming {}x{} at {} fps",
                        params.width,
                        params.height,
                        params.fps
                    );
                }
                Err(e) => {
                    // The USB bus can be busy for a short time. Open the camera again and retry.
                    let e = format!("{e:#}");
                    if e != start_error {
                        log::error!("source {index}: start failed, trying again each second: {e}");
                        start_error = e;
                    }
                    set_status(&status, CameraStatus::Error);
                    camera = None;
                    last_try = Instant::now();
                    continue;
                }
            }
        }
        if !streaming {
            continue;
        }
        match cam.next_frame(Duration::from_millis(50)) {
            Ok(Some(mut f)) => {
                last_frame = Instant::now();
                stats.frames_captured.fetch_add(1, Ordering::Relaxed);
                let skipped = skips.add(f.sequence);
                stats.frames_skipped.fetch_add(skipped, Ordering::Relaxed);
                if let Some((n, of)) = skip_log.add(skipped, last_frame) {
                    let i = cam.info();
                    log::warn!(
                        "source {index}: {:?} on port {} skipped {n} of the last {of} frames. \
                         A bad USB cable, hub or adapter can cause this, or a busy computer",
                        i.model,
                        i.usb_port.as_deref().unwrap_or("unknown")
                    );
                }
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
            Ok(None) => {
                let limit = wanted.as_ref().map(stall_limit).unwrap_or_default();
                if last_frame.elapsed() > limit {
                    log::error!("source {index}: no frame for {limit:?}: opening the camera again");
                    cam.stop();
                    camera = None;
                    streaming = false;
                    set_status(&status, CameraStatus::Absent);
                    last_try = Instant::now();
                }
            }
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
            expected_model: Some(model),
            appeared: Arc::default(),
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
            encoder: EncoderSettings::default(),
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

    /// A camera that fails its first start, or gives no frame after its start.
    struct BadCamera {
        info: CameraInfo,
        fail_start: bool,
    }

    impl Camera for BadCamera {
        fn info(&self) -> &CameraInfo {
            &self.info
        }
        fn start(&mut self, _: &StartParams) -> Result<()> {
            if self.fail_start {
                bail!("no space left on device");
            }
            Ok(())
        }
        fn stop(&mut self) {}
        fn apply(&mut self, _: &Controls) -> Result<()> {
            Ok(())
        }
        fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
            std::thread::sleep(timeout);
            Ok(None)
        }
    }

    #[test]
    fn runner_opens_a_camera_again_when_its_start_fails_or_its_frames_stop() {
        std::thread::scope(|s| {
            for fail_start in [true, false] {
                s.spawn(move || {
                    let dir = tempfile::tempdir().unwrap();
                    std::fs::write(dir.path().join("0.jpg"), fake_jpeg(64, 48, 200)).unwrap();
                    let path = dir.path().to_path_buf();
                    let good = ReplayCamera::open(&path, &[100.0]).unwrap();
                    let info = good.info().clone();
                    let queue = Arc::new(FrameQueue::new(2));
                    let mut r = spawn_runner(RunnerParts {
                        index: 0,
                        camera: Some(Box::new(BadCamera {
                            info: info.clone(),
                            fail_start,
                        })),
                        opener: Box::new(move || {
                            Ok(Box::new(ReplayCamera::open(&path, &[100.0])?))
                        }),
                        expected_model: Some(info.model),
                        appeared: Arc::default(),
                        queue: queue.clone(),
                        stats: Arc::new(SourceStats::default()),
                        status: Arc::new(AtomicU32::new(0)),
                    });
                    r.send(SourceCmd::Start(StartParams {
                        width: 64,
                        height: 48,
                        fps: 100.0,
                        controls: Controls {
                            exposure_us: 500.0,
                            gain: 1.0,
                            exposure_auto: false,
                        },
                        encoder: EncoderSettings::default(),
                    }));
                    assert!(
                        queue.pop(Duration::from_secs(6)).is_some(),
                        "fail_start {fail_start}"
                    );
                    r.quit();
                });
            }
        });
    }

    /// A camera on a plug: it is there while `plugged` is set.
    struct PluggedCamera {
        info: CameraInfo,
        plugged: Arc<AtomicBool>,
    }

    impl Camera for PluggedCamera {
        fn info(&self) -> &CameraInfo {
            &self.info
        }
        fn start(&mut self, _: &StartParams) -> Result<()> {
            if !self.plugged.load(Ordering::Relaxed) {
                bail!("no such device");
            }
            Ok(())
        }
        fn stop(&mut self) {}
        fn apply(&mut self, _: &Controls) -> Result<()> {
            Ok(())
        }
        fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
            std::thread::sleep(timeout);
            Ok(None)
        }
        fn is_present(&self) -> bool {
            self.plugged.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn runner_reports_a_camera_that_goes_while_it_does_not_stream() {
        let info = CameraInfo {
            model: "test".into(),
            ..CameraInfo::default()
        };
        let plugged = Arc::new(AtomicBool::new(true));
        let camera = |info: &CameraInfo, plugged: &Arc<AtomicBool>| PluggedCamera {
            info: info.clone(),
            plugged: plugged.clone(),
        };
        let status = Arc::new(AtomicU32::new(0));
        let wait_for = |s: CameraStatus| {
            let end = Instant::now() + Duration::from_secs(4);
            while status.load(Ordering::Relaxed) != s as u32 {
                assert!(Instant::now() < end, "no {s:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let first = camera(&info, &plugged);
        let (again, plug) = (info.clone(), plugged.clone());
        let mut r = spawn_runner(RunnerParts {
            index: 0,
            camera: Some(Box::new(first)),
            opener: Box::new(move || {
                if !plug.load(Ordering::Relaxed) {
                    bail!("no camera");
                }
                Ok(Box::new(camera(&again, &plug)))
            }),
            expected_model: Some(info.model.clone()),
            appeared: Arc::default(),
            queue: Arc::new(FrameQueue::new(2)),
            stats: Arc::default(),
            status: status.clone(),
        });
        wait_for(CameraStatus::Ready);
        plugged.store(false, Ordering::Relaxed);
        wait_for(CameraStatus::Absent);
        plugged.store(true, Ordering::Relaxed);
        wait_for(CameraStatus::Ready);

        // The receiver starts the channel at once after the camera goes: not `Error` for long.
        plugged.store(false, Ordering::Relaxed);
        r.send(SourceCmd::Start(StartParams {
            width: 64,
            height: 48,
            fps: 100.0,
            controls: Controls {
                exposure_us: 500.0,
                gain: 1.0,
                exposure_auto: false,
            },
            encoder: EncoderSettings::default(),
        }));
        wait_for(CameraStatus::Absent);
        plugged.store(true, Ordering::Relaxed);
        wait_for(CameraStatus::Streaming);
        r.quit();
    }

    /// A camera that gives frames with these sequence numbers, and is then gone.
    struct ScriptedCamera {
        info: CameraInfo,
        sequences: std::vec::IntoIter<u64>,
    }

    impl Camera for ScriptedCamera {
        fn info(&self) -> &CameraInfo {
            &self.info
        }
        fn start(&mut self, _: &StartParams) -> Result<()> {
            Ok(())
        }
        fn stop(&mut self) {}
        fn apply(&mut self, _: &Controls) -> Result<()> {
            Ok(())
        }
        fn next_frame(&mut self, _: Duration) -> Result<Option<Frame>> {
            let Some(sequence) = self.sequences.next() else {
                bail!("the camera is gone");
            };
            Ok(Some(Frame {
                sequence,
                kind: PayloadKind::Jpeg,
                data: vec![],
                timestamp_ns: 0,
                timestamp_source: TimestampSource::Recovered,
                exposure_us: 0.0,
                gain: 0.0,
                arrival_ns: 0,
                uvc_debug: None,
            }))
        }
    }

    #[test]
    fn runner_counts_skipped_frames_but_not_across_a_new_open() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("0.jpg"), fake_jpeg(64, 48, 200)).unwrap();
        let info = ReplayCamera::open(dir.path(), &[100.0])
            .unwrap()
            .info()
            .clone();
        let scripted = |info: &CameraInfo, sequences: Vec<u64>| -> Box<dyn Camera> {
            Box::new(ScriptedCamera {
                info: info.clone(),
                sequences: sequences.into_iter(),
            })
        };
        let stats = Arc::new(SourceStats::default());
        let opened = std::sync::atomic::AtomicBool::new(false);
        let again = info.clone();
        let mut r = spawn_runner(RunnerParts {
            index: 0,
            camera: Some(scripted(&info, vec![0, 1, 4])),
            opener: Box::new(move || {
                if opened.swap(true, Ordering::Relaxed) {
                    bail!("no camera");
                }
                // The new stream starts higher than the end of the old one.
                Ok(scripted(&again, vec![100, 101, 103]))
            }),
            expected_model: Some(info.model),
            appeared: Arc::default(),
            queue: Arc::new(FrameQueue::new(2)),
            stats: stats.clone(),
            status: Arc::new(AtomicU32::new(0)),
        });
        r.send(SourceCmd::Start(StartParams {
            width: 64,
            height: 48,
            fps: 100.0,
            controls: Controls {
                exposure_us: 500.0,
                gain: 1.0,
                exposure_auto: false,
            },
            encoder: EncoderSettings::default(),
        }));
        let end = Instant::now() + Duration::from_secs(6);
        while stats.frames_captured.load(Ordering::Relaxed) < 6 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        r.quit();
        assert_eq!(stats.snapshot().frames_captured, 6);
        assert_eq!(stats.snapshot().frames_skipped, 3);
    }
}
