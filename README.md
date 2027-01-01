# USB to GigE Vision camera bridge

A Linux application that takes 1 to 4 USB UVC cameras that send MJPEG and presents them on one
Ethernet interface as a single GigE Vision device, with one stream channel per camera. Frames pass
through as JPEG with start-of-exposure timestamps, for low-cost multi-camera motion capture with
receivers such as SkellyCam.

Status: the Phase 1 bridge code is written. The tests pass on recorded JPEG files. The
first 10-minute runs with two cameras on the LuckFox Aura lost no frame
([ADR-R2Y4](decisions/entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)). Large frames from a USB
camera and the absolute timestamp accuracy are not tested yet.

Phase 2 adds MIPI CSI cameras on the Aura. The bridge encodes their frames to all-intra H.264 on
the hardware encoder ([Phase 2 spec](specs/phase2-csi.md)). Build step 1 is written: the encode
path passes its tests on the laptop with the x264 test encoder, and the CSI capture and the
hardware encoder are not tested on the Aura yet.

## Build and run

```sh
cargo build --release
target/release/gige-bridge cameras          # list the cameras and their MJPEG modes
target/release/gige-bridge run -c bridge.toml
target/release/gige-bridge rx --device 192.0.2.10   # receive and print statistics
```

The build needs Rust and libclang. Without libclang, `cargo build --no-default-features` builds
the program without V4L2 capture (replay sources only). Start from
[examples/bridge.toml](examples/bridge.toml) for the config.

On Windows, the program captures with Media Foundation. To build it on Linux, install the
`x86_64-pc-windows-gnu` target of Rust and MinGW-w64, then run
`cargo build --release --target x86_64-pc-windows-gnu`. On Windows, select a camera with
`camera_id` from `gige-bridge cameras`. The [test plan](docs/phase1-test-plan.md) has the Windows
steps.

### CSI cameras on the Aura

```sh
cargo build --release --features rockchip --target aarch64-unknown-linux-gnu
gige-bridge record --csi-video /dev/video0 --frames 30 --out frames   # on the Aura
```

The feature `rockchip` adds CSI capture through VICAP and the hardware encoder (MPP, loaded at
run time). The Aura kernel needs the parts in [`kernel/`](kernel/README.md). A camera entry with
`csi_video` in the config makes a CSI source. The [README of the image](images/luckfox-aura/README.md) gives the entry of a
colour camera. A camera entry with `y8_replay` (a folder of 8-bit
PGM files) runs the same encode path on any system. To test it without the Aura, build with the
feature `test-x264`; it needs the `ffmpeg` program with libx264, and it is for tests only.

SkellyCam receives the bridge with viva-genicam. The test `tests/viva_genicam.rs` checks the
bridge with the same library.

## Give the receiver work to SkellyCam

SkellyCam is the receiver. Its GigE Vision support is work for a different repository. Two files
of this repository go to that work:

- [SkellyCam receiver brief](docs/skellycam-receiver-brief.md): the instructions for the
  SkellyCam session. It stands alone. It repeats the interface contract and gives the plan,
  the build items and the acceptance tests.
- [Phase 1 spec](specs/phase1-bridge.md): the full design of the bridge. Section 10 is the
  contract with the receiver. The spec is correct when the two files do not agree.

To give the work to a Claude Code session:

1. Make a fork of SkellyCam, and a worktree with a new branch for this work.
2. Copy the two files into that worktree, or give the session a link to each file on GitHub.
   Use a link that pins a commit, so that the text does not change under the session.
3. Start the session with: "Read the SkellyCam receiver brief and the Phase 1 spec. Then do the
   brief. Bring the plan back to me before you write large amounts of code."
4. Read the plan. A change to the contract changes the bridge too. Make that change here first,
   with a decision entry for the spec.

## Links

- [Phase 1 spec](specs/phase1-bridge.md)
- [Phase 2 spec: CSI cameras and H.264](specs/phase2-csi.md)
- [Kernel parts for CSI cameras](kernel/README.md)
- [SkellyCam receiver brief](docs/skellycam-receiver-brief.md)
- [Phase 1 test plan](docs/phase1-test-plan.md)
- [Decision log](decisions/README.md)
- [Instructions for coding agents](AGENTS.md)

Licence: [MIT](LICENSE).
