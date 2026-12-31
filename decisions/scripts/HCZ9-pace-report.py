"""Report how the packets of the streams are spread in time.

    python pace-report.py BOARD_FILE [PC_FILE_PREFIX]
"""
import sys, os, numpy as np
R = np.dtype([("t", "<u8"), ("s", "<u2"), ("n", "<u2"), ("h", "V20")])
WIRE = 66  # bytes of Ethernet (preamble, header, FCS, gap), IP and UDP for each packet
LINE = 1e9 / 8 / 1e9  # bytes/ns of a 1 Gbit/s link

def load(path):
    a = np.fromfile(path, R); h = a["h"].tobytes(); raw = np.frombuffer(h, "u1").reshape(-1, 20)
    block = raw[:, 8:16].copy().view(">u8")[:, 0].astype("i8"); pid = raw[:, 16:20].copy().view(">u4")[:, 0].astype("i8")
    o = np.argsort(a["t"], kind="stable")
    return {"t": a["t"].astype("i8")[o], "s": a["s"].astype("i8")[o], "n": a["n"].astype("i8")[o] + WIRE, "b": block[o], "p": pid[o]}

def pick(d, m): return {k: v[m] for k, v in d.items()}
def q(x, k=1.0, f="{:.2f}"): return " / ".join(f.format(v * k) for v in (np.median(x), np.percentile(x, 99), x.max()))

def peak(t, n, w):
    c = np.concatenate(([0], np.cumsum(n))); end = np.searchsorted(t, t + w, "left")
    return (c[end] - c[np.arange(len(t))]) * 8 / w * 1000  # Mbit/s, from each packet on

def runs(t, n):
    """Packets back to back: the gap to the packet before is at most 1.5 times its time on the wire."""
    near = np.diff(t) <= 1.5 * n[1:] / LINE; best = cur = 1; out = []
    for x in near:
        if x: cur += 1
        else: out.append(cur); cur = 1
    return np.array(out + [cur])

def frames(d):
    k = np.flatnonzero(np.diff(d["b"])) + 1; first = np.concatenate(([0], k)); last = np.concatenate((k, [len(d["b"])])) - 1
    ok = slice(5, -5)  # not the start and the end of a run
    return d["t"][first][ok], d["t"][last][ok], np.add.reduceat(d["n"], first)[ok], (last - first + 1)[ok]

def side(name, d):
    print(f"\n=== {name}: median / 99th percentile / max"); starts = {}; rates = {}
    for s in np.unique(d["s"]):
        x = pick(d, d["s"] == s)
        if len(x["t"]) < 1000: continue
        a, b, size, count = frames(x); iv = np.median(np.diff(a)); starts[s] = (a, b); rates[s] = size / np.maximum(b - a, 1) * 8000
        print(f"stream {s}: {len(a)} images, interval {iv/1e6:.3f} ms, {q(size, 1e-3, '{:.0f}')} kB, {np.median(count):.0f} packets, mean {x['n'].sum()*8000/(x['t'][-1]-x['t'][0]):.0f} Mbit/s")
        print(f"   one image spreads over {q(b-a, 1e-6)} ms ({np.median(b-a)/iv*100:.0f} % of the interval), shortest {(b-a).min()/1e6:.2f} ms")
        print(f"   complete images {q(np.diff(b), 1e-6)} ms apart, least {np.diff(b).min()/1e6:.2f} ms")
        print(f"   packets back to back {q(runs(x['t'], x['n']), 1, '{:.0f}')};  peak Mbit/s in 0.1 ms {q(peak(x['t'], x['n'], 100_000), 1, '{:.0f}')}, in 1 ms {q(peak(x['t'], x['n'], 1_000_000), 1, '{:.0f}')}")
    keep = pick(d, np.isin(d["s"], list(starts)))
    print(f"all streams: packets back to back {q(runs(keep['t'], keep['n']), 1, '{:.0f}')};  peak Mbit/s in 0.1 ms {q(peak(keep['t'], keep['n'], 100_000), 1, '{:.0f}')}, in 1 ms {q(peak(keep['t'], keep['n'], 1_000_000), 1, '{:.0f}')}, mean {keep['n'].sum()*8000/(keep['t'][-1]-keep['t'][0]):.0f}")
    grid = np.arange(max(a[0] for a, _ in starts.values()), min(b[-1] for _, b in starts.values()), 50_000); on = np.zeros(len(grid), int); total = np.zeros(len(grid))
    for s, (a, b) in starts.items():
        i = np.searchsorted(a, grid, "right") - 1; m = (i >= 0) & (grid <= b[np.maximum(i, 0)]); on += m; total += np.where(m, rates[s][np.maximum(i, 0)], 0)
    r = runs(keep["t"], keep["n"]); mins = (keep["t"][-1] - keep["t"][0]) / 6e10
    print("runs back to back for each minute:", ", ".join(f"{k}+ packets {(r >= k).sum()/mins:.0f}" for k in (4, 8, 16, 32)))
    print("share of the time with 0, 1, 2 .. streams sending:", [round(float((on == k).mean()), 3) for k in range(len(starts) + 1)], f" sum of the pacing rates {q(total, 1, '{:.0f}')} Mbit/s")
    ks = list(starts)
    for i in range(len(ks)):
        for j in range(i + 1, len(ks)):
            a, b = starts[ks[i]][0], starts[ks[j]][0]; at = np.clip(np.searchsorted(b, a), 1, len(b) - 1); off = np.minimum(np.abs(b[at] - a), np.abs(a - b[at - 1])) / 1e6
            print(f"starts of {ks[i]} and {ks[j]}: at the run's start {off[:50].mean():.2f} ms apart, at its end {off[-50:].mean():.2f} ms, nearest {off.min():.3f} ms, under 0.5 ms in {(off < .5).mean()*100:.0f} % of the images")
    return starts

if __name__ == "__main__":
    board = load(sys.argv[1]); side("leaving the board", board)
    if len(sys.argv) > 2:
        parts = [load(f"{sys.argv[2]}.{c}") for c in range(3) if os.path.exists(f"{sys.argv[2]}.{c}")]
        pc = {k: np.concatenate([p[k] for p in parts]) for k in parts[0]}; o = np.argsort(pc["t"], kind="stable"); pc = pick(pc, o)
        side("reaching the program on the PC", pc)
        print("\n=== the same packets on both sides: the way from the board to the program")
        ends = lambda d, c: set(zip(d["b"][d["s"] == c].tolist(), d["p"][d["s"] == c].tolist(), d["n"][d["s"] == c].tolist()))
        for ch in sorted(set(pc["s"])):
            port = max(set(board["s"]), key=lambda c: len(ends(board, c) & ends(pc, ch)))
            x, y = pick(board, board["s"] == port), pick(pc, pc["s"] == ch)
            kx, ky = x["b"] * 100_000 + x["p"], y["b"] * 100_000 + y["p"]; _, i, j = np.intersect1d(kx, ky, return_indices=True)
            dt = (y["t"][j] - x["t"][i]).astype(float); at = x["t"][i] - x["t"][i].min(); order = np.argsort(at); lag = dt[order]
            w = np.array([lag[k:k + 5000].min() for k in range(0, len(lag), 5000)]); lag -= np.repeat(w, 5000)[:len(lag)]  # two clocks: the shortest way of each part is 0
            print(f"channel {ch}: {len(i)} of {len(kx)} packets matched; longer than the shortest way by {q(lag, 1e-3, '{:.0f}')} us, over 1 ms {(lag > 1e6).sum()}, over 5 ms {(lag > 5e6).sum()} packets")
