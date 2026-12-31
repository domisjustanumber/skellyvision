//! A bridge with a camera that is not there: the channel stays, the other camera streams, and the
//! bridge uses the camera after it appears.

mod common;

use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

use gige_bridge::app::Bridge;
use gige_bridge::client::{self, Controller, StreamReceiver};
use gige_bridge::config::Config;
use gige_bridge::frame::CameraStatus;
use gige_bridge::gev::regs::feat;

use common::StopOnDrop;

/// A JPEG header with this size, and some data.
fn fake_jpeg(w: u16, h: u16) -> Vec<u8> {
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8];
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&[1, 1, 0x11, 0, 0xFF, 0xDA, 0, 2]);
    v.extend(vec![0x55; 3000]);
    v.extend_from_slice(&[0xFF, 0xD9]);
    v
}

fn fill(dir: &Path, w: u16, h: u16) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("0.jpg"), fake_jpeg(w, h)).unwrap();
}

#[test]
fn a_missing_camera_keeps_its_channel_and_joins_when_it_appears() {
    let _ = env_logger::builder().is_test(true).try_init();
    let root = tempfile::tempdir().unwrap();
    let (missing, there) = (root.path().join("missing"), root.path().join("there"));
    fill(&there, 320, 240);
    let cfg = Config::parse(&format!(
        r#"
gvcp_bind = "127.0.0.1"
gvcp_port = 0
pacing = "userspace"
stats_interval_s = 0
[[camera]]
channel = 0
replay = '{}'
[[camera]]
channel = 1
replay = '{}'
"#,
        missing.display(),
        there.display()
    ));

    let bridge = Bridge::start(&cfg).unwrap();
    assert_eq!(bridge.cameras_found, 1);
    let gvcp = bridge.gvcp_addr();
    std::thread::scope(|s| {
        let _stop = StopOnDrop(bridge.stop_handle());
        s.spawn(|| bridge.run());
        let mut c = Controller::connect(gvcp).unwrap();
        c.take_control(false).unwrap();
        assert_eq!(c.read_reg(feat::SOURCE_COUNT).unwrap(), 2);
        let status = client::source_reg(0, feat::CAMERA_STATUS);
        assert_eq!(c.read_reg(status).unwrap(), CameraStatus::Absent as u32);

        // Channel 1 streams, also when the receiver starts the two channels.
        let mut rx = StreamReceiver::bind(Ipv4Addr::LOCALHOST, gvcp).unwrap();
        client::negotiate_packet_size(&mut c, 1, &mut rx, &[1500]).unwrap();
        for i in 0..2 {
            c.write_reg(client::source_reg(i, feat::ACQUISITION_START), 1)
                .unwrap();
        }
        let end = Instant::now() + Duration::from_millis(1000);
        let mut frames = 0;
        while Instant::now() < end && frames < 5 {
            frames += rx.poll(Duration::from_millis(20)).len();
        }
        assert_eq!(frames, 5);

        // The camera appears. The bridge waits until the receiver releases control.
        fill(&missing, 640, 480);
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            assert!(!bridge.wants_restart());
            c.read_reg(status).unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        c.release().unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        while !bridge.wants_restart() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(bridge.wants_restart());
    });
    bridge.shutdown();

    let bridge = Bridge::start(&cfg).unwrap();
    assert_eq!(bridge.cameras_found, 2);
    assert_eq!(bridge.state.lock().unwrap().sources[0].width, 640);

    // The bridge sees that its registers do not have the address of the interface.
    assert!(!bridge.address_changed());
    bridge.state.lock().unwrap().network.ip = Ipv4Addr::new(169, 254, 1, 2);
    assert!(bridge.address_changed());
    bridge.shutdown();
}

#[test]
fn a_problem_in_the_config_stops_only_its_own_camera() {
    let _ = env_logger::builder().is_test(true).try_init();
    let root = tempfile::tempdir().unwrap();
    fill(root.path(), 320, 240);
    let cfg = Config::parse(&format!(
        r#"
gvcp_bind = "127.0.0.1"
gvcp_port = 0
pacing = "userspace"
stats_interval_s = 0
[[camera]]
channel = 0
replay = '{0}'
[[camera]]
channel = 1
replay = '{0}'
from_a_later_version = 1.1
[[camera]]
channel = 2
replay = '{0}'
pixel_format = "later"
"#,
        root.path().display()
    ));
    let bridge = Bridge::start(&cfg).unwrap();
    let gvcp = bridge.gvcp_addr();
    std::thread::scope(|s| {
        let _stop = StopOnDrop(bridge.stop_handle());
        s.spawn(|| bridge.run());
        let mut c = Controller::connect(gvcp).unwrap();
        c.take_control(false).unwrap();
        // The runner looks for a missing camera each second. It must leave this one alone.
        std::thread::sleep(Duration::from_millis(1500));
        let status = [0, 1, 2].map(|i| {
            c.read_reg(client::source_reg(i, feat::CAMERA_STATUS))
                .unwrap()
        });
        let ready = CameraStatus::Ready as u32;
        assert_eq!(status, [ready, ready, CameraStatus::ConfigError as u32]);
        let xml = c.read_xml().unwrap();
        assert!(xml.contains("BridgeConfigProblems") && xml.contains("ConfigError"));
        let text = c.read_mem(feat::CONFIG_PROBLEMS, 512).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert_eq!(
            text.trim_end_matches('\0'),
            "channel 1: unknown setting from_a_later_version, ignored | \
             channel 2: the camera is off, because pixel_format is bad: unknown format \"later\""
        );

        // Channel 1 streams, also when the receiver starts the channel that is off.
        let mut rx = StreamReceiver::bind(Ipv4Addr::LOCALHOST, gvcp).unwrap();
        client::negotiate_packet_size(&mut c, 1, &mut rx, &[1500]).unwrap();
        for i in 1..3 {
            c.write_reg(client::source_reg(i, feat::ACQUISITION_START), 1)
                .unwrap();
        }
        let end = Instant::now() + Duration::from_millis(1000);
        let mut frames = 0;
        while Instant::now() < end && frames < 5 {
            frames += rx.poll(Duration::from_millis(20)).len();
        }
        assert_eq!(frames, 5);
        c.release().unwrap();
    });
    bridge.shutdown();
}
