# T90Z — Rust, on a fork of the viva-genicam simulated device, under the MIT licence

**Status:** accepted, 2026-12-10 (user, Phase 1 review rounds one and two, Q2 and Q20). Absorbed into [`specs/phase1-bridge.md#3-architecture`](../../specs/phase1-bridge.md#3-architecture), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge is written in Rust.
2. The base is a fork of the simulated GigE Vision device code of the viva-genicam project. The
   project owns its copy, and it does not wait for upstream changes.
3. Capture uses V4L2 through a Rust V4L2 crate, with the MJPEG buffers by mmap, and the UVC metadata
   node of each camera.
4. The bridge is one process. It has a capture task and a timing task for each camera, a GVCP control
   server, and one GVSP sender for each stream channel.
5. The licence is MIT. The repository is new and is under the GitHub account of the user. It can move
   to the FreeMoCap organisation later.

## Reason

- The viva-genicam simulated device already has discovery, register and memory access, packet resend,
  events, chunk data, action commands and GevSCPD pacing, with a selectable payload type.
- viva-genicam uses the MIT licence [@viva-genicam]. A fork can keep the same licence.
- viva-genicam is a young project with one maintainer. A fork removes the dependency on the pace of
  its upstream.
- MIT lets other camera projects use the bridge code.

## Alternatives rejected

- **The simulated camera of Aravis.** It is C under LGPL. It does only discovery and register and
  memory access. It has no packet resend and no pacing, it sends only image payloads, and its
  documentation calls it a test simulator.
- **A new device stack from nothing.** It repeats the work that viva-genicam already did.
- **Apache-2.0.** It was examined with MIT. MIT was selected.
