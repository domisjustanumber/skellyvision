# 6CQC — Windows maintenance stops a receiver for a moment, and its queue of 16 images is too short

**Status:** evidence, 2026-12-30 (measurement of an agent).

## Measurement

At the start of the automatic maintenance of Windows, a receiver of three streams lost 9 images of a camera with 120 fps. The
network lost no packet. The receiver program took no image for a moment, and the queue of viva-genicam was full.

One LuckFox Aura, image `0.1.0+g8f78fe8`, 2026-12-30, a direct 1 Gbit/s cable to a Windows 11 computer, viva-genicam 0.13.1. The
cameras and the settings were those of [ADR-A2N9](A2N9-the-aura-streams-three-cameras-for-eight-hours-with-no-loss.md). The script
`scripts/6CQC-maintenance.sh` made one run of 240 s with the two jobs. A run of 240 s before it had no job.

| Part of the run | Lost images | Highest load of the computer |
|---|---|---|
| No job, 240 s | 0 | 26 % |
| Disk snapshot (the task `PITRTask`), 48 s | 0 | 40 % |
| Automatic maintenance, 43 tasks at once, 170 s | 9, all of the USB camera, in the first second | 55 % |

- viva-genicam counted the 9 images as `frames_backpressure`. It counted no missing packet, and Windows counted no error of UDP
  and no discarded packet.
- The queue of a stream (`DELIVERY_CAPACITY`) holds 16 images. This is 0.13 s at 120 fps.
- The maintenance also used the disk fully to the end of the run, and no more images were lost.

## Limits

- One run. The other two streams lost no image, so the time that the program stood still is near the length of the queue.
- A larger loss occurred one time on this computer on the same day, when Windows started the snapshot and the maintenance in the same
  second. This run did not make that loss again.
- The receiver was a Python script. SkellyCam was not tested.
