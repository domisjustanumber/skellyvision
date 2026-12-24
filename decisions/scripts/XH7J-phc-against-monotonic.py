#!/usr/bin/env python3
"""Logs the PTP clock of the Aura against CLOCK_MONOTONIC each 0.5 s, on the Aura.

Usage: phc-against-monotonic.py SECONDS FILE

Each line has the monotonic time, the PTP time and the time that the read took, in ns. It keeps the
fastest of 20 reads. With CLOCK_REALTIME in place of the PTP clock, it gives the clocks of a laptop.
"""

import os
import sys
import time


def main():
    fd = os.open("/dev/ptp0", os.O_RDONLY)
    clock = ((~fd) << 3) | 3  # FD_TO_CLOCKID of the kernel
    now, mono = time.clock_gettime_ns, time.CLOCK_MONOTONIC
    end = time.monotonic() + float(sys.argv[1])
    with open(sys.argv[2], "w") as f:
        while time.monotonic() < end:
            reads = [(now(mono), now(clock), now(mono)) for _ in range(20)]
            a, p, c = min(reads, key=lambda r: r[2] - r[0])
            print((a + c) // 2, p, c - a, sep=",", file=f, flush=True)
            time.sleep(0.5)


if __name__ == "__main__":
    main()
