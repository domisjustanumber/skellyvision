# Decision log: evidence entries

<!-- kit:evidence-intro -->
These entries are `evidence`: measurements. They are not in the read path. Scan these rows before
you make a measurement, and read the entries that apply ([Rules](README.md#rules)). An entry that an
accepted entry uses, or that a later measurement replaces, is in [historical.md](historical.md).
<!-- /kit -->

### Evidence

| # | Decision | Status |
|---|----------|--------|
| [BDC0](entries/BDC0-ov9281-over-csi-on-the-luckfox-aura.md) | An OV9281 on `CSI0` of the LuckFox Aura streams 8-bit H.264 at 1280x800 and 120 fps with no loss; the changes that the driver needs | evidence |
| [B3K8](entries/B3K8-two-ov9281-over-csi-at-once.md) | Two OV9281 cameras on `CSI0` and `CSI1` stream together at 1280x800 and 120 fps with no loss; the driver of this repository runs | evidence |
