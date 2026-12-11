# Aravis patch for JPEG payloads

Aravis 0.10 does not accept the GigE Vision 2.0 JPEG payload type. It drops each JPEG frame that
the bridge sends. The patch in this folder adds JPEG to the stream receiver of Aravis. Use it to
test the bridge with the Aravis tools until Aravis accepts JPEG.

- Patch: [0001-gvstream-accept-the-GEV-2.0-JPEG-payload-type.patch](0001-gvstream-accept-the-GEV-2.0-JPEG-payload-type.patch)
- Base: Aravis commit `6f0a4cea14b6d055c88e41f32ad33fbe46efe8fa` on the main branch (verify the
  current main before you send the patch upstream).
- Licence: the patch changes Aravis source, so the patch is under the licence of Aravis,
  [LGPL-2.1-or-later](../../LICENSES/aravis-LGPL-2.1.txt). The bridge code does not use this patch.

## What the patch does

- The receiver accepts a leader with payload type JPEG (0x0006) and JPEG with chunks (0x4006).
- The buffer gets one part. The data type of the part is JPEG. Width and height are 0, because
  the JPEG stream holds them.
- The pixel format of the part is the data format field of the leader.
- With chunks, the JPEG stream is the first chunk. The part size is the size of that chunk. The
  chunk has 0 to 3 zero bytes after the JPEG end marker, because each chunk length is a multiple
  of 4. JPEG decoders ignore these bytes.

## Build Aravis with the patch

```sh
git clone https://github.com/AravisProject/aravis.git
cd aravis
git checkout 6f0a4cea14b6d055c88e41f32ad33fbe46efe8fa
git am /path/to/gige-camera-bridge/patches/aravis/0001-gvstream-accept-the-GEV-2.0-JPEG-payload-type.patch
meson setup build -Dviewer=disabled -Dgst-plugin=disabled -Dusb=disabled -Dintrospection=disabled -Dtests=false
ninja -C build
LD_LIBRARY_PATH=build/src build/src/arv-camera-test-0.10 -n <bridge IP>
```

## Test result on the replay source

The bridge sent two streams from recorded JPEG files on the loopback interface: 1280x720 at
60 fps and 640x480 at 30 fps. A small test program, linked to the patched Aravis, got these
results:

- Stock Aravis: 0 frames. Each frame is a failure.
- Patched Aravis, chunks off and chunks on: each frame complete, with no missing packets.
- The part data type is JPEG. Each frame starts with the JPEG start marker.
- The chunk timestamp is equal to the buffer timestamp. The mean frame interval is
  16.667 ms and 33.333 ms.
- A saved frame is equal, byte for byte, to one of the source files.

Not tested: the resend path of Aravis with packet loss, because the test machine has no tool to
drop packets on the loopback interface.
