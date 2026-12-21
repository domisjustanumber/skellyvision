//! The Linux capture module: UVC cameras through V4L2, with the UVC metadata node for the
//! start-of-exposure timestamps (spec section 6).
//!
//! A camera is found by its USB port path or its video device node (spec section 9).

#[cfg(feature = "rockchip")]
pub mod csi;
pub mod usb;
pub mod uvc_meta;
#[cfg(feature = "v4l2")]
pub mod v4l2;

#[cfg(feature = "v4l2")]
pub use backend::LinuxBackend;

#[cfg(feature = "v4l2")]
mod backend {
    use anyhow::{Result, bail};

    use super::v4l2::{V4l2Camera, list_cameras};
    use crate::camera::{Backend, Camera};
    use crate::config::{CameraConfig, CameraSource};

    /// V4L2 capture.
    pub struct LinuxBackend;

    impl Backend for LinuxBackend {
        fn name(&self) -> &'static str {
            "v4l2"
        }

        fn list(&self) -> Result<Vec<serde_json::Value>> {
            list_cameras()
                .iter()
                .map(|c| Ok(serde_json::to_value(c)?))
                .collect()
        }

        fn open(&self, cfg: &CameraConfig) -> Result<Box<dyn Camera>> {
            match cfg.source()? {
                CameraSource::UsbPort(_) | CameraSource::Device(_) => {
                    Ok(Box::new(V4l2Camera::open_config(cfg)?))
                }
                CameraSource::CameraId(_) => bail!(
                    "camera on channel {}: camera_id is for Windows. On Linux, use usb_port or device",
                    cfg.channel
                ),
                CameraSource::Replay(_) | CameraSource::Y8Replay(_) => {
                    bail!("a replay entry is not a V4L2 camera")
                }
                CameraSource::Csi { .. } => bail!("a CSI entry is not a UVC camera"),
            }
        }
    }
}
