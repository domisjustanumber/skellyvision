# KS9F — Move to the layout of kit 1.0.0: skills in `.agents/skills`, UI style and skill sources skipped, versioning not adopted yet

**Status:** accepted, 2026-12-11 (user, request to adopt the current kit). Rules 2, 3 and 4 have no absorb document in this repository: the table `[sync]` and the table `[versioning]` of `kit.toml` hold them.

## Decision

1. The repository takes kit version 1.0.0-alpha.0 from the kit folder `repo-kit/` of
   freemocap/project. The skills are only in `.agents/skills/`. `.claude/skills` is a local link to
   that folder, and git does not track it. `tools/link_skills.py` and the hooks that run after a
   checkout and a merge make the link. The old copies in `.claude/skills/` are deleted.
2. The repository skips the UI style unit of the kit. `skip` in the table `[sync]` of `kit.toml`
   lists its units. The certify units stay skipped
   ([ADR-S9ZS](S9ZS-repository-setup-with-the-kit.md)).
3. The repository skips the kit block `skill-sources` of `.agents/skills/README.md`. That file keeps
   its own list of skill sources, with only the skills that this repository takes.
4. The repository takes the versioning units of the kit: `tools/release.py`, `towncrier.toml`,
   `.github/workflows/versions.yml`, the block `versions` of `AGENTS.md` and the skills
   `add-change-note` and `release-version`. It does not adopt the versioning yet: it has no bumpver
   config, and `tools/release.py check` passes. The work that builds the versioned binaries sets the
   release scheme and fills in the table `[versioning]` of `kit.toml`.

## Reason

- Kit 1.0.0 keeps one copy of each skill, so that each agent reads the same text. A second copy
  goes out of date.
- The bridge has no UI, so the UI style check has nothing to check.
- The kit block `skill-sources` links the skills `verify-on-other-systems` and `ui-style-system`.
  This repository does not take them, so `tools/check_links.py` fails on the two links.
- The version scheme of the binaries is decided with the build of the binaries. A version scheme
  here first could disagree with it.

## Consequences

- Each clone runs `uv run pre-commit install` again, then `uv run python tools/link_skills.py`.
- A change of the kit block `skill-sources` does not come to this repository. When the kit stops
  linking a skill that a repository can skip, remove the skip and take the block again.

## Alternatives rejected

- Keep the kit block `skill-sources` with the two links: the link check fails.
- Change the block locally and propose it to the kit: the change removes two rows that other
  repositories need.

## Open work

See [open-work.md](../open-work.md).
