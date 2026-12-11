# DVG3 — viva-genicam is the receiver and the bridge's test client; no Aravis patch

**Status:** accepted, 2026-12-11 (user, in the bridge and SkellyCam receiver tasks). Absorbed into [`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam), [`specs/phase1-bridge.md#11-development-setup-and-acceptance-tests`](../../specs/phase1-bridge.md#11-development-setup-and-acceptance-tests), [`specs/phase1-bridge.md#13-hooks-for-later-phases`](../../specs/phase1-bridge.md#13-hooks-for-later-phases), 2026-12-11 (at landing).

## Decision

This entry supersedes [42AY](42AY-jpeg-payload-passthrough-and-aravis-patch.md). Its kept rules
are the JPEG payload type and the pass-through with no decode. The headings
[GVSP (stream channels)](../../specs/phase1-bridge.md#gvsp-stream-channels) and
[1. Goal and scope](../../specs/phase1-bridge.md#1-goal-and-scope) state them. The changed rules:

1. SkellyCam receives the bridge with viva-genicam, a GigE Vision library in Rust with Python
   wheels (MIT). A fork of viva-genicam under the account of the user holds the fixes until the
   author of viva-genicam accepts them: JPEG frame assembly with chunks, resend and extended IDs,
   and a stream channel option in the Python API.
2. The bridge tests use the same viva-genicam code as SkellyCam: the fork, at a fixed commit. The
   test `tests/viva_genicam.rs` uses viva-genicam to find the bridge, read its XML, read and write
   features by name, and receive JPEG frames with chunks on each stream channel.
3. The repository has no Aravis patch and no Aravis test step. The bridge does not use Aravis.
4. The bridge's own test receiver (`src/client.rs`) stays. It speaks by register address, so it is
   a second check that does not share code with viva-genicam.
5. The fork also covers H.264 (0x0008) in Phase 3.

## Reason

- One receiver library is less work than two: one JPEG fix, not a viva-genicam fix and an Aravis
  patch.
- The bridge tests then check the code that SkellyCam ships.
- viva-genicam ships wheels for Windows, macOS and Linux. Aravis through PyGObject is hard to ship
  on Windows and macOS.

## Consequences

- A mistake in the viva-genicam fix can hide on both sides, because both test with it. The bridge's
  own test receiver and the Wireshark GVSP dissector stay as separate checks.
- The test bridge listens on a port that the operating system picks. The fork finds a device on
  any control port and keeps that port, so the test does not need port 3956.

## Evidence

- Code fact: `tests/viva_genicam.rs` passes with the fork at commit d843a73. Discovery by IP, the
  XML, `SourceSelector`, `Width`, `ExposureTime` for each source and the `TimestampLatch` command
  work by name. Two stream channels at the same time give whole JPEG frames (0x4006) with the
  leader timestamp and the chunks, and `ChunkExposureTime` reads through the XML.

## Alternatives rejected

- **Keep the Aravis patch for the bridge tests.** It is a second patch to keep up, in a library
  that SkellyCam does not use.

## Open work

See [open-work.md](../open-work.md).
