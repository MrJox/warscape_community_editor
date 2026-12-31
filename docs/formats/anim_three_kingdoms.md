# Three Kingdoms' units: tables and animations

What the units need to read on Three Kingdoms (`wce_formats::anim`, `wce_formats::anim_tables`, `wce_render::unit_catalog`, the Unit
tool); the drawing of 3K's skinned units (their RMV2 8 layout and the weighted shaders' per-instance records) is the renderer's. Counts
are over the game's packs (`unit_formats_check`).

## Who makes up a unit

`wce_render::unit_catalog` reads it, `unit_catalogue_3k_check` compares what loads with the tables.

- **A row of `unit_variants` is one kind of man**, not a unit: 789 rows, of which 434 are standard bearers, bodyguards, officers, crews
  and the like without a unit of their name. `composed_entity` names a row of `composed_entities`: his `man` (`mens`: his animation
  table), his `mount` (`mounts`: its table alone) and his `personality_type` (`none`, `standard_bearer`, `officer`, `hero`,
  `strategist`). `man_variant` and `mount_variant` are the looks: `variants.variant_name`, whose `variant_filename` is the definition.
  A mount's look belongs to the row: 27 of the 383 mounts have more than one, 74 rows ride those. One row,
  `3k_cp01_hero_water_pang_tong`, has a mount and no look for it: he rides the look another row has for that mount.
- **Sizes** are the looks' own, `variants.scale` and `scale_variation`, for man and mount alike: 1.05, 1.13 or 1.25 for 110 rows' men,
  1.05 or 0.85 for 15 rows' mounts (the smaller elephants). `variants.mount_scale` isn't read: it is 1 but on
  one hero's look (`ep_dyn_hero_fire_lu_bu`, 0.5).
- **`land_units_templates`** (949 rows) says who makes up a unit, for all 489 of `main_units` (by `land_unit`): `composed_entity`,
  `num_composed_entities` at the unit size *ultra*, `scale_num_composed_entities` (false for heroes, siege crews and ten of the 16
  officers) and `personality_location`. `3k_main_unit_metal_sabre_infantry` is 144 men and 16 standard bearers,
  `3k_main_general_wood_guan_yu` 36 bodyguards, 4 standard bearers and Guan Yu. 143 units have no `unit_variants` row of their name;
  their men have. `main_units`' `max_men_per_ship` isn't the number of men.
- **Where they stand**: `personality_location`, or `land_units.personalities_location` where it says `no_override`: `front` before the
  first rank, `middle`, `random` in the ranks. The distances and the places drawn for `random` are the editor's (**ASSUMPTION**).
- **The unit size** (`gfx_unit_size`): 0.25, 0.5, 0.75, 1 (3, *ultra*), 1.5 (4, *extreme*), then 2, 3 and 5 for the dynasty mode's own
  setting. The table is in the executable; its custom battle lobby shows the same factors as per cent. How it rounds isn't traced: the
  editor rounds to the nearest and keeps at least one of a kind (**ASSUMPTION**), or six officers would be gone at 0.25.
- **Colours**: `unit_variants_colours` names a `unit_variants` row, with `soldier_type` empty on all its 85 rows.
- **Flags**: `factions.battle_flag_path` is a `variants` row for 654 of the 659 factions, a definition of `set_unit_flags/`: the
  faction's flag in the slot `weapon_1` and a sword in `weapon_2`. The packs have 440 of the 654 definitions (200 of the others are
  the Eight Princes', `ep_`); a bearer shown for a faction without one has no flag. The standard bearers' own looks have none, so they
  get it from there; their own weapons but `weapon_1` are kept beside it (**ASSUMPTION**: which of two swords the game takes isn't
  traced).
- `battle_personalities` has no rows and `land_units_officers` a single blank one.
- Not shown yet: the five siege engines (rows of `unit_variants` without a man: a man of the crew wears them), the handlers' tigers
  (`animal_variant`), and an elephant's crew but for the one man of the row (`autonomous_rider_group`).

## Animations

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
