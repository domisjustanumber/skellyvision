"""Find how long Windows Firewall keeps the way open that one UDP packet of the receiver opened.

On the bridge device: `python3 4ZE9-firewall-pause.py send`. On the Windows computer, with a Python that no inbound rule names:
`python 4ZE9-firewall-pause.py receive <address of the device>`. All cases run at the same time, each on its own pair of ports.

- first: the receiver sends one packet. The first packet back comes after the pause.
- stream: packets come for 5 s, 20 each second. Then there is none for the pause. Then they come again.
- kept: as "first", but the receiver sends its packet again each 30 s.
- busy: 2 packets come each second for the time, with no pause. The receiver sends only its first packet.
- closed: the receiver sends nothing on this socket. It must get nothing, else the firewall does not block.
"""
import heapq
import select
import socket
import sys
import time

BASE, REPEATS, BURST, KEEP = 45100, 3, 10, 30
CASES = [
    (kind, pause)
    for kind, pauses in {
        "first": (30, 60, 90, 120, 300, 900),
        "stream": (30, 60, 90, 120, 300, 900),
        "kept": (300, 900),
        "busy": (300, 900),
    }.items()
    for pause in pauses
    for _ in range(REPEATS)
]
LONGEST = max(pause for _, pause in CASES)


def send():
    """Send to each receiver port at its times. The last port takes the numbers of the closed ports."""
    sockets = []
    for port in range(BASE, BASE + len(CASES) + 1):
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.bind(("", port))
        sockets.append(s)
    plan, waiting = [], set(sockets)  # plan: (time, number of the socket, address, text)
    end = time.monotonic() + LONGEST + 60
    while time.monotonic() < end and (waiting or plan):
        for s in select.select(list(waiting), [], [], 0.01)[0]:
            data, address = s.recvfrom(1000)
            now, i = time.monotonic(), sockets.index(s)
            waiting.discard(s)
            if i == len(CASES):
                for port in map(int, data.split()):
                    for k in range(BURST):
                        heapq.heappush(plan, (now + 1 + k * 0.1, i, (address[0], port), b"closed"))
                continue
            kind, pause = CASES[i]
            count, gap = {"stream": (100, 0.05), "busy": (pause * 2, 0.5)}.get(kind, (0, 0))
            for k in range(count):
                heapq.heappush(plan, (now + k * gap, i, address, b"before"))
            start = now + pause + (5 if kind == "stream" else 0)
            for k in range(BURST):
                heapq.heappush(plan, (start + k * 0.1, i, address, b"after"))
        while plan and plan[0][0] <= time.monotonic():
            _, i, address, text = heapq.heappop(plan)
            sockets[i].sendto(text, address)


def receive(device):
    """Open the way for each case, count what comes back, and print one line for each kind and pause."""
    sockets = [socket.socket(socket.AF_INET, socket.SOCK_DGRAM) for _ in range(len(CASES) + 1 + REPEATS)]
    for s in sockets:
        s.bind(("", 0))
    closed = sockets[len(CASES) + 1:]
    for i, s in enumerate(sockets[:len(CASES)]):
        s.sendto(b"open", (device, BASE + i))
    ports = " ".join(str(s.getsockname()[1]) for s in closed)
    sockets[len(CASES)].sendto(ports.encode(), (device, BASE + len(CASES)))
    got = {s: {b"before": 0, b"after": 0, b"closed": 0} for s in sockets}
    end, keep = time.monotonic() + LONGEST + 15, time.monotonic() + KEEP
    while time.monotonic() < end:
        for s in select.select(sockets, [], [], 1)[0]:
            got[s][s.recv(100)] += 1
        if time.monotonic() >= keep:
            keep += KEEP
            for i, s in enumerate(sockets[:len(CASES)]):
                if CASES[i][0] == "kept":
                    s.sendto(b"open", (device, BASE + i))
    print("closed ports, packets that came of", BURST, [got[s][b"closed"] for s in closed])
    for i in range(0, len(CASES), REPEATS):
        group = [got[s] for s in sockets[i:i + REPEATS]]
        print(*CASES[i], "s: before", [g[b"before"] for g in group], "after", [g[b"after"] for g in group])


if __name__ == "__main__":
    send() if sys.argv[1] == "send" else receive(sys.argv[2])
