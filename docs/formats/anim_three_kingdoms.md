# Three Kingdoms' unit animations

What the units need to read on Three Kingdoms (`wce_formats::anim`, `wce_formats::anim_tables`, the Unit tool); the drawing of 3K's
skinned units (their RMV2 8 layout and the weighted shaders' per-instance records) is the renderer's. Counts are over the game's packs
(`unit_formats_check`).

- **`.anim` version 7** (4,663 of the 4,677 files; the other 14 are version 5): version 5 with a list of names in the header and a
  static frame before the moving ones; a track index of 10000 + i reads the static frame's value i. The layout is in
  `wce_formats::anim`'s module comment. A file with a track index in neither frame, or without a frame, is refused.
- **Animation tables and fragments** are JSON on 3K: the 133 tables of `animations/database/battle/tables/*.txt` and the 226 fragments
  of `animations/database/battle/fragments/*.txt` (Attila: a text format of its own, `animations/animation_tables/animation_tables.txt`
  and `animations/animation_fragments/*.txt`). `anim_tables::parse_table_three_kingdoms` and `parse_fragment_three_kingdoms` map them
  onto Attila's table and entries; a fragment's slot with `Disable` set (2,697 of 13,077) is left out. So far only `unit_formats_check`
  calls them. Not read yet: a table's entry that names another table (`Type` `Table`, 64 of 430), a slot's `EquipmentDisplay` (the
  weapons its clips show, a bit each) and its `Ignore` (set on 8 slots, three of them with clips and not disabled; what it does isn't
  known), and the tables' `UnMountTableName`, `SlotTemplateName`, `IsSimpleFlight` and `IsNewCavalryTech`.
