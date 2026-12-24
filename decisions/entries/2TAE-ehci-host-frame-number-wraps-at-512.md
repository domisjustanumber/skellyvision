# 2TAE — The host USB frame number wraps at 512 on the USB 2.0 host of the LuckFox Aura

**Status:** evidence, 2026-12-21 (first test of the bridge on a LuckFox Aura).

## Decision

This entry records a measurement and the correction that came from it:

- The `sof` field of the UVC metadata block is the host USB frame number. On the Aura it wraps at
  512. The frame number of the device wraps at 2048.
- `src/camera/uvc_clock.rs` compares only the low 8 bits of the two numbers. It takes the rest from
  the host time.
- The SOF method also needs a median distance of 1 frame or less between the device frame numbers
  and their fit. A device that counts in other units then uses the envelope method.

## Reason

The code used 2048 as the wrap of the two numbers. On the Aura, the fit broke at each wrap of the
host number. The recovered time then went back, and the bridge used the fallback timestamp.

## Consequences

- A constant difference of 128 frames or more between the two numbers is not visible to the SOF
  method.
- The first 24 frames of the stream still have the fallback timestamp, because the clock model
  needs 200 ms of samples.

## Evidence

Hardware: LuckFox Aura (RV1126B), stock LuckFox Buildroot 2025.02.6, kernel 6.1.141, host driver
`ehci-platform`. Camera: DECXIN, USB ID 1bcf:2cd1, on USB 2.0. Program: `gige-bridge` 0.1.0,
aarch64.

- A temporary build printed each metadata block of a recording of 960 frames. The host number went
  from 508 to 0 at each wrap. The largest device number was 2047. The temporary print is not kept.
- One recording for each version, with this command:
  `gige-bridge record --usb-port 1-1.1 --width 1280 --height 720 --fps 120 --exposure-us 4000 --gain 16 --frames <n> --out <folder>`.
  The script [`2TAE-timing-summary.py`](../scripts/2TAE-timing-summary.py) made the numbers from
  `timing.csv`:

| Version | Frames | Fallback timestamps | Standard deviation of the interval after frame 30 |
|---|---|---|---|
| Before | 1200 | 219 | 2.6024 ms |
| After | 2400 | 24, all in the first 24 frames | 0.0003 ms |

The interval shows how regular the timestamps are. It does not show the error against the true
start of exposure. The LED test must measure that error.

## Not repeated

- Do not use the wrap of one host controller for all hosts. In the simulation, wraps of 256, 512,
  1024 and 2048 give the same result.
