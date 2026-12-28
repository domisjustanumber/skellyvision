//! A USB to GigE Vision camera bridge (spec: specs/phase1-bridge.md).
//!
//! The bridge sends each MJPEG frame of a UVC camera as a GVSP JPEG block, with no decode and no
//! encode. A CSI camera gives raw pictures, and the bridge encodes them to H.264
//! (spec: specs/phase2-csi.md).

pub mod app;
pub mod camera;
pub mod client;
pub mod clock;
pub mod config;
pub mod encode;
pub mod frame;
pub mod gev;
pub mod net;
pub mod ptp;
pub mod record;
pub mod rx;
pub mod sensors;
pub mod usb_slots;
