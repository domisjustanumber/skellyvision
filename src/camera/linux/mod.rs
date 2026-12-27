//! The Linux capture module: UVC cameras through V4L2, with the UVC metadata node for the
//! start-of-exposure timestamps (spec section 6).
//!
//! A camera is found by its USB port path or its video device node (spec section 9).

#[cfg(feature = "rockchip")]
pub mod csi;
#[cfg(feature = "v4l2")]
mod ioctl;
#[cfg(feature = "v4l2")]
mod queue;
pub mod usb;
pub mod uvc_meta;
#[cfg(feature = "v4l2")]
pub mod v4l2;

#[cfg(feature = "v4l2")]
pub use backend::LinuxBackend;

#[cfg(feature = "v4l2")]
mod backend {
    use anyhow::Result;

    use super::v4l2::{V4l2Camera, list_cameras, usb_cameras};
    use crate::camera::{Backend, Camera, FoundCamera};
    use crate::config::UvcSource;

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

        fn usb_cameras(&self) -> Vec<FoundCamera> {
            usb_cameras()
        }

        fn open(&self, uvc: &UvcSource) -> Result<Box<dyn Camera>> {
            Ok(Box::new(V4l2Camera::open(uvc)?))
        }
    }
}
