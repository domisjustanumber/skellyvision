# R3P5 — The bridge shows the temperature and the analogue inputs of the board

**Status:** accepted, 2026-12-28 (user). Absorbed into
[`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml),
2026-12-28 (no PR yet).

## Decision

1. The bridge reads the sensors of the board from the sysfs of Linux. It uses no library of Rockchip.
2. `DeviceTemperature`, the name of the SFNC, is the temperature of the main chip in degrees Celsius.
3. `BridgeAnalogInputSelector` selects an analogue input, and `BridgeAnalogInputVoltage` gives its voltage.
4. A device has these features only when it has the sensors. A receiver can ignore them.

## Reason

- The user wants the sensors of the board without the parts that have no licence
  ([ADR-QVN7](QVN7-the-user-adds-the-parts-with-no-licence.md)).
- The kernel of the Aura already gives these values.
- A receiver reads them in the same way as each other GenICam feature.

## Evidence

One LuckFox Aura, kernel 6.1.141, 2026-12-28. `/sys` has one thermal zone, `cpu-thermal`, and one converter,
`21f10000.saradc`, with 8 inputs and steps of 0.2197 mV. The device tree uses input 0 for the key `Home`. There is
no sensor of motion, light or humidity.

## Alternatives rejected

- `librksysutils` of Rockchip: it has no licence file, and it reads the same files of the kernel.
- The GPIO pins and the LED as features: they are not sensors. Phase 3 has the triggers.
