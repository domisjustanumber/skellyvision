//! The Windows capture module: UVC cameras through Media Foundation (spec section 3).
//!
//! The module follows the Media Foundation capture of SkellyCam (branch `dom/native-jpeg`):
//!
//! - It lists cameras with `MFEnumDeviceSources` and finds a camera by its camera ID, the first
//!   2 bytes of the SHA-256 of the lower-case symbolic link (the same ID as SkellyCam).
//! - It reads with an asynchronous source reader, with the converters off, on the native MJPG
//!   type. The JPEG bytes go to the stream as they are.
//! - Exposure goes through `IAMCameraControl` in log2 seconds, gain through `IAMVideoProcAmp`,
//!   and `IKsControl` is the fallback for both.
//! - Each blocking Media Foundation call runs on its own thread with a 5 s limit. A camera that
//!   does not answer in time is lost, and the runner opens it again.
//!
//! Timestamps (spec section 6): when the sample carries the UVC payload header in its capture
//! metadata, the PTS goes through [`UvcClock`](crate::camera::uvc_clock::UvcClock) with the
//! envelope method (source 0). Otherwise the timestamp is the sample time of Media Foundation
//! (QPC) less the fallback latency (source 1).
//!
//! `ids`, `modes` and `metadata` hold no Windows calls, so their tests also run on Linux.

pub mod ids;
pub mod metadata;
pub mod modes;

#[cfg(windows)]
mod bounded;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod controls;
#[cfg(windows)]
mod detect;
#[cfg(windows)]
mod source;

#[cfg(windows)]
pub use backend::WindowsBackend;

#[cfg(windows)]
mod backend {
    use anyhow::{Result, bail};

    use super::source::MfCamera;
    use crate::camera::{Backend, Camera};
    use crate::config::{CameraConfig, CameraSource};

    /// Media Foundation capture.
    pub struct WindowsBackend;

    impl Backend for WindowsBackend {
        fn name(&self) -> &'static str {
            "media-foundation"
        }

        fn list(&self) -> Result<Vec<serde_json::Value>> {
            super::source::list_cameras()
        }

        fn open(&self, cfg: &CameraConfig) -> Result<Box<dyn Camera>> {
            match cfg.source()? {
                CameraSource::CameraId(id) => Ok(Box::new(MfCamera::open(
                    &id,
                    cfg.model_offset_ns,
                    cfg.fallback_latency_ns,
                )?)),
                CameraSource::UsbPort(_) | CameraSource::Device(_) => bail!(
                    "camera on channel {}: usb_port and device are for Linux. On Windows, use camera_id (run `gige-bridge cameras`)",
                    cfg.channel
                ),
                CameraSource::Replay(_) | CameraSource::Y8Replay(_) => {
                    bail!("a replay entry is not a Media Foundation camera")
                }
                CameraSource::Csi { .. } => bail!("CSI cameras need Linux on a Rockchip SoC"),
            }
        }
    }
}
