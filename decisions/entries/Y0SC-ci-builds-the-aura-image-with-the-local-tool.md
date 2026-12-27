# Y0SC — CI builds the Aura image with the tool of a local build

**Status:** accepted, 2026-12-24 (user, from a code review). It is not absorbed: no normative document
covers the image of the Aura.

## Decision

1. The job `aura` of `.github/workflows/binaries.yml` runs `tools/build_aura_image.py`. The job itself only
   gets the program, the SDK, the signing key and the caches, and packs the files.
2. A push to `main` starts the job when it changes `images/luckfox-aura/`, `kernel/`, `binaries.yml` or a
   file of `tools/` that the build runs. This list replaces the list in decision 1 of
   [ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md). The other decisions of that entry stay.
3. A change of `tools/aura_image.py` builds all parts of the image again, also in a local build.

## Reason

- The job repeated the tool in shell, and the two were different. Only the tool checked the label and the
  program inside the image. The trigger list did not have `tools/check_image_rootfs.py`.
- `tools/aura_image.py` holds the partition table and changes the source trees of the SDK. A later local
  build did not see a change of that file.

## Consequences

- The first local build after this change makes all parts again.
- A failed job keeps the logs of the tool for 3 days. The build output is in these logs, not in the log of
  the job.
- `tools/tests/test_build_aura_image.py` checks that the trigger list has each tool that the build runs.

## Evidence

- Binaries run 51500710420 at commit `0cfa71e`, the job before this change: 87 minutes. The runner had
  104 GB of free space at its start. The tool needs 60 GB.
- The changed job did not run yet. It runs only on GitHub.

## Open work

None.
