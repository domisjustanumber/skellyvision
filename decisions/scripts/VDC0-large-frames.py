"""Counts the packets that fq drops when one frame has more packets than its flow_limit.

Runs on a computer that is connected to the board by Ethernet, with viva-genicam installed. The bridge
runs on the board (SSH access as root) with a replay source, one camera and 30 fps.

Usage: large-frames.py <board address> <large|small> <seconds> <flow_limit> [<flow_limit> ...]
"""

import re
import subprocess
import sys
import time

import viva_genicam as vg

BOARD, NAME, SECONDS, LIMITS = sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4:]


def board(command: str) -> str:
    return subprocess.run(
        ["ssh", "-o", "BatchMode=yes", f"root@{BOARD}", command],
        capture_output=True, text=True, check=True, stdin=subprocess.DEVNULL,
    ).stdout


def fq_counters() -> tuple[int, int, int]:
    text = board("tc -s qdisc show dev eth0")
    sent, dropped = re.search(r"Sent \d+ bytes (\d+) pkt \(dropped (\d+)", text).groups()
    limit = re.search(r"flow_limit (\d+)p", text).group(1)
    return int(sent), int(dropped), int(limit)


for limit in LIMITS:
    board(f"tc qdisc replace dev eth0 root fq flow_limit {limit}")
    with vg.connect_gige(vg.discover_ip(BOARD, timeout_ms=2000)) as camera:
        sent0, dropped0, real = fq_counters()
        assert real == int(limit)
        # No resend: the numbers show what fq lost, not what the bridge repaired.
        with camera.stream(auto_packet_size=True, resend=False, deliver_incomplete=True) as frames:
            end = time.monotonic() + SECONDS
            while time.monotonic() < end:
                frames.next_frame(timeout_ms=1000)
            s = frames.stats()
        sent1, dropped1, _ = fq_counters()
    print(
        f"{NAME} flow_limit {limit}: fq sent {sent1 - sent0}, dropped {dropped1 - dropped0}; "
        f"frames complete {s.frames_complete}, incomplete {s.frames_incomplete}, "
        f"missed {s.frames_missed}; packets missing {s.packets_missing}; {s.avg_mbps:.0f} Mbit/s",
        flush=True,
    )
