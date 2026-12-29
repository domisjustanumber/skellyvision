//! The `record` command: captures from one camera with no network, and reports its frame sizes and
//! timestamps.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::camera::skips::SkipCounter;
use crate::camera::{Camera, Controls, StartParams, open_camera, stall_limit};
use crate::config::{CameraConfig, CameraSource, CsiSource, UvcAddress, UvcSource};
use crate::encode::EncoderSettings;
use crate::frame::{TimestampSource, nearest_rate};
use crate::gev::xml::pfnc::{MONO8, YCBCR420_8_SEMIPLANAR};
use crate::rx::{interval_stats, percentile};

/// Options of the `record` command.
#[derive(Debug, Clone, clap::Args)]
pub struct RecordArgs {
    /// Linux: the USB port path of the camera.
    #[arg(long, group = "camera")]
    pub usb_port: Option<String>,
    /// Linux: the video device node of the camera.
    #[arg(long, group = "camera")]
    pub device: Option<PathBuf>,
    /// Windows: the camera ID that `cameras` prints.
    #[arg(long, group = "camera")]
    pub camera_id: Option<String>,
    /// Rockchip: the VICAP video node of a CSI camera. The frames are encoded to H.264.
    #[arg(long, group = "camera")]
    pub csi_video: Option<PathBuf>,
    /// Rockchip: the sensor subdevice node of the CSI camera.
    #[arg(long, requires = "csi_video")]
    pub csi_subdev: Option<PathBuf>,
    /// Rockchip: the CSI camera is a colour camera, and `--csi-video` is the main path of the ISP.
    #[arg(long, requires = "csi_video")]
    pub colour: bool,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
    #[arg(long, default_value_t = 30.0)]
    pub fps: f64,
    #[arg(long, default_value_t = 1000.0)]
    pub exposure_us: f64,
    #[arg(long, default_value_t = 0.0)]
    pub gain: f64,
    #[arg(long)]
    pub exposure_auto: bool,
    #[arg(long, default_value_t = 300)]
    pub frames: usize,
    #[arg(long)]
    pub out: Option<PathBuf>,
    #[arg(long, default_value_t = 0)]
    pub model_offset_ns: i64,
    #[arg(long, default_value_t = 30_000_000)]
    pub fallback_latency_ns: u64,
}

/// Captures until it has the frames, or `stop` is set. Returns the report.
pub fn run(a: &RecordArgs, stop: &AtomicBool) -> Result<serde_json::Value> {
    let uvc = |address| {
        CameraSource::Uvc(UvcSource {
            address,
            model_offset_ns: a.model_offset_ns,
            fallback_latency_ns: a.fallback_latency_ns,
        })
    };
    let source = if let Some(p) = &a.usb_port {
        uvc(UvcAddress::UsbPort(p.clone()))
    } else if let Some(d) = &a.device {
        uvc(UvcAddress::Device(d.clone()))
    } else if let Some(id) = &a.camera_id {
        uvc(UvcAddress::CameraId(id.trim().to_ascii_lowercase()))
    } else if let Some(video) = &a.csi_video {
        CameraSource::Csi(CsiSource {
            video: video.clone(),
            subdev: a.csi_subdev.clone(),
            model_offset_ns: a.model_offset_ns,
            colour: a.colour,
            ..CsiSource::default()
        })
    } else {
        bail!("give --usb-port, --device or --csi-video (Linux), or --camera-id (Windows)");
    };
    let cfg = CameraConfig {
        channel: 0,
        source,
        encoder: None,
        encoder_settings: Default::default(),
        width: a.width,
        height: a.height,
        fps: Some(a.fps),
        exposure_us: a.exposure_us,
        gain: a.gain,
        exposure_auto: a.exposure_auto,
        pixel_format: if a.colour {
            YCBCR420_8_SEMIPLANAR
        } else {
            MONO8
        },
    };
    capture(open_camera(&cfg)?, a, cfg.encoder_settings, stop)
}

fn capture(
    mut cam: Box<dyn Camera>,
    a: &RecordArgs,
    encoder: EncoderSettings,
    stop: &AtomicBool,
) -> Result<serde_json::Value> {
    let info = cam.info().clone();
    let first = info.modes.first().context("no modes")?;
    let (w, h) = (
        a.width.unwrap_or(first.width),
        a.height.unwrap_or(first.height),
    );
    let fps = nearest_rate(&info.modes, w, h, a.fps)
        .with_context(|| format!("the camera has no {w}x{h} mode"))?;
    if let Some(d) = &a.out {
        std::fs::create_dir_all(d)?;
    }
    let mut csv = match &a.out {
        Some(d) => Some(std::fs::File::create(d.join("timing.csv"))?),
        None => None,
    };
    if let Some(f) = &mut csv {
        writeln!(
            f,
            "sequence,arrival_ns,timestamp_ns,source,pts,scr_stc,scr_sof,jpeg_bytes"
        )?;
    }
    let params = StartParams {
        width: w,
        height: h,
        fps,
        controls: Controls {
            exposure_us: a.exposure_us,
            gain: a.gain,
            exposure_auto: a.exposure_auto,
        },
        encoder,
    };
    cam.start(&params)?;
    log::info!(
        "recording {} frames of {w}x{h} at {fps} fps from {:?}",
        a.frames,
        info.model
    );
    let mut sizes = Vec::new();
    let mut ts = Vec::new();
    let mut lat = Vec::new();
    // Frames by the value of their timestamp source.
    let mut sources = [0usize; 4];
    let mut skips = SkipCounter::default();
    let mut gaps = 0u64;
    let t0 = Instant::now();
    let mut last_frame = t0;
    while sizes.len() < a.frames && !stop.load(Ordering::Relaxed) {
        let Some(f) = cam.next_frame(Duration::from_millis(500))? else {
            if last_frame.elapsed() > stall_limit(&params) {
                bail!("no frame for {:.1} s", last_frame.elapsed().as_secs_f64());
            }
            continue;
        };
        last_frame = Instant::now();
        gaps += skips.add(f.sequence);
        sources[f.timestamp_source as usize] += 1;
        sizes.push(f.data.len() as u64);
        ts.push(f.timestamp_ns);
        lat.push((f.arrival_ns as f64 - f.timestamp_ns as f64) / 1e6);
        if let Some(d) = &a.out {
            let ext = f.kind.extension();
            std::fs::write(d.join(format!("frame_{:06}.{ext}", f.sequence)), &f.data)?;
        }
        if let Some(c) = &mut csv {
            let u = f.uvc_debug.unwrap_or_default();
            writeln!(
                c,
                "{},{},{},{:?},{},{},{},{}",
                f.sequence,
                f.arrival_ns,
                f.timestamp_ns,
                f.timestamp_source,
                u.pts,
                u.scr_stc,
                u.scr_sof,
                f.data.len()
            )?;
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    cam.stop();
    if sizes.is_empty() {
        bail!("no frame was recorded");
    }
    sizes.sort();
    let p = |q| percentile(&sizes, q);
    let (mean, sd) = interval_stats(&ts);
    // Only the second half: the clock model needs a moment to settle.
    let half = &lat[lat.len() / 2..];
    Ok(serde_json::json!({
        "model": info.model,
        "port": info.usb_port,
        "camera_id": info.camera_id,
        "mode": format!("{w}x{h}@{fps}"),
        "frames": sizes.len(),
        "measured_fps": sizes.len() as f64 / secs,
        "sequence_gaps": gaps,
        "recovered_timestamps": sources[TimestampSource::Recovered as usize],
        "fallback_timestamps": sources[TimestampSource::Fallback as usize],
        "csi_frame_start_timestamps": sources[TimestampSource::CsiFrameStart as usize],
        "mean_interval_ms": mean / 1e6,
        "interval_jitter_us": sd / 1e3,
        "timestamp_to_arrival_ms_mean": half.iter().sum::<f64>() / half.len().max(1) as f64,
        "jpeg_bytes_p50": p(0.5),
        "jpeg_bytes_p90": p(0.9),
        "jpeg_bytes_max": sizes.last(),
        "mbit_s_at_p90": p(0.9) as f64 * 8.0 * fps / 1e6,
    }))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::camera::CameraInfo;
    use crate::camera::replay::{ReplayCamera, tests::fake_jpeg};
    use crate::frame::Frame;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: RecordArgs,
    }

    #[test]
    fn a_recording_gives_a_report_and_no_frame_gives_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), fake_jpeg(320, 240, 1000)).unwrap();
        let args = Cli::parse_from(["record", "--frames", "3", "--fps", "120"]).args;
        let record = |stop: bool| {
            let camera = Box::new(ReplayCamera::open(dir.path(), &[120.0]).unwrap());
            capture(camera, &args, EncoderSettings::default(), &stop.into())
        };
        let report = record(false).unwrap();
        assert_eq!(report["frames"], 3);
        assert_eq!(report["sequence_gaps"], 0);
        let e = record(true).unwrap_err();
        assert_eq!(e.to_string(), "no frame was recorded");
    }

    /// A camera whose frames have this timestamp source.
    struct WithSource(ReplayCamera, TimestampSource);

    impl Camera for WithSource {
        fn info(&self) -> &CameraInfo {
            self.0.info()
        }
        fn start(&mut self, params: &StartParams) -> Result<()> {
            self.0.start(params)
        }
        fn stop(&mut self) {
            self.0.stop()
        }
        fn apply(&mut self, controls: &Controls) -> Result<()> {
            self.0.apply(controls)
        }
        fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
            let frame = self.0.next_frame(timeout)?;
            Ok(frame.map(|f| Frame {
                timestamp_source: self.1,
                ..f
            }))
        }
    }

    #[test]
    fn the_report_counts_each_timestamp_source() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), fake_jpeg(320, 240, 1000)).unwrap();
        let args = Cli::parse_from(["record", "--frames", "3", "--fps", "120"]).args;
        for (source, counts) in [
            (TimestampSource::Recovered, [3, 0, 0]),
            (TimestampSource::Fallback, [0, 3, 0]),
            (TimestampSource::CsiFrameStart, [0, 0, 3]),
        ] {
            let replay = ReplayCamera::open(dir.path(), &[120.0]).unwrap();
            let camera = Box::new(WithSource(replay, source));
            let r = capture(camera, &args, EncoderSettings::default(), &false.into()).unwrap();
            let names = ["recovered", "fallback", "csi_frame_start"];
            assert_eq!(names.map(|n| r[format!("{n}_timestamps")].clone()), counts);
        }
    }
}
