//! The registers of the device: the bootstrap registers, one stream channel block for each camera,
//! the feature registers of the GenICam XML, and the XML file in device memory.
//!
//! | Module     | Holds                                                    |
//! |------------|----------------------------------------------------------|
//! | [`map`]    | The addresses of the feature registers, and the chunk ids |
//! | [`source`] | The registers of one camera and the rules for its mode    |
//! | [`device`] | The state of the whole device                             |
//!
//! The GVCP server calls [`DeviceState::read_mem`] and [`DeviceState::write_u32`] and friends
//! under one mutex. A write can return [`Effect`]s. The server does them after it releases the
//! lock, for example a start of acquisition or a test packet.

mod device;
mod map;
mod source;

pub use device::*;
pub use map::*;
pub use source::*;

#[cfg(test)]
pub(crate) use device::tests;
