# USB to GigE Vision camera bridge

A Linux application that takes 1 to 4 USB UVC cameras that send MJPEG and presents them on one
Ethernet interface as a single GigE Vision device, with one stream channel per camera. Frames pass
through as JPEG with start-of-exposure timestamps, for low-cost multi-camera motion capture with
receivers such as SkellyCam.

Status: the Phase 1 bridge code is written. The tests pass on recorded JPEG files. It is not
tested on real cameras or on the LuckFox Aura yet.

## Build and run

```sh
cargo build --release
target/release/gige-bridge cameras          # list the USB cameras and their MJPEG modes
target/release/gige-bridge run -c bridge.toml
target/release/gige-bridge rx --device 192.0.2.10   # receive and print statistics
```

The build needs Rust and libclang. Without libclang, `cargo build --no-default-features` builds
the program without V4L2 capture (replay sources only). Start from
[examples/bridge.toml](examples/bridge.toml) for the config.

Stock Aravis drops JPEG frames. For tests with the Aravis tools, use the patch in
[patches/aravis](patches/aravis/README.md).

- [Phase 1 spec](specs/phase1-bridge.md)
- [Phase 1 test plan](docs/phase1-test-plan.md)
- [Decision log](decisions/README.md)
- [Instructions for coding agents](AGENTS.md)

Licence: [MIT](LICENSE).
