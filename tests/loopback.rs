//! Loopback test (spec section 11): the bridge replays JPEG files on 127.0.0.1 and the test
//! receiver controls it, as a GigE Vision client does. The files are made in a temporary folder;
//! no camera frames are in the repo.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gige_bridge::app::Bridge;
use gige_bridge::client::{self, Controller, StreamReceiver};
use gige_bridge::config::Config;
use gige_bridge::gev::consts::reg;
use gige_bridge::gev::regs::{chunk, feat};

/// A JPEG-shaped file: SOI, SOF0 with the size, filler, EOI. The bridge never decodes.
fn fake_jpeg(w: u16, h: u16, len: usize, seed: u8) -> Vec<u8> {
    let mut d = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, seed];
    d.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    d.extend_from_slice(&h.to_be_bytes());
    d.extend_from_slice(&w.to_be_bytes());
    d.extend_from_slice(&[0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    while d.len() + 2 < len {
        d.push(((d.len() + seed as usize) % 251) as u8 & 0x7F);
    }
    d.extend_from_slice(&[0xFF, 0xD9]);
    d
}

fn make_folder(n: usize, w: u16, h: u16) -> (tempfile::TempDir, Vec<Vec<u8>>) {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for i in 0..n {
        // Odd lengths check the padding of the JPEG chunk.
        let f = fake_jpeg(w, h, 20_000 + i * 1_337, i as u8);
        std::fs::write(dir.path().join(format!("frame_{i:04}.jpg")), &f).unwrap();
        files.push(f);
    }
    (dir, files)
}

#[test]
fn replay_frames_arrive_whole_with_chunks_and_resend() {
    let _ = env_logger::builder().is_test(true).try_init();
    let (dir0, files0) = make_folder(12, 640, 480);
    let (dir1, files1) = make_folder(7, 320, 240);
    let cfg = Config::parse(&format!(
        r#"
interface = "lo"
gvcp_bind = "127.0.0.1"
gvcp_port = 0
pacing = "userspace"
stats_interval_s = 0

[[camera]]
channel = 0
replay = "{}"
fps = 60
replay_rates = [60, 30]

[[camera]]
channel = 1
replay = "{}"
fps = 30
"#,
        dir0.path().display(),
        dir1.path().display()
    ))
    .unwrap();
    let bridge = Bridge::start(&cfg).unwrap();
    let gvcp = bridge.gvcp_addr();
    let stop = bridge.stop_handle();

    std::thread::scope(|s| {
        s.spawn(|| bridge.run());

        // Discovery, sent to the device address (broadcast does not reach a socket bound to
        // 127.0.0.1).
        let found = client::discover(gvcp, Duration::from_millis(300)).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].ip, Ipv4Addr::LOCALHOST);

        let mut c = Controller::connect(gvcp).unwrap();
        c.take_control(false).unwrap();
        let xml = c.read_xml().unwrap();
        assert!(xml.contains("SourceSelector") && xml.contains("ChunkTimestamp"));
        assert_eq!(c.read_reg(feat::SOURCE_COUNT).unwrap(), 2);
        assert_eq!(c.read_reg(client::source_reg(1, feat::WIDTH)).unwrap(), 320);

        let mut rx0 = StreamReceiver::bind(Ipv4Addr::LOCALHOST, gvcp).unwrap();
        let mut rx1 = StreamReceiver::bind(Ipv4Addr::LOCALHOST, gvcp).unwrap();
        assert_eq!(
            client::negotiate_packet_size(&mut c, 0, &rx0, &[9000, 1500]).unwrap(),
            9000
        );
        assert_eq!(
            client::negotiate_packet_size(&mut c, 1, &rx1, &[1500]).unwrap(),
            1500
        );
        client::enable_chunks(&mut c, false).unwrap();
        // Lose the third data packet of each block on channel 0 once: the receiver asks for it
        // again.
        rx0.drop_packet = Some(3);

        let ctrl = Arc::new(Mutex::new(c));
        let hb_stop = Arc::new(AtomicBool::new(false));
        {
            let ctrl = ctrl.clone();
            let hb_stop = hb_stop.clone();
            s.spawn(move || client::heartbeat(ctrl, Duration::from_millis(500), hb_stop));
        }
        for src in 0..2 {
            ctrl.lock()
                .unwrap()
                .write_reg(client::source_reg(src, feat::ACQUISITION_START), 1)
                .unwrap();
        }

        let mut got0 = Vec::new();
        let mut got1 = Vec::new();
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            got0.extend(rx0.poll(Duration::from_millis(20)));
            got1.extend(rx1.poll(Duration::from_millis(20)));
        }
        for src in 0..2 {
            ctrl.lock()
                .unwrap()
                .write_reg(client::source_reg(src, feat::ACQUISITION_STOP), 1)
                .unwrap();
        }

        for (got, files, fps) in [(&got0, &files0, 60.0), (&got1, &files1, 30.0)] {
            let expect = (1.5 * fps) as usize;
            assert!(
                got.len() + 5 >= expect,
                "{} frames, expected about {expect}",
                got.len()
            );
            let mut last_block = 0;
            let mut last_ts = 0;
            for (k, f) in got.iter().enumerate() {
                assert!(f.complete, "frame {k} block {} incomplete", f.block_id);
                assert!(f.block_id > last_block);
                last_block = f.block_id;
                let jpeg = f.jpeg();
                // The JPEG chunk ends with up to 3 padding bytes after EOI.
                let eoi = jpeg.len() - jpeg.iter().rev().take_while(|b| **b == 0).count();
                let jpeg = &jpeg[..eoi];
                assert!(
                    files.iter().any(|x| x.as_slice() == jpeg),
                    "frame {k} is not one of the files"
                );
                let ts = f.chunk_u64(chunk::ID_TIMESTAMP).unwrap();
                assert_eq!(
                    ts, f.timestamp,
                    "chunk timestamp equals the leader timestamp"
                );
                assert!(ts > last_ts);
                last_ts = ts;
                assert_eq!(f.chunk_f64(chunk::ID_EXPOSURE_TIME), Some(1000.0));
                assert!(f.chunk(chunk::ID_TIMESTAMP_SOURCE).is_some());
                assert!(f.chunk(chunk::ID_UVC_DEBUG).is_none());
            }
        }
        // Frames come in order, so the files repeat in order.
        let first = files0
            .iter()
            .position(|x| got0[0].jpeg().starts_with(x))
            .unwrap();
        for (k, f) in got0.iter().enumerate().take(24) {
            assert!(f.jpeg().starts_with(&files0[(first + k) % files0.len()]));
        }
        assert!(
            got0.iter().filter(|f| f.resent > 0).count() + 2 >= got0.len(),
            "most channel 0 frames needed a resend"
        );
        assert!(got1.iter().all(|f| f.resent == 0));

        // Frame intervals follow the frame rate (timestamps are in 1 GHz ticks).
        let d: Vec<u64> = got1
            .windows(2)
            .map(|w| w[1].timestamp - w[0].timestamp)
            .collect();
        let mean = d.iter().sum::<u64>() as f64 / d.len() as f64;
        assert!((mean - 1e9 / 30.0).abs() < 2e6, "mean interval {mean}");

        // Timestamp latch: device time follows host monotonic time with slope 1.
        let mut samples = Vec::new();
        for _ in 0..30 {
            samples.push(ctrl.lock().unwrap().latch().unwrap());
        }
        let (_, b, rms) = client::fit_latch(&samples, 0.5).unwrap();
        assert!((b - 1.0).abs() < 1e-3, "slope {b}");
        assert!(rms < 200_000.0, "rms {rms}");

        let mut c = ctrl.lock().unwrap();
        let sent = c
            .read_mem(client::source_reg(0, feat::FRAMES_SENT), 8)
            .unwrap();
        assert!(u64::from_be_bytes(sent.try_into().unwrap()) as usize >= got0.len());
        // A second controller cannot write while the first holds control.
        let mut other = Controller::connect(gvcp).unwrap();
        assert!(other.take_control(false).is_err());
        c.release().unwrap();
        assert_eq!(c.read_reg(reg::CCP).unwrap(), 0);
        drop(c);
        hb_stop.store(true, Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);
    });
    bridge.shutdown();
}
