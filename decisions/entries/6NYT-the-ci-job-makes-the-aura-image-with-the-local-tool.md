# 6NYT — The CI job makes the Aura image with the tool of a local build

**Status:** evidence, 2026-12-27 (one run on GitHub).

## Evidence

- The rule is that of [ADR-Y0SC](Y0SC-ci-builds-the-aura-image-with-the-local-tool.md). The changed job had not run before that entry.
- Set-up: a manual run of `binaries.yml` (Binaries run 52044793353) at commit `9b68c5c`, on the runner `ubuntu-24.04`. The SDK, the
  downloads and the compiler cache came from the cache of the run on `main` at `0cfa71e`.
- Each job of the run passed. The job `aura` took 49 minutes. The step `Build the image` took 45 minutes of these.
- The tool found each setting of `kernel.config`, `csi.config`, `buildroot.config` and `uboot-ab.config`. It also found the label and
  the program of the run in the image.
- The artifact with the image and the bundle has 276,222,312 bytes. The artifact of the old job at `0cfa71e` has 276,235,310 bytes.
- The run had no secret `AURA_RAUC_KEY`, so the tool made a development key for this run only.
- There was one run. No board started this image, and the step that keeps the logs of a failed build did not run.
