# Decision log: evidence entries

<!-- kit:evidence-intro -->
These entries are `evidence`: measurements. They are not in the read path. Scan these rows before
you make a measurement, and read the entries that apply ([Rules](README.md#rules)). An entry that an
accepted entry uses, or that a later measurement replaces, is in [historical.md](historical.md).
<!-- /kit -->

### Evidence

| # | Decision | Status |
|---|----------|--------|
| [2TAE](entries/2TAE-ehci-host-frame-number-wraps-at-512.md) | The host USB frame number wraps at 512 on the LuckFox Aura; the clock recovery compares only the low 8 bits | evidence |
| [R2Y4](entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md) | On the LuckFox Aura, 2x 720p120 and 1x 1080p120 ran for 10 minutes with no lost frame, and a camera came back after each of 3 unplugs; the frames were small | evidence |
| [41QJ](entries/41QJ-usb-3-0-cables-that-lose-frames.md) | A USB 3.0 cable can link at 5000 Mbit/s and still lose frames; only the sequence gaps and the `uvcvideo` trace show it | evidence |
