# Decision log

This log records the technical decisions of the USB to GigE Vision camera bridge, with their reasons and evidence. Read this
file and [open-work.md](open-work.md) before you change the code, the specs, the CI or the agent instructions. The
[Rules](#rules) tell you which entries to read
([ADR-0001](entries/0001-decision-log-agents-md-and-private-data.md)).

Each entry gives the decision, its reason, the evidence (when there is evidence), the alternatives
rejected and a "Not repeated" section for pitfalls already found. When a decision changes, add a new
entry that supersedes the old entry in full. The body of a decided entry changes only by the edits
that the skill [`change-decision-log`](../.agents/skills/change-decision-log/SKILL.md) allows. To write an entry,
load that skill and use [template.md](template.md).

## Index

### Active

These entries are `accepted`.

| # | Decision | Status |
|---|----------|--------|
| [0001](entries/0001-decision-log-agents-md-and-private-data.md) | Decision log and its rules; `AGENTS.md` files hold the instructions; `plans/` is local; no private data | accepted |
| [S9ZS](entries/S9ZS-repository-setup-with-the-kit.md) | The kit setup of this repository: the Phase 1 spec is normative; the certify units are skipped; a Python dev group runs the doc checks | accepted |
| [KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md) | Kit 1.0.0 layout: skills only in `.agents/skills`; UI style unit and kit skill-sources list skipped; versioning units taken, not adopted yet | accepted |
| [TT2S](entries/TT2S-the-h264-stream-names-its-range-and-matrix.md) | The H.264 stream names full range and the BT.601 matrix in its SPS, and no primaries and no transfer | accepted |
| [4HV6](entries/4HV6-hardware-watchdog-in-the-aura-image.md) | The LuckFox Aura image uses the hardware watchdog: a system that hangs, or a start-up of more than 120 s, resets the board | accepted |
| [K9QQ](entries/K9QQ-ci-builds-and-tag-releases-of-the-programs.md) | CI builds the programs on `main` and on a tag, for Windows, Linux x86_64 and Linux aarch64; a tag `v<version>` makes a GitHub release | accepted |
| [V73D](entries/V73D-ci-runs-the-rust-tests.md) | CI runs the Rust tests on each PR and on a push to `main`, on Linux x86_64 with the H.264 loopback test | accepted |
| [S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md) | CI builds a LuckFox Aura eMMC image with read-only A/B root slots, U-Boot boot counting and signed RAUC bundles | accepted |
| [Q5NX](entries/Q5NX-kernel-packet-pacing-in-the-aura-image.md) | The LuckFox Aura image has the fq qdisc and sets it at start-up; CI checks that the build kept each setting of the image | accepted |
| [VC49](entries/VC49-csi-cameras-and-bridge-start-in-the-aura-image.md) | The LuckFox Aura image has an OV9281 on each CSI port, and starts the bridge when `/userdata/bridge.toml` is there | accepted |
| [ZQB8](entries/ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md) | PTP is an option next to the timestamp latch, off by default; an Aura can be the PTP master; the latch always runs | accepted |
| [XH7J](entries/XH7J-receive-delay-of-the-aura-ethernet-driver.md) | The Aura image sets the receive delay of its Ethernet driver to 33 µs; the latch then agrees with PTP to 4 µs, not 84 µs | accepted |
| [Y0SC](entries/Y0SC-ci-builds-the-aura-image-with-the-local-tool.md) | CI builds the LuckFox Aura image with `tools/build_aura_image.py`, the tool of a local build; a change of a tool of the build starts the job | accepted |

### Proposed

These entries wait for a decision of the user. Section is the section or area of the change, or
`none`.

| # | Decision | Section | Status |
|---|----------|---------|--------|
| [4ZE9](entries/4ZE9-the-receiver-keeps-its-firewall-open.md) | The receiver sends its packet to the stream port again at least each 30 s, because Windows Firewall closes the way after 60 s to 120 s with no packet | none | proposed |
| [5V0M](entries/5V0M-the-bridge-sets-the-qp-of-each-frame.md) | The bridge sets the QP of each H.264 frame from the size of the last one; the rate control of MPP is off | none | proposed |
| [VYB4](entries/VYB4-the-encoder-budget-of-the-aura.md) | The encoder budget is 250 Mpx/s for all streams; the bridge refuses a rate, a mode or a start over it | none | proposed |
| [613B](entries/613B-licences-of-the-aura-image-and-the-programs.md) | The archives hold the licence texts of the program; the Aura image leaves out the Rockchip parts that the bridge does not need | none | proposed |
| [4W2G](entries/4W2G-a-new-aura-streams-with-no-login.md) | A new Aura streams with a default config in the image; two channels are for the CSI connectors and two take a USB camera on any port | none | proposed |
| [H7MK](entries/H7MK-a-usb-camera-on-any-port.md) | A channel with `usb = "any"` takes a USB camera on any port; the bridge remembers the channel of each camera | none | proposed |

The entries that are `rejected`, `superseded by XXXX`, `absorbed into <path>#<anchor>`,
`evidence; used by XXXX`, `evidence; replaced by XXXX` or `done` are in [historical.md](historical.md).
The entries that are `evidence` are in [evidence.md](evidence.md).

## Open work

The open work is in [open-work.md](open-work.md).

## Rules

<!-- kit:reading-rules -->
- Read the Active entries that apply to your task. Then you do not repeat a settled question. Before
  you make a measurement, scan the rows of `evidence.md` of each log, and read the entries that
  apply. Then you do not repeat a completed measurement. `evidence.md` and its entries are not in
  the read path. Read a Proposed entry only for work in its section, or when a skill
  tells you to. Read an entry of [historical.md](historical.md) only to find the reason for a
  decision.
- A decision that a document or code refers to must be in an entry. "This log" in an older entry or
  in the Rules means all logs.
- Delete an open-work item when the work is done. Put a dated fact in `open-work.md` or in an
  entry, not in `AGENTS.md`.
- Before you add or change an entry, a status or a row of a table, load the skill
  [`change-decision-log`](../.agents/skills/change-decision-log/SKILL.md). It gives the rules for
  each change to a log.
<!-- /kit -->
