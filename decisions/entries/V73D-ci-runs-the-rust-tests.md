# V73D — CI runs the Rust tests on each PR and on a push to `main`

**Status:** accepted, 2026-12-23 (user, after a code review; the agent proposed the triggers). It is not absorbed: no
normative document covers the CI jobs.

## Decision

1. The workflow `.github/workflows/tests.yml` runs `cargo test` on a PR, on a push to `main` and on
   a manual run. It does not run on a push to another branch.
2. It runs on Linux x86\_64 with the features `rockchip` and `test-x264`, and with the Rust version
   of `binaries.yml`.
3. The job installs `ffmpeg` and fails when `ffmpeg` has no libx264. Without libx264, the H.264
   loopback test does nothing and passes.
4. The job makes no program for a user. The rule of
   [ADR-K9QQ](K9QQ-ci-builds-and-tag-releases-of-the-programs.md) stays: `binaries.yml` builds the
   programs on `main` and on a tag only.

## Reason

- No workflow ran the Rust tests. A change that broke a test could reach `main` and a release.
- A test run is short. The user limited the release builds to `main` because they are slow.

## Consequences

- The job does not run the tests on Windows or on aarch64.
- The feature `test-x264` in this job does not put x264 in a release. Only `binaries.yml` makes a
  release.

## Evidence

- Local run, 2026-12-23: the steps of the job in a Debian 12 container with 4 CPU cores and Rust
  1.100.1. All 135 tests passed in each of 4 runs.
