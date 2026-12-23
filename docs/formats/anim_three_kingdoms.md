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
- **Weapon bones** are named `weapon_1` .. `weapon_6` (no `bn_` prefix), and so are the slots of the soldiers' weapons and shields. The
  Unit tool offers these six as attach points, and its Problems report any other `weapon_*` point. A slot can hang from any other bone
  too (19 slots of `stump_men` and `stump_mount` do): the skeleton isn't looked up yet, so Problems says nothing of those (Attila's points
  are looked for in the model above the slot). Attila's notes on slot names
  (`shield`, `weapon_1` to `weapon_4`, the ships' `_dm<state>`) are not shown on 3K: what its engine looks up by name isn't known.
- The Unit tool opens 3K with `3k_main_unit_metal_sabre_infantry` of `3k_main_faction_cao_cao`.
