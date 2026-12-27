# K1FC — Detect the CSI sensor at boot

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q7 and Q16). Absorbed into
[`specs/phase2-csi.md#7-config`](../../specs/phase2-csi.md#7-config),
[`specs/phase2-csi.md#11-build-steps`](../../specs/phase2-csi.md#11-build-steps),
2026-12-27 (no PR yet).

## Decision

1. The device tree describes each sensor type on each CSI port, and each driver probes for its
   own chip. A change of camera on an Aura that is off needs no change of config.
2. Fallback: if VICAP does not start when a described sensor is missing, a boot script probes
   I2C, picks the device tree overlay, and reboots once, only when the camera type changed.
3. The bridge reads the model and the lanes from the driver. Cameras map to stream channels by
   CSI port.

## Reason

- The `mvcam` driver reads the model of a VEYE module at probe, so a change between VEYE modules
  needs no change of device tree. A change between a VEYE module and the OV9281 changes the
  driver and the I2C address.
