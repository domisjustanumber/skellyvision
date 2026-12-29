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
    fill(&fd, len, |bytes| {
        bytes[..layout.chroma_offset()].fill(0);
        bytes[layout.chroma_offset()..].fill(crate::encode::FLAT_CHROMA);
    })?;
    Ok(DmaBuffer { fd, len })
}

/// Writes the bytes of a DMA buffer.
fn fill(fd: &OwnedFd, len: usize, write: impl FnOnce(&mut [u8])) -> Result<()> {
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
        write(std::slice::from_raw_parts_mut(p as *mut u8, len));
        sync = 4 | 2;
        let _ = xioctl(fd.as_raw_fd(), DMA_BUF_SYNC, &mut sync);
        libc::munmap(p, len);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::encode::h264::is_self_contained_idr;
    use crate::encode::{
        EncodeParams, EncoderKind, EncoderSettings, Picture, PictureData, colour_patches,
        new_encoder,
    };

    /// Encodes pictures as fast as the encoder takes them, for `time`. The chroma is flat without
    /// `colour`. Returns the frames in each second, the mean bytes of a frame, the longest encode in
    /// ms, and the frames that were too large for the encoder.
    fn encode_flat_out(
        layout: Nv12Layout,
        colour: bool,
        fps: f64,
        noise: u32,
        time: Duration,
    ) -> [f64; 4] {
        let heap = open_heap(None).unwrap();
        let mut seed = 1u32;
        let filled = if colour {
            layout.size()
        } else {
            layout.luma_size()
        };
        let pictures: Vec<DmaBuffer> = (0..4)
            .map(|_| {
                let b = allocate(heap.as_raw_fd(), &layout).unwrap();
                fill(&b.fd, b.len, |bytes| {
                    // A slope with noise. A `noise` of 256 is random in each pixel.
                    for (i, v) in bytes[..filled].iter_mut().enumerate() {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let x = i as u32 % layout.hor_stride * 128 / layout.hor_stride;
                        *v = (x + (seed >> 16) % noise) as u8;
                    }
                })
                .unwrap();
                b
            })
            .collect();
        let mut encoder = new_encoder(EncoderKind::Mpp).unwrap();
        let settings = EncoderSettings::default();
        encoder
            .start(&EncodeParams {
                layout,
                fps,
                settings,
            })
            .unwrap();
        let (begin, mut frames, mut bytes, mut longest) = (Instant::now(), 0u64, 0, 0.0f64);
        let mut lost = 0.0;
        while begin.elapsed() < time {
            let b = &pictures[frames as usize % pictures.len()];
            let data = PictureData::DmaBuf {
                fd: b.fd.as_raw_fd(),
                len: b.len,
            };
            let t = Instant::now();
            let units = encoder.encode(Picture { tag: frames, data }).unwrap();
            longest = longest.max(t.elapsed().as_secs_f64() * 1e3);
            match units.first() {
                Some(u) => {
                    assert!(is_self_contained_idr(&u.data));
                    bytes += u.data.len();
                }
                None => lost += 1.0,
            }
            frames += 1;
        }
        let n = frames as f64;
        let rate = n / begin.elapsed().as_secs_f64();
        [rate, bytes as f64 / n, longest, lost]
    }

    /// Writes 10 pictures of colour patches to `colour.h264` in the current folder. The test
    /// `the_file_of_a_board_keeps_its_colours` checks the file on a computer that has `ffmpeg`.
    #[test]
    #[ignore = "needs the encoder of a Rockchip board"]
    fn encodes_colour() {
        let layout = Nv12Layout::new(1920, 1080, 0);
        let b = allocate(open_heap(None).unwrap().as_raw_fd(), &layout).unwrap();
        fill(&b.fd, b.len, |bytes| colour_patches::paint(&layout, bytes)).unwrap();
        let mut encoder = new_encoder(EncoderKind::Mpp).unwrap();
        encoder
            .start(&EncodeParams {
                layout,
                fps: 30.0,
                settings: EncoderSettings::default(),
            })
            .unwrap();
        let mut stream = Vec::new();
        for tag in 0..10 {
            let data = PictureData::DmaBuf {
                fd: b.fd.as_raw_fd(),
                len: b.len,
            };
            let units = encoder.encode(Picture { tag, data }).unwrap();
            assert!(units.len() == 1 && is_self_contained_idr(&units[0].data));
            stream.extend_from_slice(&units[0].data);
        }
        std::fs::write("colour.h264", stream).unwrap();
    }

    /// Build step 2a (spec `phase2-csi.md`, section 8). Only on a Rockchip board, with no other
    /// user of the encoder.
    #[test]
    #[ignore = "measures the encoder of a Rockchip board"]
    fn encoder_budget() {
        println!(
            "size colour streams noise | Mpx/s | fps of each | KB of a frame | longest ms | lost"
        );
        for (w, h, colour) in [
            (1280, 720, false),
            (1280, 800, false),
            (1920, 1080, false),
            (1920, 1080, true),
            (1920, 1200, false),
            (2048, 1200, false),
        ] {
            let layout = Nv12Layout::new(w, h, 0);
            for streams in [1, 2] {
                let fps = (249e6 / (w * h * streams) as f64).min(210.0);
                for noise in [4, 16, 256] {
                    let run =
                        || encode_flat_out(layout, colour, fps, noise, Duration::from_secs(2));
                    let r: Vec<_> = std::thread::scope(|s| {
                        let t: Vec<_> = (0..streams).map(|_| s.spawn(run)).collect();
                        t.into_iter().map(|t| t.join().unwrap()).collect()
                    });
                    let mpx = r.iter().map(|r| r[0]).sum::<f64>() * (w * h) as f64 / 1e6;
                    let column = |i: usize, by: f64| -> Vec<f64> {
                        r.iter().map(|r| (r[i] / by).round()).collect()
                    };
                    let (f, kb) = (column(0, 1.0), column(1, 1e3));
                    let (ms, lost) = (column(2, 1.0), column(3, 1.0));
                    println!(
                        "{w}x{h} {colour} {streams} {noise} | {mpx:.0} | {f:?} | {kb:?} | {ms:?} | {lost:?}"
                    );
                }
            }
        }
    }
}
