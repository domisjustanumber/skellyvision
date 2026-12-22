//! A USB to GigE Vision camera bridge (spec: specs/phase1-bridge.md).
//!
//! The bridge reads MJPEG from UVC cameras and sends each frame as a GVSP JPEG block. It never
//! decodes, transcodes or encodes.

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
pub mod rx;
