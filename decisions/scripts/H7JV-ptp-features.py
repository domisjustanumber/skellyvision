#!/usr/bin/env python3
"""Reads or sets the PTP features of a bridge over GVCP. Usage: ptpctl.py ADDRESS [on|off|watch SECONDS]"""
import socket, struct, sys, time
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.settimeout(2); req = 0
STATES = "- Initializing Faulty Disabled Listening PreMaster Master Passive Uncalibrated Slave".split()
def cmd(c, payload):
    global req; req = req % 65535 + 1
    s.sendto(struct.pack(">BBHHH", 0x42, 1, c, len(payload), req) + payload, (sys.argv[1], 3956))
    a = s.recv(1000); return struct.unpack(">H", a[:2])[0], a[8:]
def write(a, v): return cmd(0x82, struct.pack(">II", a, v))[0]
def read(a, n):
    st, d = cmd(0x84, struct.pack(">IHH", a, 0, n)); return d[4:] if st == 0 else st
def show():
    w = write(0x10084, 1); d = read(0x10080, 40)
    if isinstance(d, int): return f"no PTP registers, status {d:#06x}"
    on, _, state, servo, off, gm, me = struct.unpack(">IIIIqQQ", d)
    return f"enable {on} {STATES[state]:12} {'Locked' if servo else 'Unknown':8} offset {off} ns grandmaster {gm:016x} self {me:016x} latch {w:#x}"
a = sys.argv[2:] or ["show"]
if a[0] in ("on", "off"): print("write status", hex(write(0x10080, int(a[0] == "on"))))
print(show())
if a[0] == "watch":
    end = time.time() + float(a[1])
    while time.time() < end: time.sleep(1); print(time.strftime("%T"), show(), flush=True)
