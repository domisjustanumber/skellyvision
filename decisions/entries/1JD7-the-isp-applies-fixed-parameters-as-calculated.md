# 1JD7 — The ISP applies fixed parameters as calculated

**Status:** evidence; used by [8WXC](8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md) (2026-12-29, no PR yet), 2026-12-29 (colour camera task).

## Measurement

The ISP of the RV1126B takes black level, white-balance gains, colour matrix and gamma from one parameter buffer that
the program sends before the stream starts. The picture agrees with a calculation to within 2.2 of 255. Thus the
values for a sensor can come from a calculation, and need no trials. It serves
[ADR-8WXC](8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md).

One LuckFox Aura, image `0.1.0+gcbb361d`, kernel 6.1.141, one IMX219 on `CSI1`, SRGGB8 at 1920x1080, NV12 from the
main path of the ISP, 2026-12-29. The bridge ran and did not use `CSI1`. The script
`scripts/1JD7-isp-check.py` ran one time, with the program `scripts/1JD7-isp-parameters.c`:

| Check | Result |
|---|---|
| 5 solid colours of the sensor with 5 sets of parameters, against the calculation | mean error 0.7, largest 2.2 of 255 |
| Black level with an exposure of 4 lines, at the gain codes 0, 111 and 200 | 255 to 257 of 4095 |
| 1800 pictures in 60 s | no gap, 30.01 fps, interval 9.4 µs rms, largest difference 45 µs |

The black level agrees with the published value of Raspberry Pi, 4096 of 65536.

The number formats, from `isp/isp_params_v35.c` and `rk-isp35-config.h` of the SDK kernel, and from this check:

- Black level: 12 bits. An 8-bit input value counts 16 times.
- White-balance gain: 256 is 1.0. All four gains need the factor 4095 / (4095 - black level), so that white stays white.
- Colour matrix: 128 is 1.0. The register holds the difference to the identity matrix. `alp_y` at 1024 applies the
  full matrix at each brightness.
- Gamma: 49 points of 12 bits. The steps between the points are 1 up to 8, then they double after each 4 points
  up to 256.
- The debayer and the conversion to full-range BT.601 work with the defaults of the driver. They need no parameters.
- `isp_awbgain_enable` clears the other bits of `ISP_CTRL0` when it switches the gains off. Keep the gains on.
- The time of a picture is the frame start at the ISP in `CLOCK_BOOTTIME`, also when the buffer flag says monotonic.

## Limits

- No colour accuracy: the printed test card had no black ink in most of its area, so its dark colours were too light.
  The colour matrix of ADR-8WXC is not checked against a correct colour chart.
- The difference between the frame start at the ISP and at VICAP is not measured.
