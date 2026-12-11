---
name: add-change-note
description: Change note for a change that alters what a user or a caller of a release gets (a fix, a new feature or a break). Use it before you commit that change, and when CI reports that a PR adds no change note.
---

# Add a change note

A change note is one file in `changes/`. The kind of each note sets the next version. towncrier
writes the notes into `CHANGELOG.md` at the release. Commit messages do not set the version.

## Is a note necessary?

- Write a note when the change alters what a user or a caller gets from a release: the code, the
  installed files, the file formats, the command-line options or the public API.
- Do not write a note for a change of tests, CI, the decision log, `plans/` or docs only. Then the
  PR gets the label `no-change-note`.
- Write one note for each change that a user can see. One PR can have more than one note.

## Select the kind

| Kind | The change |
|---|---|
| `major` | Breaks a user or a caller: it removes or renames a public item, changes a default, or reads or writes a file in a format that an older release cannot use. |
| `minor` | Adds a feature, an option or a public item, and breaks nothing. |
| `patch` | Fixes a defect, and adds and breaks nothing. |

- If you are not sure between two kinds, use the larger kind and tell the user.
- At version `0.y.z`, `major` still means a break. The tool steps the minor version for it.
- A change of a file format also needs a new spec version from the repository that owns the
  specs. Tell the user. Do not set the spec version in this repository.

## Write the note

1. Write one or two sentences for the user of the release, not for a developer of this repository.
   Say what changed for the user. Do not describe the code.
2. Run `uv run python tools/release.py note <kind> "<text>"`. Add `--name <number>` when an issue or a
   PR gives the change a number. Without `--name`, the tool makes a name from the text.
3. Commit the note with the change, in the same commit.

## When CI reports no change note

- If the PR changes what a user gets, add a note as above.
- If it does not, ask the user to add the label `no-change-note` to the PR. Do not add the label
  yourself.
