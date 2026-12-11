# Skills

Each skill of this repository is in `.agents/skills/<name>/SKILL.md`. `AGENTS.md` tells when to
load each skill. This file gives the source of each skill.

This list is repo text: the kit block `skill-sources` links the skills `verify-on-other-systems`
and `ui-style-system`, and this repository does not take them ([`kit.toml`](../../kit.toml)).

A skill has one of three sources:

- **Kit:** the agents and ADR kit of freemocap/project writes it. `tools/kit_sync.py pull` updates it.
- **Imported:** another repository writes it. Its folder has an `UPSTREAM.toml` with the source, the
  release tag and the SHA-256 of each file. Do not edit it. `tools/upstream_skills.py check` fails
  when its text is not the upstream text.
- **Local:** this repository writes it.

| Skill | Source |
|---|---|
| [`commit-files`](commit-files/SKILL.md) | Kit |
| [`change-decision-log`](change-decision-log/SKILL.md) | Kit |
| [`kit-or-local`](kit-or-local/SKILL.md) | Kit |
| [`lanes-and-worktrees`](lanes-and-worktrees/SKILL.md) | Kit |
| [`add-change-note`](add-change-note/SKILL.md) | Kit |
| [`release-version`](release-version/SKILL.md) | Kit |
| [`writing-for-agents`](writing-for-agents/SKILL.md) | Imported through the kit: [mattpocock/skills](https://github.com/mattpocock/skills), MIT licence. The tag is in its `UPSTREAM.toml`. |

Add a row for each local skill of this repository below.

This repository has no local skill.
