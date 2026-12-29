"""The loss of the USB camera (channel 2) at a sudden change from dark to bright:  python SCRIPT ADDRESS REPEATS"""
import sys, time

import viva_genicam as vg
lost = []
with vg.connect_gige(vg.discover_ip(sys.argv[1], timeout_ms=2000)) as cam:
    cam.set_enum("SourceSelector", "Source2")
    def light(us, gain):
        cam.set("ExposureTime", str(us)); cam.set("Gain", str(gain))
    light(100.0, 16.0)
    cam.configure_chunks(["Timestamp"])
    with cam.stream(auto_packet_size=True, channel=2) as s:
        def take(seconds):
            end, r = time.monotonic() + seconds, []
            while time.monotonic() < end:
                f = s.next_frame(timeout_ms=1000); r.append((f.block_id, len(f.payload())))
            return r
        for _ in range(int(sys.argv[2])):
            small = take(2); light(8000.0, 255.0); big = take(2)
            ids = [small[-1][0]] + [b for b, _ in big]
            miss = [b - a - 1 for a, b in zip(ids, ids[1:])]
            lost.append(sum(miss))
            print("lost", lost[-1], "kB", round(small[-1][1] / 1e3), "->", round(big[-1][1] / 1e3), flush=True)
            light(100.0, 16.0)
print("total", sum(lost), "in", len(lost), "changes")
