//! Loopback test of the encode path (spec `phase2-csi.md`, section 9): the bridge replays 8-bit
//! PGM files as a CSI camera, encodes them with the x264 test encoder, and sends H.264 blocks
//! on 127.0.0.1 beside a JPEG replay source. The test receiver checks each block, and `ffmpeg`
//! decodes the access units back to pictures. The files are made in a temporary folder; no
//! camera frames are in the repo.
//!
//! The test needs the feature `test-x264` and the `ffmpeg` program with libx264. Without them it
//! does nothing.

#![cfg(feature = "test-x264")]

mod common;

use std::io::Write;
use std::net::Ipv4Addr;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gige_bridge::app::Bridge;
use gige_bridge::client::{self, Controller, StreamReceiver};
use gige_bridge::config::Config;
use gige_bridge::encode::h264::{is_self_contained_idr, sps_info};
use gige_bridge::encode::x264;
use gige_bridge::gev::regs::{chunk, feat};

use common::StopOnDrop;

const W: u32 = 160;
const H: u32 = 96;

/// A test pattern that moves with `phase`.
fn ramp(phase: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((W * H) as usize);
    for y in 0..H {
        for x in 0..W {
            v.push(((x * 3 + y * 2 + phase * 9) % 200 + 20) as u8);
        }
    }
    v
}

fn make_pgm_folder(n: u32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..n {
        let mut d = format!("P5\n{W} {H}\n255\n").into_bytes();
        d.extend_from_slice(&ramp(i));
        std::fs::write(dir.path().join(format!("{i:04}.pgm")), d).unwrap();
    }
    dir
}

fn make_jpeg_folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut d = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0, 48, 0, 64];
    d.extend_from_slice(&[0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    d.resize(3000, 0x55);
    d.extend_from_slice(&[0xFF, 0xD9]);
    std::fs::write(dir.path().join("a.jpg"), d).unwrap();
    dir
}

/// Decodes one access unit with `ffmpeg` to NV12, in full range as in the stream.
fn decode_nv12(au: &[u8]) -> Vec<u8> {
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "h264",
            "-i",
            "pipe:0",
            "-vf",
            "scale=out_range=full",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "nv12",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let au = au.to_vec();
    let writer = std::thread::spawn(move || {
        stdin.write_all(&au).unwrap();
    });
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    out.stdout
}

/// The value of a header field, as `ffmpeg` reads it.
fn header_field(au: &[u8], name: &str) -> Option<u32> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("au.h264");
    std::fs::write(&path, au).unwrap();
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-f", "h264", "-i"])
        .arg(&path)
        .args(["-c", "copy", "-bsf:v", "trace_headers", "-f", "null", "-"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .find(|l| l.contains(name))?
        .rsplit("= ")
        .next()?
        .trim()
        .parse()
        .ok()
}

#[test]
fn y8_replay_arrives_as_h264_with_flat_chroma() {
    if !x264::available() {
        eprintln!("skip: no ffmpeg with libx264");
        return;
    }
    let _ = env_logger::builder().is_test(true).try_init();
    let pgm = make_pgm_folder(6);
    let jpg = make_jpeg_folder();
    let cfg = Config::parse(&format!(
        r#"
interface = "lo"
gvcp_bind = "127.0.0.1"
gvcp_port = 0
pacing = "userspace"
stats_interval_s = 0

[[camera]]
channel = 0
y8_replay = "{}"
encoder = "x264"
fps = 30
qp_max = 30

[[camera]]
channel = 1
replay = "{}"
fps = 30
"#,
        pgm.path().display(),
        jpg.path().display()
    ))
    .unwrap();
    let bridge = Bridge::start(&cfg).unwrap();
    let gvcp = bridge.gvcp_addr();

    std::thread::scope(|s| {
        let _stop = StopOnDrop(bridge.stop_handle());
        s.spawn(|| bridge.run());
        let mut c = Controller::connect(gvcp).unwrap();
        c.take_control(false).unwrap();
        let xml = c.read_xml().unwrap();
        assert!(xml.contains("<EnumEntry Name=\"H264\">"));
        assert!(xml.contains("BridgeEncoderQpMax"));
        // ImageCompressionMode: 2 = H264 on source 0, 1 = JPEG on source 1.
        assert_eq!(
            c.read_reg(client::source_reg(0, feat::COMPRESSION_MODE))
                .unwrap(),
            2
        );
        assert_eq!(
            c.read_reg(client::source_reg(1, feat::COMPRESSION_MODE))
                .unwrap(),
            1
        );
        assert_eq!(
            c.read_reg(client::source_reg(0, feat::ENCODER_QP_MAX))
                .unwrap(),
            30
        );
        // Mono8.
        assert_eq!(
            c.read_reg(client::source_reg(0, feat::PIXEL_FORMAT))
                .unwrap(),
            0x0108_0001
        );

        let rx = StreamReceiver::bind(Ipv4Addr::LOCALHOST, gvcp).unwrap();
        assert_eq!(
            client::negotiate_packet_size(&mut c, 0, &rx, &[1500]).unwrap(),
            1500
        );
        client::enable_chunks(&mut c, false).unwrap();
        let ctrl = Arc::new(Mutex::new(c));
        let hb_stop = Arc::new(AtomicBool::new(false));
        let _hb_stop = StopOnDrop(hb_stop.clone());
        {
            let ctrl = ctrl.clone();
            let hb_stop = hb_stop.clone();
            s.spawn(move || client::heartbeat(ctrl, Duration::from_millis(500), hb_stop));
        }
        ctrl.lock()
            .unwrap()
            .write_reg(client::source_reg(0, feat::ACQUISITION_START), 1)
            .unwrap();
        // The encoder settings cannot change while the source acquires.
        assert!(
            ctrl.lock()
                .unwrap()
                .write_reg(client::source_reg(0, feat::ENCODER_QP_MAX), 25)
                .is_err()
        );

        let mut rx = rx;
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            got.extend(rx.poll(Duration::from_millis(20)));
        }
        ctrl.lock()
            .unwrap()
            .write_reg(client::source_reg(0, feat::ACQUISITION_STOP), 1)
            .unwrap();
        assert!(got.len() >= 30, "{} frames", got.len());
        let mut last_ts = 0;
        for f in &got {
            assert!(f.complete);
            assert!(f.is_h264(), "payload type {:#x}", f.payload_type);
            assert_eq!(f.payload_type, 0x4008);
            let au = f.data();
            assert!(is_self_contained_idr(au));
            let info = sps_info(au).unwrap();
            assert_eq!((info.profile_idc, info.chroma_format_idc), (100, 1));
            // The leader has no timestamp; the receiver takes ChunkTimestamp.
            assert!(f.timestamp > last_ts);
            last_ts = f.timestamp;
            // 3 = CSI frame start.
            assert_eq!(f.chunk_u64(chunk::ID_TIMESTAMP_SOURCE), Some(3));
        }

        // The stream names its range and its matrix, and no primaries and no transfer.
        for (name, value) in [
            ("video_full_range_flag", 1),
            ("matrix_coefficients", 5),
            ("colour_primaries", 2),
            ("transfer_characteristics", 2),
        ] {
            assert_eq!(header_field(got[0].data(), name), Some(value), "{name}");
        }

        // Each unit decodes alone, to a picture of the replay with flat chroma.
        for f in got.iter().take(6) {
            let nv12 = decode_nv12(f.data());
            assert_eq!(nv12.len(), (W * H * 3 / 2) as usize);
            let (luma, chroma) = nv12.split_at((W * H) as usize);
            assert!(chroma.iter().all(|c| c.abs_diff(128) <= 1));
            let best = (0..6)
                .map(|i| {
                    let src = ramp(i);
                    luma.iter()
                        .zip(&src)
                        .map(|(a, b)| a.abs_diff(*b) as u64)
                        .sum::<u64>() as f64
                        / luma.len() as f64
                })
                .fold(f64::MAX, f64::min);
            assert!(best < 3.0, "mean luma error {best}");
        }
    });
    bridge.shutdown();
}
