"""Compare the time of each picture of the ISP with the frame-start event of the CSI-2 receiver.

    python3 1KXF-isp-frame-start.py RECEIVER VIDEO COUNT

Run it on the Aura, with an IMX219 on CSI1 and no bridge. RECEIVER is the subdevice `rockchip-mipi-csi2` of CSI1.
VIDEO is the main path of the ISP. Set the formats first, as the script of ADR-1JD7 does. The receiver sends an
event at its frame-start interrupt. The kernel gives the event a CLOCK_MONOTONIC time, apart from the time of the
picture. The Aura does not sleep, so CLOCK_BOOTTIME and CLOCK_MONOTONIC are the same.
"""

import fcntl
import os
import re
import select
import statistics
import struct
import subprocess
import sys

FRAME_SYNC, SUBSCRIBE, DEQUEUE = 4, 0x4020565A, 0x80885659  # V4L2_EVENT_FRAME_SYNC, VIDIOC_*_EVENT

receiver, video, count = sys.argv[1:]
fd = os.open(receiver, os.O_RDWR | os.O_NONBLOCK)
fcntl.ioctl(fd, SUBSCRIBE, struct.pack("8I", FRAME_SYNC, *[0] * 7))
poll = select.poll()
poll.register(fd, select.POLLPRI)
command = ["v4l2-ctl", "-d", video, "--stream-mmap=4", f"--stream-count={count}", "--verbose"]
capture = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
os.set_blocking(capture.stdout.fileno(), False)
starts, text = [], b""
while capture.poll() is None:
    text += capture.stdout.read() or b""
    if poll.poll(200):
        event = bytearray(136)
        fcntl.ioctl(fd, DEQUEUE, event)
        seconds, nanoseconds = struct.unpack_from("qq", event, 80)
        starts.append(seconds * 1e6 + nanoseconds / 1e3)
text += capture.stdout.read() or b""
pictures = [float(t) * 1e6 for t in re.findall(r"ts: (\d+\.\d+)", text.decode())]
print(f"{len(pictures)} pictures, {len(starts)} frame-start events")
# The nearest event of each picture. The frames are 33 ms apart.
difference = [min((p - s for s in starts), key=abs) for p in pictures]
print(f"picture - event in us: median {statistics.median(difference):.1f}, "
      f"min {min(difference):.1f}, max {max(difference):.1f}, sd {statistics.pstdev(difference):.1f}")
