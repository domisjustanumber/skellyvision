"""Raise the data rate of three streams of a bridge until images are lost, and show at which end.

    python SCRIPT ADDRESS SECONDS OUT_PREFIX MBPS...        (BOARD_KEY is the SSH key file)

Channels 0 and 1 are CSI cameras (H.264), channel 2 is a USB camera (JPEG). For each value, both encoders get this limit and
all of the QP range, and all three streams run for SECONDS. The USB camera has an exposure of 8 ms and the full gain. At the
end, each setting gets its first value back. With CSI_GAIN=1 the CSI cameras also have the full gain, for more noise and larger
images. With LIMIT_OFF=1 the throughput limit of the bridge is off.
CHANNELS=0 streams only channel 0, and so on. A loss has one of these places:
- src: a long step of the time stamp with no missing block ID: the camera or the capture of the board.
- drop: `BridgeFramesDropped`: the send queue of the bridge was full.
- net: a missing block ID that the bridge did not drop, or an image with missing packets. `sent` and `got` are the packets
  that the network drivers of the board and of this computer counted. When they are equal, this computer lost the packets.
"""
import json, os, subprocess, sys, threading, time
import psutil
import viva_genicam as vg

address, seconds, out, rates = sys.argv[1], float(sys.argv[2]), sys.argv[3], [int(x) for x in sys.argv[4:]]
SSH = ["ssh", "-i", os.environ["BOARD_KEY"], "-o", "BatchMode=yes", "root@" + address]
FIELDS = ("frames_complete", "frames_incomplete", "frames_lost", "packets_missing", "resend_requested", "resend_recovered")
ACTIVE = [int(c) for c in os.environ.get("CHANNELS", "012")]
ENCODER = ("BridgeEncoderQpMin", "BridgeEncoderQpMax", "BridgeEncoderMaxBitrate")
COUNT = ("BridgeFramesCaptured", "BridgeFramesSent", "BridgeFramesDropped")
nic = next(n for n, a in psutil.net_if_addrs().items() if any(x.address.startswith("169.254.") for x in a) and psutil.net_if_stats()[n].speed == 1000)
BOARD = r'''
import glob,json,os,sys,time
pid=os.popen("pidof gige-bridge").read().split()[0]; end=time.time()+float(sys.argv[1])
def cpu(): return [list(map(int,l.split()[1:9])) for l in open("/proc/stat") if l.startswith("cpu")]
def th():
    r={}
    for p in glob.glob(f"/proc/{pid}/task/*/stat"):
        try: v=open(p).read().rsplit(")",1)
        except OSError: continue
        n=v[0].split("(",1)[1]
        for k,x in ((n,v[1].split()[11:13]),(n+" kernel",v[1].split()[12:13])): r[k]=r.get(k,0)+sum(map(int,x))
    return r
def tx(): return {k:int(open("/sys/class/net/eth0/statistics/"+k).read()) for k in ("tx_packets","tx_dropped","tx_errors")}
a,b,t,n=cpu(),th(),time.time(),tx(); print("ready",flush=True); heat=0; low=9e9
while time.time()<end:
    time.sleep(1); heat=max(heat,max(int(open(z).read()) for z in glob.glob("/sys/class/thermal/thermal_zone*/temp"))/1000)
    low=min(low,int(next(l for l in open("/proc/meminfo") if l.startswith("MemAvail")).split()[1])/1024)
c,d,s,m=cpu(),th(),time.time()-t,tx()
busy=[round(100*(1-(y[3]+y[4]-x[3]-x[4])/max(1,sum(y)-sum(x)))) for x,y in zip(a,c)]
print(json.dumps({"cores_busy":busy,"threads":{k:round((v-b.get(k,0))/s) for k,v in sorted(d.items(),key=lambda x:-x[1]) if (v-b.get(k,0))/s>2},"heat":heat,"free_mb":round(low),"tx":{k:m[k]-n[k] for k in m}}))
'''


def read(ch, s, n, count, stop):
    last, period, steps = None, None, []
    try:
        while not stop.is_set():
            try:
                f = s.next_frame(timeout_ms=1000)
            except vg.TransportError as e:
                if "timeout" not in str(e):
                    raise
                n["timeouts"] += count.is_set()
                last = None
                continue
            now = f.block_id, int.from_bytes(f.chunks[0xB000_0002], "big")
            if last:
                ids, step = now[0] - last[0] - 1, now[1] - last[1]
                if period is None:
                    steps.append(step)
                    period = sorted(steps)[len(steps) // 2] if len(steps) >= 60 else None
                elif count.is_set() and ids > 0:
                    n["ids"] += ids; n["when"].append((round(time.time(), 1), "id", ids))
                elif count.is_set() and step > 1.5 * period:
                    n["src"] += round(step / period) - 1; n["when"].append((round(time.time(), 1), "src", round(step / period) - 1))
            last = now
            if count.is_set():
                n["images"] += 1; n["bytes"] += len(f.payload())
        n["stats"] = {k: getattr(s.stats(), k) for k in FIELDS}
    except Exception as e:
        n["error"] = repr(e)


def counts(cam):
    r = {}
    for ch in range(3):
        cam.set_enum("SourceSelector", f"Source{ch}")
        r[ch] = [cam.get_integer(k) for k in COUNT]
    return r


def run(cam, mbps):
    for ch in (0, 1):
        cam.set_enum("SourceSelector", f"Source{ch}")
        cam.set("BridgeEncoderQpMin", "1"); cam.set("BridgeEncoderQpMax", "51"); cam.set("BridgeEncoderMaxBitrate", str(mbps * 1_000_000))
    streams, found, count, stop, load = {}, {}, threading.Event(), threading.Event(), []
    for ch in ACTIVE:
        cam.set_enum("SourceSelector", f"Source{ch}"); cam.configure_chunks(["Timestamp"])
        streams[ch] = cam.stream(auto_packet_size=True, channel=ch); streams[ch].__enter__()
        found[ch] = {"images": 0, "bytes": 0, "ids": 0, "src": 0, "timeouts": 0, "error": "", "when": []}
    threads = [threading.Thread(target=read, args=(c, s, found[c], count, stop)) for c, s in streams.items()]
    [t.start() for t in threads]
    time.sleep(4)
    p = subprocess.Popen(SSH + ["python3", "-", str(seconds)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    p.stdin.write(BOARD); p.stdin.close(); p.stdout.readline()
    first, net = counts(cam), psutil.net_io_counters(pernic=True)[nic]
    count.set(); t0 = time.monotonic(); psutil.cpu_percent()
    while time.monotonic() - t0 < seconds:
        load.append((round(time.time(), 1), psutil.cpu_percent(1)))
    count.clear(); took = time.monotonic() - t0
    net2, second = psutil.net_io_counters(pernic=True)[nic], counts(cam)
    board = json.loads(p.stdout.read()); board["order"] = "kernel: the part in system calls"; stop.set(); [t.join() for t in threads]
    for ch, s in streams.items():
        cam.set_enum("SourceSelector", f"Source{ch}"); s.__exit__(None, None, None)
    row = {"mbps_limit": mbps, "seconds": took, "board": board, "pc": load, "ch": found,
           "nic": {k: getattr(net2, k) - getattr(net, k) for k in ("packets_recv", "errin", "dropin")},
           "bridge": {c: dict(zip(("captured", "sent", "dropped"), (b - a for a, b in zip(first[c], second[c])))) for c in first}}
    text = f"limit {mbps:3} | total {sum(n['bytes'] for n in found.values()) * 8e-6 / took:5.0f} Mbit/s |"
    for c, n in found.items():
        text += f" ch{c} {n['bytes'] * 8e-6 / took:4.0f} Mbit/s src {n['src']} drop {row['bridge'][c]['dropped']} ids {n['ids']} {n.get('stats')} {n['error']}|"
    print(text.replace("frames_", "f_").replace("resend_", "r_"))
    print("   board", json.dumps(board), "| pc nic", row["nic"], "| pc cpu mean", round(sum(x for _, x in load) / len(load)), "max", max(x for _, x in load), flush=True)
    return row


rows = []
with vg.connect_gige(vg.discover_ip(address, timeout_ms=2000)) as cam:
    old = {}
    for ch in range(3):
        cam.set_enum("SourceSelector", f"Source{ch}")
        old[ch] = {k: cam.get(k) for k in (ENCODER + ("Gain",) if ch < 2 else ("ExposureTime", "Gain"))}
    print("before", old, "limit", cam.get("DeviceLinkThroughputLimit"), "packet", cam.get("GevSCPSPacketSize"), "nic", psutil.net_if_stats()[nic])
    try:
        cam.set("ExposureTime", "8000.0"); cam.set("Gain", "255.0")
        if os.environ.get("CSI_GAIN"):
            for ch in (0, 1):
                cam.set_enum("SourceSelector", f"Source{ch}"); cam.set("Gain", cam.get("GainMaxReg"))
        if os.environ.get("LIMIT_OFF"):
            cam.set_enum("DeviceLinkThroughputLimitMode", "Off")
        for m in rates:
            rows.append(run(cam, m)); json.dump(rows, open(out + ".json", "w"))
    finally:
        cam.set_enum("DeviceLinkThroughputLimitMode", "On")
        for ch, v in old.items():
            cam.set_enum("SourceSelector", f"Source{ch}")
            if ch < 2:
                cam.set("BridgeEncoderQpMin", "1")
            for k in reversed(v):
                cam.set(k, v[k])
        for ch in old:
            cam.set_enum("SourceSelector", f"Source{ch}"); print("after", ch, {k: cam.get(k) for k in old[ch]} == old[ch], {k: cam.get(k) for k in old[ch]})
