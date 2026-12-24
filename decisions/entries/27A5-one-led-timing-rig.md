# 27A5 — The timing rig: one LED on a PWM of the Aura, and strobe wires

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q23r to Q26r, after an independent
review). Stays accepted: [`specs/phase2-csi.md`](../../specs/phase2-csi.md) states its rules, and that spec is not in the normative documents of `kit.toml` yet ([open work](../open-work.md)).

## Decision

1. One LED gives a pulse of about 1 µs at a period a little off the frame period. Over a few
   thousand frames, the brightness of the LED against (pulse time − frame stamp) gives the start
   and the end of exposure against the stamp, and the jitter of the stamp.
2. The PWM block of the Aura drives the LED. The bridge locks it to CLOCK\_MONOTONIC with clock
   reads before and after the enable write, closed by a read of the pin. The fallback is mmap'd
   GPIO register writes with a read of the pin, on an isolated core at SCHED\_FIFO.
3. Parts: one red AlInGaP LED, one logic-level MOSFET, one resistor, and a loopback wire from the
   LED drive to a GPIO input.
4. Each CSI camera with a strobe output sends it to a GPIO input, as a check of each frame. The
   rig checks the strobe of each model once.
5. USB cameras are measured on the Aura, and their offsets are used again on Windows and the
   laptop. This replaces the USB microcontroller of the LED test tool of Phase 1.
6. In Phase 3 the same PWM drives the trigger and the LED.

## Reason

- The goals are the least hardware and the tightest timing (user, 2026-12-15).
- The Aura GPIO driver writes lines one at a time, and a clock read can end before a pin
  changes, so a counter of 16 LEDs cannot show one time.
- A clock over USB matches the host clock only to within milliseconds.

## Alternatives rejected

- **16 LEDs: a running light and a Gray-code counter.** The review above.
- **A microcontroller on the laptop.** The USB clock error.
