# 2XDX — Windows is the first target; capture modules behind one interface

**Status:** accepted, 2026-12-11 (user, after a grilling session on Windows capture). Absorbed into [`specs/phase1-bridge.md#2-cameras-and-hardware-targets`](../../specs/phase1-bridge.md#2-cameras-and-hardware-targets), [`specs/phase1-bridge.md#3-architecture`](../../specs/phase1-bridge.md#3-architecture), [`specs/phase1-bridge.md#what-the-timestamp-means`](../../specs/phase1-bridge.md#what-the-timestamp-means), [`specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc`](../../specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc), [`specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock`](../../specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock), [`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), [`specs/phase1-bridge.md#11-development-setup-and-acceptance-tests`](../../specs/phase1-bridge.md#11-development-setup-and-acceptance-tests), 2026-12-11 (at landing).

## Decision

1. The whole bridge runs on Windows: capture, GVCP, GVSP and the timestamp latch. Targets, in
   order: Windows 10 22H2 and Windows 11 (x86\_64), the Linux laptop, the LuckFox Aura, then the
   RK3588 successor. This replaces the target order of
   [058A](058A-cameras-targets-and-development-setup.md). Its other rules stay.
2. Camera capture has two traits. A backend lists the cameras and opens one camera. A camera
   starts, stops, applies controls and gives the next frame. Each capture module builds only on
   its own platform: Linux (V4L2 and the UVC metadata node), Windows (Media Foundation), and
   replay. UVC clock recovery is shared. A Mac module can come later behind the same traits; no
   Mac code is written now.
3. Windows capture follows the `dom/native-jpeg` branch of SkellyCam:
   - The asynchronous source reader, with the native MJPEG type and no converters. MJPEG goes
     through with no decode.
   - The camera ID is the first 2 bytes of the SHA-256 of the lower-case symbolic link, as 4 hex
     digits. The config key `camera_id` selects the camera. Virtual cameras are refused.
   - Exposure through IAMCameraControl in log2 seconds, gain through IAMVideoProcAmp, with
     IKsControl as the fallback. ExposureTime moves to the nearest step of the camera, and the
     feature and ChunkExposureTime report the value in use.
4. Windows timestamps:
   - Always: the sample time of Media Foundation (QPC), minus `fallback_latency_ns`, with source
     1 (fallback). A sample time that is later than the arrival time, or more than 200 ms earlier,
     is not used again until the camera opens again; the arrival time is used then.
   - When the capture metadata holds the UVC payload header: UVC clock recovery with the envelope
     fit (no host USB frame numbers on Windows), plus `model_offset_ns`, with source 0
     (recovered). The registry value that turns on the metadata buffer is the choice of the user,
     and the test plan tells how to set it.
   - The device clock is QPC in nanoseconds.
5. Each Media Foundation call that can block runs on its own thread with a limit of 5 s. A camera
   that does not answer in time is lost. The bridge leaves its objects alone and opens the camera
   again. All cameras run as threads in one process.
6. On Windows, pacing is in userspace only, and the latch takes its receive time in userspace. The
   user adds the firewall rule for UDP 3956; the test plan gives the steps.
7. Section 10 of the spec does not change.

## Reason

- The user wants the bridge to run on Windows first, with native capture and no copy of each
  frame through a decoder.
- One interface keeps the network code and the GenICam model the same on each platform. A new
  platform adds one module.
- The SkellyCam branch already works with these cameras on Windows, so its IDs, controls and
  error handling are known to work.
- Threads are less code than a process for each camera. A camera that hangs in its driver stays
  down until a restart, but the other cameras keep streaming.

## Consequences

- Windows timestamps are less accurate than Linux timestamps until the metadata buffer is on.
- The Windows module builds on Linux by cross-compile, but it runs only on a Windows computer.
  The first real test is on the computer of the user.
- A camera that hangs in its driver can leak its objects until the bridge restarts.

## Evidence

- Code facts: `Backend` and `Camera` in `src/camera/mod.rs`; `MfCamera` in
  `src/camera/windows/source.rs`; `camera_id_of` in `src/camera/windows/ids.rs`;
  `bounded::call` in `src/camera/windows/bounded.rs`; `use_sof` in `ClockConfig` of
  `src/camera/uvc_clock.rs`; `KERNEL_PACING` in `src/gev/pacing.rs`.
- The build for `x86_64-pc-windows-gnu` has no warnings. The tests built for Windows could not run
  under Wine in the build container, because Wine stops at start-up there.

## Alternatives rejected

- **A process for each camera on Windows.** A hung camera restarts by itself, but it needs a helper
  process and more code. The user chose threads.
- **Kernel pacing on Windows.** Windows has no equal of SO\_MAX\_PACING\_RATE with fq for a UDP
  socket that a user program can set.
- **Mac capture now.** No user need yet; the traits leave room for it.
