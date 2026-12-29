"""Compare the ISP of an Aura that has an IMX219 on CSI1 with a calculation, and measure the black level and the timing.

    uv run --no-project --with numpy python SCRIPT PROGRAM SSH_ARGUMENT...

PROGRAM is the compiled `isp-parameters` program, for the board. The SSH_ARGUMENTs are the arguments of `ssh` that
reach the board, for example `-i KEY root@ADDRESS`. The bridge must not use CSI1. The node numbers are those of
the image 0.1.0+gcbb361d.
"""

import re
import subprocess
import sys

import numpy as np

SETUP = """set -e; mkdir -p /tmp/isp-check; cd /tmp/isp-check
S=/dev/csi1-sensor; I=/dev/v4l-subdev9; V=/dev/video31; F=width=1920,height=1080,code=0x3014
C=target=crop,left=0,top=0,width=1920,height=1080
v4l2-ctl -d $(readlink -f $S) --set-subdev-fmt pad=0,$F >&2
v4l2-ctl -d $I --set-subdev-fmt pad=0,$F >&2
v4l2-ctl -d $I --set-subdev-selection pad=0,$C >&2
v4l2-ctl -d $I --set-subdev-selection pad=2,$C >&2
v4l2-ctl -d $V --set-selection $C >&2
v4l2-ctl -d $V --set-fmt-video width=1920,height=1080,pixelformat=NV12 >&2
set_sensor() { v4l2-ctl -d $S -c $1; }
# Print one row of Y and one row of UV of the last picture.
picture() { ./isp-parameters /dev/video37 $V s.nv12 1 $* >&2
  dd if=s.nv12 bs=1920 skip=540 count=1 2>/dev/null; dd if=s.nv12 bs=1920 skip=1350 count=1 2>/dev/null; }
"""
IDENTITY = np.eye(3)
MATRIX = np.array([[1.9, -0.6, -0.3], [-0.4, 1.8, -0.4], [-0.1, -0.6, 1.7]])
INPUTS = [(300, 400, 200), (600, 640, 560), (120, 100, 140), (80, 72, 90), (900, 500, 700)]
SETTINGS = [(0, 1, 1, 0, IDENTITY), (256, 1, 1, 0, IDENTITY), (256, 1.65, 1.49, 0, IDENTITY),
            (256, 1.2, 1.3, 0, MATRIX), (256, 1.2, 1.3, 1, MATRIX)]


def board(script, **kw):
    return subprocess.run(["ssh", *sys.argv[2:], script], stdout=subprocess.PIPE, check=True, **kw).stdout


def arguments(black, red, blue, gamma, matrix):
    return " ".join(str(v) for v in (black, red, blue, gamma, *matrix.ravel()))


def rgb(data):
    """Give the mean RGB (BT.601, full range) of each picture that `picture` printed."""
    rows = np.frombuffer(data, np.uint8).reshape(-1, 2, 1920)[:, :, 400:1500].astype(float)
    y, u, v = rows[:, 0].mean(1), rows[:, 1, ::2].mean(1) - 128, rows[:, 1, 1::2].mean(1) - 128
    return np.stack([y + 1.402 * v, y - 0.344136 * u - 0.714136 * v, y + 1.772 * u], 1)


def model(value, black, red, blue, gamma, matrix):
    v = np.array(value) // 4 * 16.0  # the sensor sends the upper 8 of 10 bits; the ISP calculates with 12
    v = np.clip((v - black) * 4095 / (4095 - black) * [red, 1, blue], 0, 4095)
    v = np.clip(matrix @ v, 0, 4095) / 4095
    if gamma:
        v = np.where(v <= 0.0031308, 12.92 * v, 1.055 * np.maximum(v, 1e-9) ** (1 / 2.4) - 0.055)
    return 255 * v


board("mkdir -p /tmp/isp-check; cat > /tmp/isp-check/isp-parameters; chmod +x /tmp/isp-check/isp-parameters",
      input=open(sys.argv[1], "rb").read())
try:
    steps = [f"set_sensor test_pattern=2,red_pixel_value={r},green_red_pixel_value={g},green_blue_pixel_value={g},"
             f"blue_pixel_value={b}\n" + "\n".join(f"picture {arguments(*s)}" for s in SETTINGS) for r, g, b in INPUTS]
    got = rgb(board(SETUP + "\n".join(steps) + "\nset_sensor test_pattern=0"))
    want = np.array([model(i, *s) for i in INPUTS for s in SETTINGS])
    error = np.abs(got - want)
    print(f"solid colours: {len(got)} pictures, error mean {error.mean():.1f}, largest {error.max():.1f} of 255")

    for gain in (0, 111, 200):
        dark = rgb(board(f"{SETUP} set_sensor exposure=4,analogue_gain={gain}; "
                         f"picture {arguments(0, 1, 1, 0, IDENTITY)}; set_sensor exposure=1323,analogue_gain=111"))
        print(f"black level, gain code {gain}: {(dark[0] * 4095 / 255).round()} of 4095")

    log = board(f"{SETUP} v4l2-ctl -d $V --stream-mmap=4 --stream-count=1800 --verbose 2>&1").decode()
    seq, ts = np.array(re.findall(r"seq:\s*(\d+).*?ts: ([\d.]+)", log), float).T
    step = np.diff(ts) * 1e6
    print(f"timing: {len(ts)} pictures, {int((np.diff(seq) != 1).sum())} gaps, {1e6 / step.mean():.2f} fps, interval "
          f"sd {step.std():.1f} us, largest difference {np.abs(step - step.mean()).max():.0f} us")
finally:
    board("rm -r /tmp/isp-check")
