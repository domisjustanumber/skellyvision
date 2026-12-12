---
name: release-version
description: Release a version when the user asks for a release, a pre-release or a new version, or asks which version comes next, and when the version check of a commit or a tag fails.
---

# Release a version

The version is SemVer: `MAJOR.MINOR.PATCH`, with the pre-release forms `-alpha.N`, `-beta.N` and
`-rc.N`. The tag is `v<version>`. Python metadata holds the PEP 440 form of the same version, for
example `2.0.0a26`. `tools/release.py` finds the next version, and bumpver writes it into each file.
Do not edit a version number by hand.

## Steps

1. Make sure that the release branch is current and that the working tree is clean.
2. Run `uv run python tools/release.py next`. Add `--pre alpha`, `--pre beta` or `--pre rc` for a
   pre-release, or `--final` to end a pre-release series. The tool prints the current version, the
   change notes and the next version.
3. Show the user the next version and the change notes. Ask the user to approve the version.
4. Run `uv run python tools/release.py bump` with the same options. It writes `CHANGELOG.md` and the
   version files, makes the commit `Release v<version>.` and makes the annotated tag. It does not
   push.
5. Run `uv run python tools/release.py publish --dry-run`. Show the user the commit, the tag, the
   remote and the branch.
6. When the user says yes to this push, run `uv run python tools/release.py publish --yes`. It
   pushes the commit and the tag in one atomic push. The tag starts the release builds.

## Rules

- Use `--set X.Y.Z` only when the user gives the version.
- When a product pins this repository, the release also needs a new pin there: the exact version
  and the tag. Tell the user.
- When another repository pins this repository, that repository needs a patch release that only
  moves its pin, before the product can take this release. Tell the user which repositories pin
  this one.
- Release only after each repository that this repository pins has its release. A final release
  does not pin a pre-release.
- If `bump` stops, it tells you why. If it stops after it changed files, it does not commit. Show
  the user the changed files. Do not reset them without the approval of the user.
- Do not move, delete or push again a tag that you pushed. A defect in a release gets a new
  version.

## When a check fails

- `release.py check` in the pre-commit hook: a version file does not hold the current version, or a
  file in `changes/` has a bad name. Find the edit that changed the version by hand, and undo it, or
  run `bump`.
- `release.py check --tag` in CI: the tag is not the version in the files. Tell the user. Do not
  move the tag.
- `release.py check --notes` in CI: see the skill
  [`add-change-note`](../add-change-note/SKILL.md).
