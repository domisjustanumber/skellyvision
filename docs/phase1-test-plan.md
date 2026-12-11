# Phase 1 test plan: laptop and LuckFox Aura

This plan tells you how to test the bridge on real cameras. Do the laptop tests first. Then do
the LuckFox Aura tests. Each step tells you which output to send back.

Do not send camera frames or recordings, and do not put them in this repository. The `record`
command writes frames into the folder that you give. Keep that folder outside the repository.
Send only the JSON reports, `timing.csv` files and logs that this plan asks for.

The examples use the TEST-NET addresses 192.0.2.10 (bridge) and 192.0.2.20 (receiver). Use your
own addresses.

## 1. Get the program

Use one of these two methods:

- Build it: install Rust and libclang, then run `cargo build --release` in the repository. The
  program is `target/release/gige-bridge`.
- Use a prebuilt program from the project files: `gige-bridge-x86_64` for the laptop and
  `gige-bridge-aarch64` for the Aura. Each one needs glibc 2.30 or newer. Make it executable
  with `chmod +x`.

To read a camera, your user must be in the `video` group, or you must use `sudo`. The commands
`ip` and `tc` need `sudo`. The bridge itself does not need root.

## 2. Laptop tests

### L1. List the cameras

Connect all the cameras. Run:

```sh
gige-bridge cameras > cameras.json
```

Send back: `cameras.json`. It shows the USB port, the product name, the USB speed, the video nodes,
the UVC clock frequency, the MJPEG modes and the exposure and gain ranges of each camera. Put a label on each camera with its USB port. The port, not
the device number, connects a camera to a channel.

### L2. Record from each camera alone

Do this for each camera model, and for each mode that you will use. Use a short, fixed exposure.
Point the camera at a scene with detail, because the JPEG size changes with the scene.

```sh
gige-bridge record --usb-port 1-1.1 --width 1280 --height 720 --fps 60 \
  --exposure-us 4000 --frames 600 --out ~/bridge-rec/ar0234-720p60 > ar0234-720p60.json
```

Send back, for each recording:

- The JSON report. It gives the measured frame rate, the sequence gaps, how many timestamps came
  from the UVC clock recovery, the frame interval jitter and the JPEG sizes.
- The `timing.csv` file from the output folder. It has no image data.

Look at these values in the report:

- `measured_fps` is near the mode rate, and `sequence_gaps` is 0.
- `fallback_timestamps` is 0 or near 0. A high number tells us that the camera does not send
  usable UVC clock data. Then the bridge uses the fallback timestamp.
- `mbit_s_at_p90` times the number of cameras is less than 900. If it is more, use a lower mode
  or a lower frame rate.

### L3. Run the bridge on the laptop

Copy `examples/bridge.toml` and change it for your cameras. For a test on one machine, set
`interface = "lo"` and `gvcp_bind = "127.0.0.1"`. Run the bridge in one terminal:

```sh
gige-bridge run -c bridge.toml 2> bridge-laptop.log
```

In a second terminal, receive for 60 seconds:

```sh
gige-bridge rx --device 127.0.0.1 --seconds 60 > rx-laptop.jsonl
```

Send back: `bridge-laptop.log` and `rx-laptop.jsonl`. The last line of `rx-laptop.jsonl` is the
summary. For each stream, look at `fps`, `incomplete`, `missing_blocks`, `ts_fallback` and
`exposure_to_arrival_ms`.

### L4. Optional: Aravis

Stock Aravis drops JPEG frames. To see the frames in the Aravis tools, build Aravis with the patch
in [patches/aravis](../patches/aravis/README.md). Then run:

```sh
LD_LIBRARY_PATH=build/src build/src/arv-camera-test-0.10 -n 127.0.0.1
```

Send back: the last 20 lines of the output.

## 3. LuckFox Aura tests

Connect the Aura to the laptop with one Ethernet cable. Give each end a fixed address. The
receiver in these tests is the laptop.

### A1. Check the board

Copy `gige-bridge-aarch64` to the board. Run:

```sh
uname -a > aura-system.txt
ldd --version | head -1 >> aura-system.txt
lsusb -t >> aura-system.txt
./gige-bridge-aarch64 check-net -i eth0 >> aura-system.txt
```

Send back: `aura-system.txt`. If the program does not start because glibc is too old, send the
error message.

### A2. Set up the network

Use these settings on the board. They are not permanent.

```sh
sudo ip link set eth0 mtu 9000          # only if the laptop and any switch accept jumbo frames
sudo tc qdisc replace dev eth0 root fq  # kernel pacing
```

Set the same MTU on the laptop interface. Run `check-net` again. It must show the MTU and
`qdisc: fq`.

### A3. Record on the board

Do step L2 again on the board, with the same cameras and modes. Use `--out` with a folder on the
board, for example in `/tmp`.

Send back: the JSON report and `timing.csv` of each recording. We compare them with the laptop
results.

### A4. Run the bridge on the board

Set `interface = "eth0"` in the config. On the board:

```sh
./gige-bridge-aarch64 run -c bridge.toml 2> bridge-aura.log
```

While it runs, on the board, record the processor load for 30 seconds:

```sh
top -b -d 5 -n 6 > aura-top.txt
```

On the laptop:

```sh
gige-bridge rx --device 192.0.2.10 --seconds 120 > rx-aura.jsonl
```

Send back: `bridge-aura.log`, `aura-top.txt` and `rx-aura.jsonl`.

### A5. Stress test

Connect all the cameras, up to 4. Set each camera to the highest mode that you plan to use. Do
step A4 again, and name the files `bridge-aura-max.log`, `aura-top-max.txt` and
`rx-aura-max.jsonl`.

Send back: the three files. Also tell us the mode of each camera.

## 4. What to send back

| Step | Files |
| --- | --- |
| L1 | `cameras.json` |
| L2 | JSON report and `timing.csv` of each recording |
| L3 | `bridge-laptop.log`, `rx-laptop.jsonl` |
| L4 | Last 20 lines of `arv-camera-test` (optional) |
| A1 | `aura-system.txt` |
| A3 | JSON report and `timing.csv` of each recording |
| A4 | `bridge-aura.log`, `aura-top.txt`, `rx-aura.jsonl` |
| A5 | `bridge-aura-max.log`, `aura-top-max.txt`, `rx-aura-max.jsonl`, the camera modes |

## 5. Not in this build

- The LED test tool that measures the offset from the UVC timestamp to start of exposure (spec
  section 6). Until we have it, set `model_offset_ns = 0`.
- Generic segmentation offload (GSO) for the stream packets.
- The event channel and the event when a camera is lost.
- Tests on real cameras, on the Aura, and with kernel pacing (fq). The test machine had no cameras
  and no `tc`.
