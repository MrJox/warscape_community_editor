# Campaign portraits (`ui/portraits`)

Attila's pictures of characters and the file that names them (from the game's packs and TDD's, 2026-12-27; read by
`wce_formats::portrait_settings`).

## The pictures

- `ui/portraits/portholes/<folder>/<variant>_0.png`, 180 x 240, and `ui/portraits/units/<folder>/<variant>_0.png`, 64 x 152 (some 110 of
  the game's are 180 x 240 there too). The folder is a culture's (`att_cult_roman`), `<variant>` the name of a variant mesh definition; a
  second picture of one variant is `_1`. Head and shoulders, unarmed, on a clear ground, 8 bits RGBA.
- Beside each `<picture>_mask1.png` to `_mask3.png`, of the same size: white, with alpha where the faction's colour 1 to 3 goes (all zero
  when it goes nowhere). The picture itself is without the faction's colours there.
- A mod may name its files otherwise: TDD's mostly have no `_0`, and share masks (`ui/portraits/empty_mask.png`).

## `portrait_settings.bin`

One in `portholes/` and one in `units/`; the game's have an `.xml` of the same content beside them. Little endian; a string is a `u16`
length and UTF-8.

| Field | Type |
|---|---|
| version (1) | u32 |
| entries | u32, then as many of the following |
| art set id (`campaign_character_arts.art_set_id`) | string |
| camera: distance (metres), theta, phi, field of view (radians) | 4 x f32 |
| variants | u32, then as many of the following |
| variant (the definition's name) | string |
| picture, mask 1, mask 2, mask 3 (paths, `UI/Portraits/...`) | 4 x string |
| season (`none`, `winter`) | string |
| level (0, 3, 6), age (0, 8, 16) | 2 x i32 |
| politician, faction leader | 2 x u8 |

One variant can have several pictures (120 of the game's 1,574).

## The camera

- The field of view is 30° in all of them; the distance is about 0.9 m for portholes and 1.15 m for units, from the head's bone.
- **Theta and phi are not the angle he is seen from.** Most are 170° and 180° ± 10°, some 30° off, and all pictures are from straight ahead.
  Checked on twelve of the most turned: the outlines fit best with no turn (overlap 0.91; 0.87 to 0.89 with the angles, whatever their
  signs) and a tilt within 5°. They seem to undo how the head is turned in the pose the picture was taken in.
