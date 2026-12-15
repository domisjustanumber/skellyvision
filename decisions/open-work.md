# Open work

This file holds the open work of the [decision log](README.md). Read the items that apply to your
task. Delete an item when its work is done. The PR that closes an item records the result.

## Kit

- Ask the kit in freemocap/project to stop linking skippable skills (`verify-on-other-systems`,
  `ui-style-system`) in its block `skill-sources`. Then remove `.agents/skills/README.md#skill-sources`
  from `skip` in `kit.toml` and take the block again ([ADR-KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md)).

## LuckFox Aura image

- A service on the device that gets new signed bundles from the GitHub releases and gives them to
  RAUC ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Check the image on an Aura: boot, an update from A to B, and the fall-back after failed boots.
  The list is in [`images/luckfox-aura/README.md`](../images/luckfox-aura/README.md#check-on-the-hardware).
- Start `gige-bridge` at boot with its settings on `userdata`.
