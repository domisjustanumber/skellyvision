//! The DMA buffers of a CSI camera. VICAP writes the luma into them, and the encoder reads them.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::open_rw;
use crate::camera::linux::ioctl::xioctl;
use crate::camera::linux::queue::DmaBuffer;
use crate::encode::Nv12Layout;

/// Ioctl numbers (linux/dma-heap.h, linux/dma-buf.h), for 64-bit Linux.
const DMA_HEAP_ALLOC: u64 = 0xc018_4800;
const DMA_BUF_SYNC: u64 = 0x4008_6200;

/// `struct dma_heap_allocation_data`.
#[repr(C)]
#[derive(Default)]
struct HeapAlloc {
    len: u64,
    fd: u32,
    fd_flags: u32,
    heap_flags: u64,
}

const _: () = assert!(std::mem::size_of::<HeapAlloc>() == 24);

/// The DMA heaps to try, in order, when the config names none (verify on the Aura).
pub const DEFAULT_HEAPS: [&str; 3] = [
    "/dev/dma_heap/system-dma32",
    "/dev/dma_heap/system",
    "/dev/dma_heap/cma",
];

/// Opens the heap of the config, or the first default heap that the system has.
pub fn open_heap(path: Option<&PathBuf>) -> Result<OwnedFd> {
    match path {
        Some(p) => open_rw(p),
        None => {
            for p in DEFAULT_HEAPS {
                if let Ok(fd) = open_rw(Path::new(p)) {
                    return Ok(fd);
                }
            }
            bail!("no DMA heap in /dev/dma_heap; set dma_heap in the config")
        }
    }
}

/// Allocates a buffer and fills it: black luma and flat chroma.
pub fn allocate(heap: RawFd, layout: &Nv12Layout) -> Result<DmaBuffer> {
    let len = layout.size();
    let mut a = HeapAlloc {
        len: len as u64,
        fd_flags: (libc::O_RDWR | libc::O_CLOEXEC) as u32,
        ..Default::default()
    };
    xioctl(heap, DMA_HEAP_ALLOC, &mut a).context("allocate a DMA buffer")?;
    // SAFETY: the heap gave a new descriptor that nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(a.fd as RawFd) };
    // SAFETY: the mapping covers the buffer and is removed before the function returns.
    unsafe {
        let p = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd.as_raw_fd(),
            0,
        );
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error()).context("map a DMA buffer");
        }
        // DMA_BUF_SYNC_START | WRITE, then DMA_BUF_SYNC_END | WRITE.
        let mut sync: u64 = 2;
        let _ = xioctl(fd.as_raw_fd(), DMA_BUF_SYNC, &mut sync);
        let bytes = std::slice::from_raw_parts_mut(p as *mut u8, len);
        bytes[..layout.chroma_offset()].fill(0);
        bytes[layout.chroma_offset()..].fill(crate::encode::FLAT_CHROMA);
        sync = 4 | 2;
        let _ = xioctl(fd.as_raw_fd(), DMA_BUF_SYNC, &mut sync);
        libc::munmap(p, len);
    }
    Ok(DmaBuffer { fd, len })
}
