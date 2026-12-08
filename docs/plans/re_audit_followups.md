# RE assumption audit: the follow-ups

The docs' assumptions were checked against the symbolized Linux build of Attila (Ghidra; `~/wce_re/ghidra/README.md` on the user's
machine) on 2026-12-08. The docs now say what was confirmed or disproved, with the Linux symbols. Contained fixes went in with the audit;
this plan holds the code changes that need a visual comparison with the game or are features in their own right.

**Status** (2026-12-08, branch `re-assumptions-audit`): audit done (docs/re, docs/formats, code comments); contained fixes in (below).
Next: the items under "Open", one at a time, each checked against a capture or screenshots of the game before it lands. Harness: the
Ghidra query server (`gq.sh --serve`), RenderDoc captures under `~/wce_re/`, the gates (`scripts/gates.sh`).

## Fixed with the audit

- Ships: custom positions as the game's list of placements and `CUSTOM_PIECE` kinds; the trailing list is `<emitters>` (decoded, written
  back, checked by the naval gate); `Pipe::data_type`; ropes relaxed last to first when the last end is tied.
- Units: unit sizes 0.35 / 0.5 / 0.75 / 1.0; tint variation a brightness percentage; a slot picks among its first 5 children, meshes
  before references; `TINT` and `probability` defaults as the game reads them.
- Tiles: AI hints the terrain analyser reads (cover, crossings, hills, ambush lines, ground bombardment) no longer reported as having no
  effect, the battlefield test per segment as the game's; gravity 9.8; disabled platforms (`flag_3`) no longer shown as siege ramps.
- Campaign: a hex cell's region is 9 bits of its first u16, not its first byte.

## Open

**Renderer** (docs/re/renderer.md, particles.md; each changes what is drawn: compare with the game first)

- Particle colour curves (`wce_assets::vfx_constants`, `column_t`): one lerp range (`lerp_time` min, max) for both rows: start to mid over
  [0, t0], mid held, mid to end over [t1, 1]; t = x / 256; no `lerp_time` gives the mid colour throughout (`evaluate_colour_curve`).
- Projected decals (`renderer/decals.rs`): parallax or not from the mesh header's type, not from a `_parallax.dds` existing; seasonal
  textures tried first; model decals (ProjectedDecalV2/V3) drawn with `main`, not `main_bugged`, their box from the header.
- Fog (`renderer/passes.rs`): the game's fog technique has no stencil or depth test, so the sky is fogged too; check the sky's draw order
  in a capture first.
- Environment cube range (`ENV_CUBE_RANGE`): the game's camera reaches 972 800, no 2 km cut; whether the scene is in the cube is open.
- Sky cube: the game fills it on the CPU (`SKYBOX_GENERATOR::FillFace`) and sets the bottom face from the top's luma; compare with
  `ps30_skygen` before changing anything.
- SSR jitter: the game's `commontextures/jitter3.dds`, not generated noise. Sun occlusion: one query over the sun quad's analytic area.
- Skinned meshes: `_no_faction_colour` when a mesh has no colour mask.

**Units** (docs/re/units.md)

- Weapon visibility (`unit_animation.rs`, `hidden`): per weapon bone 1 to 5, a `WEAPON_ON` entry for that bone shows it only inside its
  window, else an active `PROP` / `ANIMATED_PROP` on it hides it, else the fragment's `weapon_bone_N` flags (ignored now); no bone 5 rule.
  Check that `bn_weapon_01..05` are skeleton indices 1 to 5 first.
- Weapon slots switch by slot name (`weapon_1`, `weapon_2`, `shield`, `weapon_3`, `weapon_4`, exact case), not by attachment bone.
- Colour masks: the game reads `mask0` to `mask3`, values below 4; the editor three, below 3 (the shader side to check).

**Tiles** (docs/re/buildings.md, battle_maps.md)

- Wall columns (`columns.rs`): the game pairs through each building's `m_next` / `m_previous` and a box test, not the 0.5 m rule; what
  sets `m_next` is not traced yet.
- Fire preview (`fire.rs`): stage two starts when the burning piece is destroyed; the possible 0.7 floor in stage two to check.
- Map context lift: by `position_type` (`lf_relative` the LF, `relative` the terrain, `absolute` none); and each building by the LF at its
  own x, z, not the median.
- rpfm's v13 building technical files: `docking_points` read as a bare count where the game reads name + matrix entries; count the
  non-empty `docking_lines` in the packs to see whether any file is misread.

**Campaign** (docs/re/terry.md)

- Roads: the game levels `pathfinding.ppd`'s roads (each: region pairs, hex edges), value the max over pairs of the pair mean of the
  `BASIC_ROADS` bonus, level the 0-based row of the sorted thresholds, set at once on a new campaign; the editor caps every road at
  level 1 per region. The ppd's road count offset is not traced.
- Farmland: the game explores 4 or 8 random cells of one random cell list per reached resource, then grows; the editor draws every cell.
  A seeded partial fill (marked as a deviation) or a "possible farmland" view.
- Walled settlements: the game walls the province capital; the editor uses the `_major_` building name.
