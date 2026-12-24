# 78A4 — The Aura image builds from nothing on Windows with Docker Desktop in 53 minutes

**Status:** evidence, 2026-12-23 (a test of the local build of [ADR-K9QQ](K9QQ-ci-builds-and-tag-releases-of-the-programs.md) on Windows).

## Decision

This entry holds a measurement. It decides nothing.

## Evidence

One run of `tools\build-aura-image.cmd` at commit `c371407`, on Windows 11 with Docker Desktop (engine
29.10.2). Docker had 28 CPUs and 33 GB of memory. No earlier files were there. Another agent session made
the run and sent the summary. Other work ran on the computer during the build.

| Step | Time |
|---|---|
| Program | 2 min |
| Build container | 1 min |
| Download of the SDK | 3.5 min |
| Extract and copy | 1 min |
| All parts of the image | 45 min |
| Pack, check and sign | less than 10 s |

- The exit code was 0. `sha256sum -c` passed for `update.img` (154 MB) and `bundle.raucb` (144 MB).
- `rauc info` accepted the signature of the bundle with the certificate of the build.
- The Docker volume then held 37.5 GB.

## Consequences

- The Windows route needs no Linux system in WSL.
- No board started this image. It was not compared with an image from a Linux computer.

## Open work

None.
