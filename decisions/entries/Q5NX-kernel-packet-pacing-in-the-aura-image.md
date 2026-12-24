# Q5NX — The LuckFox Aura image paces packets in the kernel with fq

**Status:** accepted, 2026-12-22 (user, after the one-hour run on the board). It is not absorbed: no normative
document covers the image of the Aura.

## Decision

1. The kernel of the image has `CONFIG_NET_SCHED=y` and `CONFIG_NET_SCH_FQ=y`. They are built in, not
   modules.
2. The start-up script `S45fq-pacing` sets fq on each interface with a name that starts with `eth` or
   `en`. It runs before a script that starts the bridge.
3. The script sets `flow_limit 10000`.
4. The script always exits with 0, and each `tc` call stops after 10 s. A board without fq starts,
   gets to `S98rauc-mark-good`, and streams with userspace pacing.
5. The image has iproute2, which gives `/sbin/tc`. The bridge reads the qdisc with `tc`.
6. After the build, CI compares `kernel.config`, `buildroot.config` and `uboot-ab.config` with the
   final `.config` files (`tools/check_image_config.py`). A lost kernel or Buildroot setting stops the
   job. A lost U-Boot setting gives a warning. CI also stops when the root file system does not have
   `tc`, the script or the program.

## Reason

- Section 8 of the [spec](../../specs/phase1-bridge.md#8-network-and-pacing) makes fq the primary
  pacing mechanism. The LuckFox kernel has no traffic control, so the bridge used userspace pacing.
- fq drops the packets of one socket above `flow_limit` (default 100), and UDP reports no error to the
  sender. One JPEG frame of more than approximately 150 kB has more than 100 packets of 1500 bytes.
  With kernel pacing, the bridge gives the full frame to the socket at once. With the higher limit,
  the send buffer of the socket fills first, and the bridge waits.
- Kconfig drops a fragment line with a missing dependency and prints nothing.

## Evidence

- The image of CI run 49614486727 (commit `35d87cc`): the kernel configuration in `boot.img` has
  `# CONFIG_NET_SCHED is not set`, `CONFIG_STMMAC_ETH=y` and each symbol that `kernel.config` had at
  that commit. The root file system has `/sbin/tc`, from iproute2 6.14.0.
- kconfiglib 14.1.0 read that configuration and the two new lines with the Kconfig files of the
  Rockchip kernel, branch `develop-6.1`, commit `77168c8d5ab82399f65a80e9f807b50ba37cf483` (6.1.172).
  Only `NET_SCHED`, `NET_SCH_FQ` and `NET_SCH_FIFO` changed, to `y`. Without the `NET_SCHED` line,
  `NET_SCH_FQ` stayed off. The LuckFox kernel is 6.1.141, and its source was not read.
- Code facts, same commit: `net/sched/sch_fq.c` `fq_enqueue` drops a packet when the flow has
  `flow_plimit` packets, and `fq_init` sets `flow_plimit` to 100.
- `tools/tests/test_aura_image.py` runs the script with a `tc` that works, fails or is missing.
- One hour on the board with the image and fq: no lost frame
  ([ADR-VB8K](VB8K-one-hour-of-the-aura-image-with-send-times.md)). No run compared `flow_limit 100` with
  `flow_limit 10000`.

## Alternatives rejected

- **`CONFIG_DEFAULT_FQ`.** It sets fq on each interface, also on Wi-Fi, and it keeps `flow_limit` at
  100.
- **fq as a module.** The image would then need a step that loads it.
- **The `tc` of BusyBox.** It cannot set fq options.

## Open work

See [open-work.md](../open-work.md).
