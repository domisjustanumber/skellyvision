# USB to GigE Vision camera bridge

A Linux application that takes 1 to 4 USB UVC cameras that send MJPEG and presents them on one
Ethernet interface as a single GigE Vision device, with one stream channel per camera. Frames pass
through as JPEG with start-of-exposure timestamps, for low-cost multi-camera motion capture with
receivers such as SkellyCam.

Status: Phase 1 is specified. No bridge code is written yet.

- [Phase 1 spec](specs/phase1-bridge.md)
- [Decision log](decisions/README.md)
- [Instructions for coding agents](AGENTS.md)

Licence: [MIT](LICENSE).
