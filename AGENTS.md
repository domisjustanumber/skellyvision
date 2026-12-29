# Repository Instructions

<!-- kit:writing-rules -->
All new and changed documentation must use ASD-STE100 Simplified Technical English.
This rule applies to `AGENTS.md`, skills, decision entries and templates.
Use short sentences. Use active voice. Use one instruction per sentence.
Use "must" for a requirement.
Keep technical names, field names, values, formulas, code and YAML unchanged.
The STE rule gives the words of a text. The skill `writing-for-agents` gives the structure of a text
for an agent. Use the two together.
The STE rule does not apply to an imported skill. Its text stays as its source wrote it.
<!-- /kit -->

## 1. Purpose

This repository holds a Linux application that bridges USB UVC cameras to GigE Vision. It takes
1 to 4 USB cameras that send MJPEG and shows them on one Ethernet interface as one GigE Vision device,
with one stream channel for each camera. It passes each JPEG frame through with no decode. It gives
each frame a start-of-exposure timestamp. A receiver, for example SkellyCam, uses the frames for
motion capture. The bridge is written in Rust. It runs first on a Linux laptop, then on a LuckFox
Aura (Rockchip RV1126B). [`specs/phase1-bridge.md`](specs/phase1-bridge.md) is the Phase 1 spec.
On the Aura it also takes MIPI CSI cameras, and encodes their frames to H.264 on the hardware
encoder. [`specs/phase2-csi.md`](specs/phase2-csi.md) is the Phase 2 spec.

| Path | Role |
|---|---|
| `AGENTS.md` | The root instructions file for coding agents |
| `CLAUDE.md` | Imports this file. It has no other content. |
| `decisions/` | Decision log ([`README.md`](decisions/README.md)) and its open work ([`open-work.md`](decisions/open-work.md)) |
| `tools/` | The doc checks, the kit sync, the release tool and the skill tools. Their tests are in `tools/tests/`. |
| `kit.toml` | The values of this repository for the tools, and the kit commit that it took ([section 4](#4-project-rules)) |
| `plans/` | A local working folder. Git ignores it. |
| `CITATIONS.md`, `references.bib` | The form of a citation, and the sources of a published or decided thing ([section 5](#5-decision-log)) |
| `research/` | The research notes and their sources. A module: its `AGENTS.md` holds the rules of a note. Its log is in `research/decisions/`. |
| `specs/` | The normative documents: the Phase 1 spec, [`phase1-bridge.md`](specs/phase1-bridge.md), and the Phase 2 spec for CSI cameras and H.264, [`phase2-csi.md`](specs/phase2-csi.md). |
| `kernel/` | The kernel parts for CSI cameras on the Aura: driver copies and ports, device tree and config. GPL-2.0-only ([`README.md`](kernel/README.md)). |
| `pyproject.toml`, `uv.lock` | The Python dev group for the doc checks only. The bridge code is Rust. |
| `.agents/skills/` | The skills ([section 2](#2-skills)). [`README.md`](.agents/skills/README.md) gives the source of each skill. |
| `LICENSE` | The MIT licence |

## 2. Skills

<!-- kit:skills -->
Load the skill that matches the task.
If your agent does not support skills, read the file `.agents/skills/<skill>/SKILL.md`.
The rules in this file also apply.
The skills are only in `.agents/skills/`.
Claude Code reads `.claude/skills`, which is a local link to that folder.
Run `uv run python tools/link_skills.py` once in each clone to make the link.
Do not add a skill to `.claude/skills`.
An imported skill comes from another repository. Its folder has an `UPSTREAM.toml` that names the
source. [`.agents/skills/README.md`](.agents/skills/README.md) gives the source of each skill.
Do not edit an imported skill. `tools/upstream_skills.py check` fails when its text is not the
upstream text. Send a fix to the source. Then take the new release with
`uv run python tools/upstream_skills.py update <name>`.
Before you add or change a skill, an `AGENTS.md` or a `CLAUDE.md`, load the skill `writing-for-agents`.
<!-- /kit -->

| Skill | Use it to |
|---|---|
| [`commit-files`](.agents/skills/commit-files/SKILL.md) | Make a commit, or add a recording, a camera frame, an image or another large file |
| [`change-decision-log`](.agents/skills/change-decision-log/SKILL.md) | Add a decision entry, change a status, absorb or supersede an entry, or move a row of a log |
| [`kit-or-local`](.agents/skills/kit-or-local/SKILL.md) | Change a text of the kit or of the certify contract, or decide whether a rule stays local or goes to the kit as a request |
| [`lanes-and-worktrees`](.agents/skills/lanes-and-worktrees/SKILL.md) | Give work to lanes or sub-agents, review or merge it, or make or remove a worktree |
| [`add-change-note`](.agents/skills/add-change-note/SKILL.md) | Write the change note of a change that a user can see |
| [`release-version`](.agents/skills/release-version/SKILL.md) | Find the next version, release it, or fix a failed version check |
| [`writing-for-agents`](.agents/skills/writing-for-agents/SKILL.md) | Write or review a skill, an `AGENTS.md` or a `CLAUDE.md` |

## 3. Install and Test

Run `uv sync`. It installs the dev group for the doc checks.
When `Cargo.toml` is in the repository, also run `cargo build`.
Then run `uv run pre-commit install` once in the clone ([section 8](#8-private-data)).
It installs the pre-commit hooks, the commit-msg hook, the pre-push hook and the hooks that run after a checkout and a merge.
Run it again in each clone after `.pre-commit-config.yaml` changes.
Use `uv run` for project commands.
Do not depend on an activated virtual environment.

Run `uv run pytest`.
When `Cargo.toml` is in the repository, also run `cargo test`.
These tests must pass.
Run `uv run pytest tools/tests` to run only the doc checks.
The doc checks test the decision log, the relative links, the private-data rule, the camera-media
rule, the line ends, the citations and the kit text.
Report each new test failure to the user.
Fix the failures of one root cause in one PR.

<!-- kit:tests -->
### Tests

A test never sends a request to the port of a real service on the machine.
A test harness blocks each network request by default.
It allows only a server that the test started on a port that the system chose.
A blocked request fails the test.
<!-- /kit -->

## 4. Project Rules

- [`specs/phase1-bridge.md`](specs/phase1-bridge.md) and [`specs/phase2-csi.md`](specs/phase2-csi.md) are normative. A change to one of them needs a decision entry.
- Section 10 of the Phase 1 spec is the contract with the SkellyCam receiver. Tell the user before you change it.
- The bridge must pass each MJPEG frame of a USB camera through. It must not decode, transcode or encode it.
- The bridge encodes only the raw frames of a CSI camera or a Y8 replay, to H.264 ([ADR-7CBK](decisions/entries/7CBK-flat-chroma-all-intra-h264-for-csi.md)).
- Put Rockchip code only behind the cargo feature `rockchip`. A build without it must run on a Linux laptop ([ADR-6C6V](decisions/entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md)).
- Keep x264 only behind the feature `test-x264`. A release build must not have it, because x264 is GPL-2.0.
- Put each kernel part in `kernel/`, with a GPL-2.0-only SPDX tag ([ADR-8WXC](decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- Keep the Phase 3 action registers free in the register map (Phase 1 spec section 5).
- Mark a fact from a public source "verify" until the implementation checks it.
Do not change code that your task does not need.

<!-- kit:kit-text -->
Some text of this repository comes from the agents and ADR kit of freemocap/project. This is each
file and each block that `kit.toml` lists in `[kit.hashes]`. A block is the text between the lines
`<!-- kit:<name> -->` and `<!-- /kit -->`. Do not delete the marker lines.
`uv run pytest tools/tests` runs `tools/kit_sync.py check`. It fails when such a text is not the
kit text.
To change such a text, add a decision entry, change the text, and run
`uv run python tools/kit_sync.py propose`. It writes the change into a local checkout of the kit:
the workspace folder above this repository, or the path in `kit` of `kit.toml`.
Ask the user before you run `propose`, unless the task names that kit change.
The kit change then needs its own PR to freemocap/project. Its commit subject cites the entry of
this repository.
To take a newer kit, run `uv run python tools/kit_sync.py pull`. It takes the newest kit release.
Name the kit version and the kit commit in the commit that takes it, for example
`Take kit version 1.2.0.`
<!-- /kit -->

<!-- kit:line-ends -->
Each text file uses LF line ends, on each system. The kit block of `.gitattributes` makes git
write LF, also when `core.autocrlf` is set. Do not change that block.
`tools/check_line_ends.py` fails a commit and CI when the index holds a CRLF line end.
To repair the index, run `git add --renormalize .` and commit the result by itself.
<!-- /kit -->

## 5. Decision Log

<!-- kit:decision-log -->
Read [`decisions/README.md`](decisions/README.md) and
[`open-work.md`](decisions/open-work.md) before you change the code, the specs, the CI or these instructions.
For a task in a module with a log, also read the `decisions/README.md` and the
`decisions/open-work.md` of that module. The `AGENTS.md` of the module links to its log.
An entry goes in the log of a module only when each file that its Decision section names or
changes is in that module.
All other entries go in the root log, also each case that you cannot decide.
A new module log needs the approval of the user. The PR that adds it also adds its folder to
`module_logs` in the table `[check_decision_log]` of `kit.toml`.
Each log has a `README.md` with an Active table, a Proposed table and `## Open work`, an
`evidence.md` with the Evidence table, a `historical.md`, an `open-work.md` and its entry files in
`entries/`. The Rules and `template.md` are only in the root log.
All logs have one ID space. Do not add a module name to an ID.
When the scope of a module entry grows to more than one module, a new root entry supersedes it.
A tool is code that a test, a hook, a CI job, a skill or a workflow step runs, or code that writes a
tracked file. It is in the root `tools/`, also when only one module uses it. The one exception is a
tool that imports the product: it is in the product package. A tool has tests.
No file in `tools/` imports the product, also in a repo that skips `doc-checks.yml`.
The doc checks in CI install only the dev group.
`tools/tests/test_tools_import_no_product.py` checks this rule.
A script made the evidence for an entry or did its one-off job, and the entry names it. It is in
`scripts/` of the log that holds the entry. Its own tests, if any, are in `scripts/tests/`.
A script does not change after its entry is decided. When a step starts to run it, move it to
`tools/`, or to the product package when it imports the product, and add a test.
The [Rules](decisions/README.md#rules) of the index give the rules for reading a log.
Before you add or change an entry, a status or a row of a table, load the skill
[`change-decision-log`](.agents/skills/change-decision-log/SKILL.md). It gives the allowed edits, the status changes and
the other rules for a change that no tool checks. `tools/check_decision_log.py` checks the tables, the IDs and the
limits.
Add one entry for each new decision or measurement.
Get its ID from `uv run python tools/check_decision_log.py --new`.
End each commit subject that adds or changes an entry with `(ADR-<ID>)`.
Cite each entry as a Markdown link with `ADR-<ID>` as the link text, in upper case, for example
[ADR-0001](decisions/entries/0001-decision-log-agents-md-and-private-data.md).
This rule applies to each text that you write: a tracked file, a plan, a PR body and a reply to the
user. In a reply or a plan, the path is relative to the repository root or to the file.
A commit message cannot hold a working link. In the commit body, write `ADR-<ID>` with no link.
Cite an entry of another repository with the repository name and `ADR-<ID>`. Also link it with a
full-SHA permalink when the entry is on the default branch of that repository
(see the [Rules](.agents/skills/change-decision-log/SKILL.md#rules)).
<!-- /kit -->

<!-- kit:sources -->
Cite each source in the form of its kind:

- An external document, for example a paper, a vendor page, a docs page, a README, a licence or a
  model card: a citation marker and an entry in a bibliography file.
  [`CITATIONS.md`](CITATIONS.md) gives the form of a marker and of an entry.
- A measurement: the decision entry that holds it.
- Code: a permalink that pins a full commit SHA.

Keep the evidence of a measurement in this form:

- Track the script that made the measurement in `scripts/` of the log of its entry, in the commit
  of the entry. Remove private data from the script first. Do not decide an entry on a script that
  git does not track.
- Do not track the raw output of a run, for example logs, arrays and dumps. Keep it outside git.
  Delete it when the entry is decided.
- Write the numbers that the entry uses in the entry, or in a file in `evidence/` of its log. Give
  the tool and its version, the command, the number of runs and the spread.
- When a run cannot be made again, for example because the hardware or the data is gone, say so in
  the entry. Then a small summary file in `evidence/` replaces a new run.
- Do not change a decided entry that says that its script was not kept. Before a new decision uses
  its numbers, make the run again with a tracked script, in a new entry.

`references.bib` in the repository root and each decision log outside `research/` hold only the
source of a published or decided thing.
When the repository has a `research/` module, these rules also apply:

- Research-only work goes in `research/`: its note, and its sources in `research/references.bib`.
- Only a file under `research/` cites an entry of `research/references.bib`.
- A key is in one of the two bibliography files only.
- When the work of a research note is decided, move its sources to `references.bib` in the commit
  of the decision entry. Keep each key.
- `research/` is a module. Its `AGENTS.md` gives the rules of a research note. Its decision log is
  in `research/decisions/`.

`uv run pytest tools/tests` checks the markers and the bibliography files.
<!-- /kit -->

## 6. Git Rules

<!-- kit:plans-folder -->
- `plans/` is a local working folder. Git ignores it. Do not commit it. Do not cite or link to
  `plans/`, or cite the content of a plan
  ([ADR-0001](decisions/entries/0001-decision-log-agents-md-and-private-data.md)).
  <!-- /kit -->
  <!-- kit:push-and-attribution -->
- In the `repos/` folder of the freemocap/project workspace, the workspace `AGENTS.md` also applies.
  Where the two differ, its rules win for git actions, worktrees, branch names, commit messages and
  the skill folder.
- Make or delete a branch, and merge, only with the word of the user. One message can name a list.
- Do not push to a git remote without the approval of the user. One approval for a PR covers its
  push, its draft PR and its description.
- Ask the user before any other action that is visible outside this machine, for example a PR
  comment, a later change to a PR description, a change of a draft PR to ready, a release or a
  published image. A force-push is a new push. It needs its own approval.
- Do not add AI attribution, for example a `Co-Authored-By:` trailer, to a commit or a PR. This
  rule overrides a default of a tool or a harness that adds attribution.
  <!-- /kit -->
- Open each PR against `main`.
- Put one kind of change in each PR: "code", "docs" and "CI".

### Versions and releases

<!-- kit:versions -->
- The version of this repository is SemVer: `MAJOR.MINOR.PATCH`, with the pre-release forms
  `-alpha.N`, `-beta.N` and `-rc.N` only. The release tag is `v<version>`. Python metadata holds
  the PEP 440 form of the same version. `__version__` holds the SemVer form, with no `v`.
- Do not edit a version number by hand. `tools/release.py bump` writes it, through bumpver.
- A change that alters what a user or a caller gets needs a change note in `changes/`. The kind of
  the note sets the next version. Use the skill `add-change-note`.
- A release needs the approval of the user before its tag is pushed. Use the skill
  `release-version`.
- A file format has a spec version that the repository of the specs owns. A release of this
  repository does not change it.
<!-- /kit -->

## 7. Tool Calls

<!-- kit:tool-calls -->
Before a tool call that needs user permission, write a one-line summary of the call.
The summary must tell what the call does and what it changes.
Write the summary in the message text, not only in the tool description.
<!-- /kit -->

## 8. Private Data

<!-- kit:private-data -->
This repository is public, or it can become public. Git history is permanent
([ADR-0001](decisions/entries/0001-decision-log-agents-md-and-private-data.md)).
Do not write these in a tracked file, a commit message or a PR body:

- a credential, a token, a password or a private key;
- an absolute path in a user folder;
- a hostname or a user name in prose;
- an email address that is not on the allowlist of `tools/check_private_data.py` and `kit.toml`;
- a private URL or a private IP address;
- a raw dump of `env`, `pip list`, `nvidia-smi` or `docker inspect`.

- Use paths relative to the repository, for example `../skellycam/`.
- Give a measurement as a summary with its tool and its version.
- A report field or a test fake can contain a hostname.
- Text from `plans/` must obey these rules before it goes into a tracked file.
- To also block a hostname or a user name, put it in `.private-terms` in the repository root. Git
  ignores that file. Do not commit it.
- If you find private data in a tracked file, remove it with a redaction edit. Then tell the user,
  because git history keeps the data. Also revoke a leaked credential.
- The pre-commit hook runs `gitleaks`, `tools/check_private_data.py` and
  `tools/check_camera_media.py` on the files of the commit. CI runs `gitleaks` on each push and PR.
  `uv run pytest tools/tests` and CI run `tools/check_private_data.py` on each file of the
  repository. `.gitleaks.toml` holds the reviewed false positives.
- The commit-msg hook warns about AI attribution. If you are an AI agent and you see
  this warning, tell the user.
- Turn on secret scanning and push protection for a private repository on the day that it becomes
  public.

Do not commit a camera recording (video or audio) or a camera frame (a still image or a raw frame
from a camera), except a golden reference file. These files are large, and they can contain private
information. Load the [`commit-files`](.agents/skills/commit-files/SKILL.md) skill before each
commit. It gives the rules for camera media.
<!-- /kit -->
