# Phase 1 test plan: Windows, laptop and LuckFox Aura

This plan tells you how to test the bridge on real cameras. Do the Windows tests first. Then do
the laptop tests, and then the LuckFox Aura tests. Each step tells you which output to send back.

Do not send camera frames or recordings, and do not put them in this repository. The `record`
command writes frames into the folder that you give. Keep that folder outside the repository.
Send only the JSON reports, `timing.csv` files and logs that this plan asks for.

The examples use the TEST-NET addresses 192.0.2.10 (bridge) and 192.0.2.20 (receiver). Use your
own addresses.

## 1. Get the program

Use one of these two methods:

- Build it: install Rust and libclang, then run `cargo build --release` in the repository. The
  program is `target/release/gige-bridge`.
- Use a prebuilt program from the project files: `gige-bridge.exe` for Windows,
  `gige-bridge-x86_64` for the laptop and `gige-bridge-aarch64` for the Aura. The two Linux programs need glibc 2.30 or newer. Make them executable
  with `chmod +x`.
- Build the Windows program on Linux: install the `x86_64-pc-windows-gnu` target of Rust and
  MinGW-w64, then run `cargo build --release --target x86_64-pc-windows-gnu`.

To read a camera, your user must be in the `video` group, or you must use `sudo`. The commands
`ip` and `tc` need `sudo`. The bridge itself does not need root.

## 2. Windows tests

Use Windows 10 22H2 or Windows 11 on x86\_64. Open PowerShell in the folder of `gige-bridge.exe`.
Close each other program that uses the cameras, for example the Camera app or SkellyCam.

### W1. List the cameras

Connect all the cameras. Run:

```powershell
.\gige-bridge.exe cameras > cameras-windows.json
```

Each camera has a `camera_id` of 4 hex digits, its MJPEG `modes`, and its exposure steps in
`exposure_us`. The ID stays the same while the camera stays on the same USB port. A camera that
another program uses shows an `error`.

Send back: `cameras-windows.json`.

### W2. Record from each camera alone

For each camera, run:

```powershell
.\gige-bridge.exe record --camera-id <id> --width 1280 --height 720 --fps 120 --frames 3600 --out C:\temp\rec-<id> > rec-<id>.json
```

Use a folder outside the repository. Send back: `rec-<id>.json` and `timing.csv` from the
folder. Do not send the frames.

In the report, `recovered_timestamps` and `fallback_timestamps` count the timestamp source of
the frames. Fallback timestamps only are normal before step W3.
`csi_frame_start_timestamps` counts the frames of a CSI camera.

### W3. Optional: turn on the UVC metadata

With the UVC metadata, Windows frames get the recovered timestamp (source 0). The metadata buffer
needs one registry value for each camera (verify). You need an administrator account for this
step.

1. In Device Manager, open the camera under **Cameras**. On the **Details** tab, select **Device
   instance path** and copy the value.
2. In Registry Editor, open
   `HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\DeviceClasses\{e5323777-f976-4f5b-9b55-b94699c46e44}`.
   Find the key whose name holds the device instance path, with `#` in place of `\`. Then open
   `#GLOBAL\Device Parameters` under it.
3. Add a DWORD value `MetadataBufferSizeInKB0` with the value 4.
4. Disconnect the camera and connect it again.
5. Do step W2 again for that camera.

Send back: the new JSON report and `timing.csv`. If the frames still have source 1, send the
bridge log too. The log tells if the metadata was there without the UVC header.

### W4. Run the bridge on Windows

Add the firewall rule for GVCP. Run this once, in PowerShell as administrator:

```powershell
New-NetFirewallRule -DisplayName "gige-bridge GVCP" -Direction Inbound -Protocol UDP -LocalPort 3956 -Action Allow
```

Copy `examples/bridge.toml` and set `camera_id` for each camera. Set `interface` to the name of
the network adapter, as `Get-NetAdapter` shows it, for example `"Ethernet"`. For a test on one
machine, set `gvcp_bind = "127.0.0.1"`. Then run:

```powershell
.\gige-bridge.exe check-net -i Ethernet > check-net-windows.txt
.\gige-bridge.exe run -c bridge.toml 2> bridge-windows.log
```

In a second PowerShell window, receive for 60 seconds:

```powershell
.\gige-bridge.exe rx --device 127.0.0.1 --seconds 60 > rx-windows.jsonl
```

For a test with a second PC, use the address of the bridge in place of 127.0.0.1. The stream ports
need no firewall rule on that PC ([ADR-RZB5](../decisions/entries/RZB5-the-receiver-opens-its-firewall-for-the-stream.md)).

Windows paces in userspace only. For jumbo packets, set **Jumbo Packet** to 9014 in the
properties of the network adapter.

Send back: `check-net-windows.txt`, `bridge-windows.log` and `rx-windows.jsonl`.

### W5. Unplug a camera

With two cameras streaming in step W4, disconnect one camera for 10 seconds. Then connect it to
the same USB port again. The other camera must keep streaming. The camera must stream again on
its channel.

Send back: `bridge-windows.log` and `rx-windows.jsonl` of this run.

## 3. Laptop tests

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

## 4. LuckFox Aura tests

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
sudo ip link set eth0 mtu 9000                           # only if the laptop and any switch accept jumbo frames
sudo tc qdisc replace dev eth0 root fq flow_limit 10000  # kernel pacing
```

Set the same MTU on the laptop interface. Run `check-net` again. It must show the MTU and
`qdisc: fq`.

If the kernel has no traffic control, the `tc` command fails. The stock LuckFox image is an example.
Then the bridge paces in userspace.

### U1. Check each USB 3.0 cable

Do this check for each cable and each camera on a USB 3.0 port, before step A3. You can also do it on
the laptop. A cable can have the correct link speed and still lose frames. The bridge log does not
show this loss ([ADR-41QJ](../decisions/entries/41QJ-usb-3-0-cables-that-lose-frames.md)).

1. Connect the camera with the cable. Stop each other program that uses the camera.
2. Read the link speed. For a camera on port `4-1`, run:

   ```sh
   cat /sys/bus/usb/devices/4-1/speed
   ```

   The value must be 5000 or more. If it is 480, turn the Type-C plug over and read the value again.
   The port name can change with the speed. If the value stays 480, use a different cable.
3. Record for 15 seconds at the highest frame rate that you will use. Set `--frames` to 15 times the
   frame rate. For example, at 120 fps:

   ```sh
   ./gige-bridge-aarch64 record --usb-port 4-1 --width 1920 --height 1080 --fps 120 \
     --exposure-us 4000 --frames 1800 > cable-1.json
   ```

   `sequence_gaps` must be 0. If you will use more than one mode, do this step for each mode.
4. If `sequence_gaps` is not 0, look for lost USB packets with the trace of the `uvcvideo` driver.
   Run these commands as root, with the same mode as in step 3:

   ```sh
   T=/sys/module/uvcvideo/parameters/trace
   OLD=$(cat $T)
   dmesg -n 1                    # keep the trace off the console
   cat /dev/kmsg > /tmp/usb-trace.log & K=$!
   sleep 1
   N=$(wc -l < /tmp/usb-trace.log)   # older messages, which do not count
   echo 0x80 > $T
   ./gige-bridge-aarch64 record --usb-port 4-1 --width 1920 --height 1080 --fps 120 \
     --exposure-us 4000 --frames 1800 > cable-1-trace.json
   echo $OLD > $T
   sleep 1
   kill $K
   tail -n +$((N+1)) /tmp/usb-trace.log | grep -c "isochronous frame lost"
   ```

   Lines with `USB isochronous frame lost (-71)` show that the USB link lost packets. Use
   a different cable, and do the check again from step 1. If there are gaps and no such lines, the
   cause is different. Send us the two files.

Send back: the link speed and the JSON report of each cable.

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

## 5. What to send back

| Step | Files |
| --- | --- |
| W1 | `cameras-windows.json` |
| W2 | JSON report and `timing.csv` of each recording |
| W3 | JSON report and `timing.csv` after the registry change (optional) |
| W4 | `check-net-windows.txt`, `bridge-windows.log`, `rx-windows.jsonl` |
| W5 | `bridge-windows.log`, `rx-windows.jsonl` |
| L1 | `cameras.json` |
| L2 | JSON report and `timing.csv` of each recording |
| L3 | `bridge-laptop.log`, `rx-laptop.jsonl` |
| A1 | `aura-system.txt` |
| U1 | Link speed and JSON report of each cable |
| A3 | JSON report and `timing.csv` of each recording |
| A4 | `bridge-aura.log`, `aura-top.txt`, `rx-aura.jsonl` |
| A5 | `bridge-aura-max.log`, `aura-top-max.txt`, `rx-aura-max.jsonl`, the camera modes |

## 6. Not in this build

- The LED test tool that measures the offset from the UVC timestamp to start of exposure (spec
  section 6). Until we have it, set `model_offset_ns = 0`.
- Generic segmentation offload (GSO) for the stream packets.
- The event channel and the event when a camera is lost.
- Tests on Windows and tests with kernel pacing (fq). The Windows program was built on Linux, and
  its tests could not run under Wine there. The first results on the Aura are in
  [ADR-R2Y4](../decisions/entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md).
