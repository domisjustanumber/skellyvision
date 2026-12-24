//! The ioctl calls that the USB and the CSI capture share.

use std::io;
use std::os::fd::RawFd;

use v4l::v4l_sys::v4l2_queryctrl;
use v4l::v4l2;

/// A C struct of the kernel with each byte zero.
pub fn zeroed<T>() -> T {
    // SAFETY: the V4L2 structs are plain C data, valid when all zero.
    unsafe { std::mem::zeroed() }
}

pub fn xioctl<T>(fd: RawFd, req: u64, arg: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: `arg` is the struct that `req` names, and it lives for the call.
        let r = unsafe { libc::ioctl(fd, req as _, arg as *mut T as *mut libc::c_void) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// The ioctl number type is `c_ulong` on glibc and `c_int` on musl; the cast keeps the bits.
#[allow(clippy::unnecessary_cast)]
pub fn vioctl<T>(fd: RawFd, req: v4l2::vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
    xioctl(fd, req as u64, arg)
}

/// The description of a control. `None` when the driver does not have it.
pub fn query_control(fd: RawFd, id: u32) -> Option<v4l2_queryctrl> {
    let mut q = v4l2_queryctrl { id, ..zeroed() };
    vioctl(fd, v4l2::vidioc::VIDIOC_QUERYCTRL, &mut q).ok()?;
    Some(q)
}
