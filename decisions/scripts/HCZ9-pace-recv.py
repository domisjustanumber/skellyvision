"""Start channels 0 to 2 of a bridge and record the time at which this program gets each packet.

    python pace-recv.py ADDRESS SECONDS OUT [QP_MAX] [STAGGER_MS]

One process for each channel, so that one stream does not delay another. QP_MAX makes the H.264 images larger. The program
puts it back at the end. The records have the form of pace-tap.py, with the channel in the place of the port.
"""
import multiprocessing as mp, socket, struct, sys, time


def listen(ch, me, camera, source, seconds, out, pipe):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 64 << 20)
    s.bind((me, 0)); s.settimeout(0.5)
    s.sendto(b"\0" * 8, (camera, source))  # opens the firewall for the stream
    pipe.send(s.getsockname()[1]); pipe.recv()
    rows, buf, clock, end = [], bytearray(9000), time.perf_counter_ns, time.monotonic() + seconds
    add, get = rows.append, s.recv_into
    while time.monotonic() < end:
        try:
            for _ in range(200):
                n = get(buf); add((clock(), n, bytes(buf[:20])))
        except TimeoutError:
            pass
    with open(f"{out}.{ch}", "wb") as f:
        for t, n, h in rows:
            f.write(struct.pack("<QHH20s", t, ch, n, h))
    pipe.send(len(rows))


if __name__ == "__main__":
    import viva_genicam as vg
    address, seconds, out = sys.argv[1], float(sys.argv[2]), sys.argv[3]
    qp, stagger = int(sys.argv[4]) if len(sys.argv) > 4 else 0, float(sys.argv[5]) if len(sys.argv) > 5 else 0
    probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); probe.connect((address, 3956)); me = probe.getsockname()[0]; probe.close()
    be = lambda n: int(n).to_bytes(4, "big")
    with vg.connect_gige(vg.discover_ip(address, timeout_ms=3000)) as cam:
        old, jobs = {}, []
        for name, value in (("ExposureTime", "8000"), ("Gain", "255")):
            cam.set_enum("SourceSelector", "Source2"); cam.set(name, value)
        if qp:
            for ch in (0, 1):
                cam.set_enum("SourceSelector", f"Source{ch}")
                old[ch] = cam.get("BridgeEncoderQpMax"), cam.get("BridgeEncoderQpMin")
                cam.set("BridgeEncoderQpMin", "1"); cam.set("BridgeEncoderQpMax", str(qp))
        try:
            for ch in range(3):
                base = 0x0D00 + 0x40 * ch
                here, there = mp.Pipe()
                source = int.from_bytes(cam.read_register(base + 0x1C), "big")
                p = mp.Process(target=listen, args=(ch, me, address, source, seconds + 2, out, there)); p.start()
                port = here.recv()
                cam.write_register(base + 0x04, be(1500)); cam.write_register(base + 0x18, socket.inet_aton(me)); cam.write_register(base, be(port))
                jobs.append((ch, p, here))
            for _, _, pipe in jobs:
                pipe.send("go")
            for ch, _, _ in jobs:
                cam.set_enum("SourceSelector", f"Source{ch}"); cam.execute("AcquisitionStart", wait=False); time.sleep(stagger / 1000)
            time.sleep(seconds)
            for ch, _, _ in jobs:
                cam.set_enum("SourceSelector", f"Source{ch}"); cam.execute("AcquisitionStop", wait=False)
            for ch, p, pipe in jobs:
                print("channel", ch, pipe.recv(), "packets"); p.join(20)
                cam.write_register(0x0D00 + 0x40 * ch, be(0))
        finally:
            for ch, (high, low) in old.items():
                cam.set_enum("SourceSelector", f"Source{ch}"); cam.set("BridgeEncoderQpMax", str(high)); cam.set("BridgeEncoderQpMin", str(low))
