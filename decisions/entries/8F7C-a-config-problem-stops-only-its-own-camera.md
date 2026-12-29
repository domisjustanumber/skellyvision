# 8F7C — A problem in the config file stops only its own camera, and the bridge reports it

**Status:** accepted, 2026-12-29 (user, in words: "can it just ignore the bits it doesn't know what to do with?", then
"Build it" for this design). Absorbed into
[`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug) and
[`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml), 2026-12-29 (at landing; no PR yet).

## Decision

1. A problem in the text of the config file does not stop the bridge. This changes the last sentence of rule 1 of
   [ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md). The other rules of that entry stay.
2. The bridge ignores a setting that it does not know, and uses the rest of the file.
3. A camera entry with a bad value or a wrong combination of settings is off. Its channel stays, with the
   `BridgeCameraStatus` `ConfigError` (5). The other cameras work. No channel with `usb = "any"` takes the USB camera
   that an entry names, also when that entry is off for a bad value of a different setting.
4. A bad value of a setting of the device is ignored. The setting then has its normal value, as when it is not in the file.
5. When the file is not TOML, all cameras are off. The bridge uses only the settings of the device above the first table,
   because it needs the network interface.
6. The feature `BridgeConfigProblems` and the log give each problem with its channel and its setting. The bridge never
   uses the default config in place of the file of the user.

## Reason

- A new image gets settings that the image in the other slot does not know. After a return to the old image, one
  unknown setting stopped all cameras, and the bridge did not answer the receiver.
- The user did not want a fallback to the default config, and wanted a report of the problem.
- A setting that is ignored with no report can give wrong data, for example a wrong exposure. So each problem has a report.
- A bad value shows that the user wanted something different from the normal value. For a camera, no frames are better
  than frames with the wrong settings.

## Consequences

- A spelling error in a setting name of a camera does not stop that camera. The user must read the report.
- The receiver shows the report only when it reads `BridgeConfigProblems`. SkellyCam does not do this yet.
- An image from before this decision still stops on an unknown setting.
- A config file that the bridge cannot open still stops it, and so does a network interface that does not exist.

## Evidence

- LuckFox Aura, one run of 12 s, 2026-12-29: a build of this change with no support for colour used a config file with
  the settings of a colour camera on channel 1. Channel 1 had the status `ConfigError`. Channel 0 (CSI) and channel 2
  (USB) each streamed at 120 fps. `BridgeConfigProblems` named the three settings.
- The same board and build with a config file that is not TOML: the bridge answered, had one channel with the status
  `ConfigError`, and gave the line number.
- `src/config.rs` tests each kind of problem. `tests/missing_camera.rs` tests the status, the text and the streams.

## Alternatives rejected

- **Use the default config when the file has a problem.** The user did not want it.
- **Ignore each problem with no status.** A camera then streams with settings that the user did not select.
- **Repair a file that is not TOML.** A wrong repair can give a camera the settings of another camera.
