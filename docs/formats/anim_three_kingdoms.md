# Three Kingdoms' unit animations

What the units need to read on Three Kingdoms (`wce_formats::anim`, `wce_formats::anim_tables`, the Unit tool); the drawing of 3K's
skinned units (their RMV2 8 layout and the weighted shaders' per-instance records) is the renderer's. Counts are over the game's packs
(`unit_formats_check`).

- **`.anim` version 7** (4,663 of the 4,677 files; the other 14 are version 5): version 5 with a list of names in the header and a
  static frame before the moving ones; a track index of 10000 + i reads the static frame's value i. The layout is in
  `wce_formats::anim`'s module comment. A file with a track index in neither frame, or without a frame, is refused.
