//! A bridge that cannot bind its GVCP socket gives an error and leaves no thread. The test counts
//! the threads of its process, so it is alone in this file.
#![cfg(target_os = "linux")]

use gige_bridge::app::{Bridge, device_xml};
use gige_bridge::config::Config;

fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

#[test]
fn a_bind_error_leaves_no_thread() {
    let dir = tempfile::tempdir().unwrap();
    // The bridge reads only the size of the JPEG file.
    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0, 48, 0, 64, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1,
        0xFF, 0xD9,
    ];
    std::fs::write(dir.path().join("0.jpg"), jpeg).unwrap();
    // An address for documentation (RFC 5737): no interface has it.
    let cfg = Config::parse(&format!(
        "gvcp_bind = \"192.0.2.1\"\n[[camera]]\nchannel = 0\nreplay = '{}'\n",
        dir.path().display()
    ))
    .unwrap();
    let before = threads();
    let error = Bridge::start(&cfg).err().expect("a bind error");
    assert!(format!("{error:#}").contains("bind GVCP"), "{error:#}");
    assert_eq!(threads(), before);
    // The XML needs no socket.
    assert!(
        device_xml(&cfg)
            .unwrap()
            .contains("<EnumEntry Name=\"Mode64x48at30\">")
    );
}
