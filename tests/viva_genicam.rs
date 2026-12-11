//! Interoperability test with viva-genicam, the GigE Vision library that SkellyCam uses as its
//! receiver (ADR-DVG3). The bridge replays JPEG files on 127.0.0.1, and viva-genicam finds it,
//! reads its GenICam XML and reads and writes features by name, as SkellyCam will.
//!
//! The bridge listens on a port that the operating system picks, and viva-genicam finds it there
//! and keeps that port for each later connection, so the test does not need port 3956.
//!
//! The test uses the viva-genicam fork that SkellyCam uses, at a fixed commit, because the
//! released viva-genicam does not assemble JPEG frames. Packet resend for JPEG blocks is tested in
//! the fork with its simulated device.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gige_bridge::app::Bridge;
use gige_bridge::config::Config;
use viva_genicam::{StreamOptions, blocking, gige};

/// A JPEG-shaped file: SOI, SOF0 with the size, filler, EOI. The bridge never decodes.
fn fake_jpeg(w: u16, h: u16, len: usize) -> Vec<u8> {
    let mut d = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    d.extend_from_slice(&h.to_be_bytes());
    d.extend_from_slice(&w.to_be_bytes());
    d.extend_from_slice(&[0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    while d.len() + 2 < len {
        d.push((d.len() % 127) as u8);
    }
    d.extend_from_slice(&[0xFF, 0xD9]);
    d
}

fn make_folder(n: usize, w: u16, h: u16) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..n {
        let f = fake_jpeg(w, h, 10_000 + i * 100);
        std::fs::write(dir.path().join(format!("frame_{i:04}.jpg")), f).unwrap();
    }
    dir
}

#[test]
fn viva_genicam_controls_the_bridge_and_receives_jpeg() {
    let _ = env_logger::builder().is_test(true).try_init();
    let dir0 = make_folder(4, 640, 480);
    let dir1 = make_folder(4, 320, 240);
    let files: Vec<Vec<Vec<u8>>> = [&dir0, &dir1]
        .iter()
        .map(|d| {
            (0..4)
                .map(|i| std::fs::read(d.path().join(format!("frame_{i:04}.jpg"))).unwrap())
                .collect()
        })
        .collect();
    let cfg = Config::parse(&format!(
        r#"
interface = "lo"
gvcp_bind = "127.0.0.1"
gvcp_port = 0
pacing = "userspace"
stats_interval_s = 0

[device]
user_name = "viva-test"
serial = "0042"

[[camera]]
channel = 0
replay = "{}"
fps = 30
exposure_us = 2000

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
    // Stop the bridge also when an assert fails, so a failure does not hang the test.
    struct StopOnDrop(Arc<AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    std::thread::scope(|s| {
        let _stop = StopOnDrop(bridge.stop_handle());
        s.spawn(|| bridge.run());

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let device = rt
            .block_on(gige::discover_ip_at(
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, gvcp.port()),
                Duration::from_millis(500),
            ))
            .unwrap()
            .expect("viva-genicam finds the bridge on 127.0.0.1");
        assert_eq!(device.control_port, gvcp.port());
        assert_eq!(device.user_name.as_deref(), Some("viva-test"));
        assert_eq!(device.serial.as_deref(), Some("0042"));

        let mut cam = blocking::connect(&device).unwrap();
        assert_eq!(cam.get_integer("GevStreamChannelCount").unwrap(), 2);
        assert_eq!(cam.get_integer("SourceCount").unwrap(), 2);

        // Each source has its own mode under SourceSelector.
        cam.set_enum("SourceSelector", "Source0").unwrap();
        assert_eq!(cam.get_integer("Width").unwrap(), 640);
        assert_eq!(cam.get_float("ExposureTime").unwrap(), 2000.0);
        cam.set_enum("SourceSelector", "Source1").unwrap();
        assert_eq!(cam.get_integer("Width").unwrap(), 320);
        assert_eq!(cam.get_integer("Height").unwrap(), 240);

        // A write by name reaches the register of the selected source only.
        cam.set_float("ExposureTime", 5000.0).unwrap();
        assert_eq!(cam.get_float("ExposureTime").unwrap(), 5000.0);
        cam.set_enum("SourceSelector", "Source0").unwrap();
        assert_eq!(cam.get_float("ExposureTime").unwrap(), 2000.0);

        // The timestamp latch that SkellyCam uses for clock sync.
        cam.execute_command("TimestampLatch").unwrap();
        let t1 = cam.get_integer("TimestampLatchValue").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        cam.execute_command("TimestampLatch").unwrap();
        let t2 = cam.get_integer("TimestampLatchValue").unwrap();
        assert!(t2 - t1 >= 5_000_000, "latch values {t1} then {t2}");

        // JPEG frames with chunks, one stream channel for each source, both at the same time.
        cam.set("ChunkModeActive", "true").unwrap();
        for chunk in ["Timestamp", "ExposureTime"] {
            cam.set_enum("ChunkSelector", chunk).unwrap();
            cam.set("ChunkEnable", "true").unwrap();
        }
        let mut streams = Vec::new();
        for src in 0..2u32 {
            let stream = cam.open_stream(StreamOptions::new().channel(src)).unwrap();
            streams.push(stream);
        }
        for src in 0..2 {
            cam.set_enum("SourceSelector", &format!("Source{src}"))
                .unwrap();
            cam.acquisition_start().unwrap();
        }
        for (src, stream) in streams.iter_mut().enumerate() {
            let mut last_block = 0;
            let mut last_ts = 0;
            for _ in 0..5 {
                let frame = stream
                    .next_frame_blocking(Duration::from_secs(2))
                    .unwrap()
                    .expect("the stream is open");
                assert!(frame.is_complete(), "source {src}: {:?}", frame.status);
                assert!(
                    frame.is_jpeg(),
                    "source {src}: type {:#06x}",
                    frame.payload_type
                );
                assert_eq!(frame.payload_type, 0x4006, "JPEG with extended chunks");
                assert!(frame.data_format.is_some());
                // The JPEG chunk can end in up to 3 zero bytes of padding.
                let jpeg = &frame.payload[..];
                assert!(
                    files[src].iter().any(|f| jpeg.starts_with(f)
                        && jpeg[f.len()..].len() <= 3
                        && jpeg[f.len()..].iter().all(|&b| b == 0)),
                    "source {src}: the payload is not one of the replayed files"
                );
                assert!(frame.block_id > last_block, "source {src}: block ids rise");
                last_block = frame.block_id;
                let ts = frame
                    .ts_dev
                    .expect("the leader carries the device timestamp");
                assert!(ts > last_ts, "source {src}: timestamps rise");
                last_ts = ts;
                let chunks = frame.chunks.as_ref().expect("the block carries chunks");
                assert!(chunks.len() >= 2, "source {src}: {} chunks", chunks.len());
                let exposure = cam.with_chunks(&frame, |c| c.get_float("ChunkExposureTime"));
                let want = if src == 0 { 2000.0 } else { 5000.0 };
                assert_eq!(exposure.unwrap(), want, "source {src}: ChunkExposureTime");
            }
        }
        for src in 0..2 {
            cam.set_enum("SourceSelector", &format!("Source{src}"))
                .unwrap();
            cam.acquisition_stop().unwrap();
        }
        drop(streams);
        drop(cam);
    });
}
