# K9QQ — CI builds the programs for each target, and a version tag makes a GitHub release

**Status:** accepted, 2026-12-22 (user, with builds on `main` and not on each push). It is not absorbed: no normative
document covers the CI builds.

## Decision

1. The workflow `.github/workflows/binaries.yml` builds `gige-bridge` on a push to `main`, on a
   tag `v<version>` and on a manual run. It does not run for another branch or for a PR. Targets: Windows x86\_64, Linux x86\_64 (the laptop) and Linux aarch64
   (the LuckFox Aura and the RK3588 board).
2. **The version.** The program has the version of `Cargo.toml`. The SemVer forms are the forms of rule 1
   of project ADR-8VYF (`8VYF-semver-versions-change-notes-and-pinned-releases`, kit branch
   `dom/agents-and-adr-kit`, not yet on the default branch). A tag that is not `v` and the version of `Cargo.toml` fails the
   run. A build that is not from a tag adds `+g<commit>` to the names of its files only. The program
   does not change.
3. **Linux.** cargo-zigbuild links against glibc 2.31. A step fails the run when the program needs a
   newer glibc. Both Linux targets build on one x86\_64 runner.
4. **Windows.** The program builds natively for `x86_64-pc-windows-msvc`, with the C runtime linked
   in. Windows needs no Visual C++ runtime install.
5. **Files.** Each target gives one archive with the program, `LICENSE` and `README.md`: `.tar.gz`
   for Linux and `.zip` for Windows. `SHA256SUMS` lists the archives. Each run keeps the files as
   workflow artifacts for 14 days.
6. **Release.** A tag `v<version>` makes a GitHub release of this repository with the archives and
   `SHA256SUMS`. A version with `-alpha.N`, `-beta.N` or `-rc.N` makes a pre-release. Only the
   release job has write access, with the `GITHUB_TOKEN` of the run. The workflow uses no other
   secret and publishes to no other place. It never makes a tag.
7. The pinned tools: Rust 1.100.1, cargo-zigbuild 0.24.1 and zig 0.17.1 (`ziglang` on PyPI), and
   uv 0.13.7. Each action is pinned by its commit.

## Reason

- The user, in words: "set up github actions on the repo to build the (versioned) binaries".
- The builds are slow. The user, in words, 2026-12-22: "they should only be run on main. Otherwise we
  should do local builds".
- The test plan already uses one program for Windows, one for the laptop and one for the Aura, with
  a glibc floor. CI makes these programs the same way for each version.
- The person who pushes the tag decides the release. The tag check stops a release whose programs
  report another version.

## Consequences

- When the repository takes the versioning of the kit (project ADR-8VYF), `versions.yml`
  also checks the tag. The two checks agree.
- A program from a build that is not a tag reports the version of `Cargo.toml` with no commit. Only
  its file name shows the commit.
- A PR does not show that the program builds on Windows. Check it with a local build or a manual run
  before the merge.
- The archives do not hold the licence texts of the crates in the program.

## Evidence

- Local run, 2026-12-12: `cargo zigbuild --release --locked` for `aarch64-unknown-linux-gnu.2.31`
  and `x86_64-unknown-linux-gnu.2.31` with cargo-zigbuild 0.24.1 and zig 0.17.1. The newest glibc
  symbol of each program is `GLIBC_2.30`. The x86\_64 program prints `gige-bridge 0.1.0`.

## Alternatives rejected

- **The GNU Windows target with MinGW on Linux.** The MSVC build on a Windows runner also proves
  that the code builds on Windows itself.
- **Plain programs with no archive.** An archive keeps the execute bit and carries the licence.
- **A draft release.** The tag push is already the decision of the user.
