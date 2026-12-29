//! The V4L2 capture queue of a node: its buffers, and their way to the driver and back. A USB
//! camera uses buffers that the driver makes, and a CSI camera uses DMA buffers that the encoder
//! also reads.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use v4l::v4l_sys::{v4l2_buffer, v4l2_plane, v4l2_requestbuffers};
use v4l::v4l2::vidioc;

use super::ioctl::{vioctl, zeroed};

pub const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
pub const BUF_TYPE_VIDEO_CAPTURE_MPLANE: u32 = 9;
pub const BUF_TYPE_META_CAPTURE: u32 = 13;
#[cfg(feature = "rockchip")]
pub const BUF_TYPE_META_OUTPUT: u32 = 14;
const MEMORY_MMAP: u32 = 1;
#[cfg(feature = "rockchip")]
const MEMORY_DMABUF: u32 = 4;
const BUF_FLAG_ERROR: u32 = 0x40;

/// A buffer that the driver filled. The caller gives it back with [`CaptureQueue::queue`].
#[derive(Debug, Clone, Copy)]
pub struct Dequeued {
    pub index: usize,
    pub bytesused: usize,
    pub sequence: u32,
    /// The driver marked the data as damaged.
    pub bad: bool,
    pub timestamp_ns: u64,
}

/// A DMA buffer.
#[cfg(feature = "rockchip")]
pub struct DmaBuffer {
    pub fd: OwnedFd,
    pub len: usize,
}

enum Buffer {
    /// A buffer of the driver, mapped into this process.
    Mapped(*mut u8, usize),
    #[cfg(feature = "rockchip")]
    Dma(DmaBuffer),
}

pub struct CaptureQueue {
    /// Its own descriptor of the open node, so that the node stays open for the drop.
    fd: OwnedFd,
    typ: u32,
    memory: u32,
    buffers: Vec<Buffer>,
    streaming: bool,
}

// SAFETY: the mapped buffers belong to this queue alone.
unsafe impl Send for CaptureQueue {}

impl CaptureQueue {
    fn new(node: BorrowedFd, typ: u32, memory: u32) -> io::Result<Self> {
        Ok(Self {
            fd: node.try_clone_to_owned()?,
            typ,
            memory,
            buffers: Vec::new(),
            streaming: false,
        })
    }

    /// A queue of buffers that the driver makes.
    pub fn mapped(node: BorrowedFd, typ: u32, count: u32) -> io::Result<Self> {
        let mut q = Self::new(node, typ, MEMORY_MMAP)?;
        for index in 0..q.request(count)? {
            let mut b = v4l2_buffer {
                index,
                type_: typ,
                memory: MEMORY_MMAP,
                ..zeroed()
            };
            vioctl(q.fd.as_raw_fd(), vidioc::VIDIOC_QUERYBUF, &mut b)?;
            let len = b.length as usize;
            // SAFETY: the driver gave the offset and the length. The drop removes the mapping.
            let start = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    q.fd.as_raw_fd(),
                    b.m.offset as libc::off_t,
                )
            };
            if start == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            q.buffers.push(Buffer::Mapped(start as *mut u8, len));
        }
        Ok(q)
    }

    /// A queue of DMA buffers from `new_buffer`.
    #[cfg(feature = "rockchip")]
    pub fn dma(
        node: BorrowedFd,
        typ: u32,
        count: u32,
        mut new_buffer: impl FnMut() -> anyhow::Result<DmaBuffer>,
    ) -> anyhow::Result<Self> {
        let mut q = Self::new(node, typ, MEMORY_DMABUF)?;
        for _ in 0..q.request(count)? {
            q.buffers.push(Buffer::Dma(new_buffer()?));
        }
        Ok(q)
    }

    /// Asks the driver for `count` buffers, and returns how many it gives.
    fn request(&self, count: u32) -> io::Result<u32> {
        let mut req = v4l2_requestbuffers {
            count,
            type_: self.typ,
            memory: self.memory,
            ..zeroed()
        };
        vioctl(self.fd.as_raw_fd(), vidioc::VIDIOC_REQBUFS, &mut req)?;
        Ok(req.count)
    }

    /// Gives buffer `index` to the driver, or takes a filled one when `index` is `None`.
    fn exchange(&self, index: Option<usize>) -> io::Result<v4l2_buffer> {
        let mut plane: v4l2_plane = zeroed();
        let mut b = v4l2_buffer {
            type_: self.typ,
            memory: self.memory,
            index: index.unwrap_or(0) as u32,
            ..zeroed()
        };
        #[cfg(feature = "rockchip")]
        if let Some(Buffer::Dma(d)) = index.map(|i| &self.buffers[i]) {
            plane.m.fd = d.fd.as_raw_fd();
            plane.length = d.len as u32;
            b.m.fd = d.fd.as_raw_fd();
            b.length = d.len as u32;
        }
        #[cfg(feature = "rockchip")]
        if let (BUF_TYPE_META_OUTPUT, Some(Buffer::Mapped(_, len))) =
            (self.typ, index.map(|i| &self.buffers[i]))
        {
            b.bytesused = *len as u32;
        }
        if self.typ == BUF_TYPE_VIDEO_CAPTURE_MPLANE {
            b.m.planes = &mut plane;
            b.length = 1;
        }
        let req = match index {
            Some(_) => vidioc::VIDIOC_QBUF,
            None => vidioc::VIDIOC_DQBUF,
        };
        vioctl(self.fd.as_raw_fd(), req, &mut b)?;
        Ok(b)
    }

    /// Gives a buffer back to the driver.
    pub fn queue(&self, index: usize) -> io::Result<()> {
        self.exchange(Some(index)).map(drop)
    }

    pub fn start(&mut self) -> io::Result<()> {
        for i in 0..self.buffers.len() {
            self.queue(i)?;
        }
        let mut t = self.typ;
        vioctl(self.fd.as_raw_fd(), vidioc::VIDIOC_STREAMON, &mut t)?;
        self.streaming = true;
        Ok(())
    }

    /// Waits up to `timeout` for a filled buffer.
    pub fn dequeue(&self, timeout: Duration) -> io::Result<Option<Dequeued>> {
        let mut p = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            0 => return Ok(None),
            n if n < 0 => {
                let e = io::Error::last_os_error();
                return match e.kind() {
                    io::ErrorKind::Interrupted => Ok(None),
                    _ => Err(e),
                };
            }
            _ => {}
        }
        let b = match self.exchange(None) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(Some(Dequeued {
            index: b.index as usize,
            bytesused: b.bytesused as usize,
            sequence: b.sequence,
            bad: b.flags & BUF_FLAG_ERROR != 0,
            timestamp_ns: b.timestamp.tv_sec as u64 * 1_000_000_000
                + b.timestamp.tv_usec as u64 * 1_000,
        }))
    }

    /// The bytes of a filled buffer of the driver.
    pub fn data(&self, d: &Dequeued) -> &[u8] {
        match self.buffers[d.index] {
            // SAFETY: the mapping lives as long as the queue.
            Buffer::Mapped(start, len) => unsafe {
                std::slice::from_raw_parts(start, d.bytesused.min(len))
            },
            #[cfg(feature = "rockchip")]
            Buffer::Dma(_) => &[],
        }
    }

    /// The bytes of a buffer that the bridge fills for the driver, before the start.
    #[cfg(feature = "rockchip")]
    pub fn data_mut(&mut self, index: usize) -> &mut [u8] {
        match self.buffers[index] {
            // SAFETY: the mapping lives as long as the queue, and the queue is borrowed.
            Buffer::Mapped(start, len) => unsafe { std::slice::from_raw_parts_mut(start, len) },
            Buffer::Dma(_) => &mut [],
        }
    }

    /// The DMA buffer at `index`.
    #[cfg(feature = "rockchip")]
    pub fn dma_buffer(&self, index: usize) -> Option<&DmaBuffer> {
        match &self.buffers[index] {
            Buffer::Dma(d) => Some(d),
            Buffer::Mapped(..) => None,
        }
    }
}

impl Drop for CaptureQueue {
    fn drop(&mut self) {
        if self.streaming {
            let mut t = self.typ;
            let _ = vioctl(self.fd.as_raw_fd(), vidioc::VIDIOC_STREAMOFF, &mut t);
        }
        for b in &self.buffers {
            match *b {
                // SAFETY: `mapped` made this mapping, and nothing uses it after the drop.
                Buffer::Mapped(start, len) => unsafe {
                    libc::munmap(start as *mut libc::c_void, len);
                },
                #[cfg(feature = "rockchip")]
                Buffer::Dma(_) => {}
            }
        }
        let _ = self.request(0);
    }
}
