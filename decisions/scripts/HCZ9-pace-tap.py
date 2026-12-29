"""Record the time of each packet that this computer sends from its GVSP streams. Runs on the Aura, as root.

    python3 pace-tap.py INTERFACE SECONDS OUT

The kernel puts each packet with its time into a ring in memory, after the fq qdisc, when it gives the packet to the
network driver. This program sleeps until the end, so it does not take processor time from the bridge. One record for
each packet: CLOCK_REALTIME ns, source port, UDP payload length, the 20 bytes of the GVSP header.
"""
import ctypes, mmap, socket, struct, sys, time
iface, seconds, out = sys.argv[1], float(sys.argv[2]), sys.argv[3]
SOL_PACKET, RX_RING, STATISTICS, VERSION, ATTACH_FILTER = 263, 5, 6, 10, 26
FRAME, BLOCK, BLOCKS = 128, 65536, 2560  # 1.3 million packets
s = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, 0)
# BPF: keep the first 62 bytes of a packet that goes out (packet type 4), drop each other packet.
code = [(0x28, 0, 0, 0xFFFFF004), (0x15, 0, 1, 4), (0x06, 0, 0, 62), (0x06, 0, 0, 0)]
prog = ctypes.create_string_buffer(b"".join(struct.pack("HBBI", *c) for c in code))
s.setsockopt(socket.SOL_SOCKET, ATTACH_FILTER, struct.pack("HL", len(code), ctypes.addressof(prog)))
s.setsockopt(SOL_PACKET, VERSION, 1)
s.setsockopt(SOL_PACKET, RX_RING, struct.pack("IIII", BLOCK, BLOCKS, FRAME, BLOCK // FRAME * BLOCKS))
ring = mmap.mmap(s.fileno(), BLOCK * BLOCKS)
s.bind((iface, 3)); time.sleep(seconds)
lost = struct.unpack("II", s.getsockopt(SOL_PACKET, STATISTICS, 8))[1]
n = seen = 0
with open(out, "wb") as f:
    for at in range(0, BLOCK * BLOCKS, FRAME):
        status, _, size, mac, _, sec, ns = struct.unpack_from("IIIHHII", ring, at)
        if not status & 1:
            break
        seen += 1; d = ring[at + mac:at + mac + size]
        if len(d) == 62 and d[12:14] == b"\x08\x00" and d[23] == 17 and d[14] == 0x45 and d[46] & 0x80:
            port, _, length = struct.unpack("!HHH", d[34:40])
            f.write(struct.pack("<QHH20s", sec * 10**9 + ns, port, length - 8, d[42:62])); n += 1
print(f"{n} stream packets of {seen} recorded, {lost} lost by the recorder")
