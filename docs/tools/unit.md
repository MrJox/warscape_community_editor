# Unit tool (`wce_unit_tool`)

Edits a unit's looks: its **variant mesh definitions** (VMDs), worn by a unit of the DB in the viewport
([plans/unit_editor.md](../plans/unit_editor.md); the rendering is [plans/units.md](../plans/units.md)'s). The document is one
`.variantmeshdefinition` (`VmdDocument`, the lossless `XmlDoc` as in the Weather tool: value edits change their span, structural edits
are snapshots, one undo entry per drag or typing), opened from **Unit files** (every definition under `variantmeshes/`), from **Units**
(a `unit_variants` row: its definition, worn by its unit and faction) or File > Open. Save writes `loose/<its path in the packs>`. A
file that isn't XML (TDD has 11) opens as the game most likely reads it, with a warning, and Save writes that repaired text.

- **Preview as** (Preview panel): the unit and faction wearing the file give the skeleton, animations, mount, size and colours;
  remembered per file (`[games.<id>.tools.unit] preview`), else a unit that wears it (searched on a thread for a part's file), else the
  game's default. The unit's own definition (or its mount's) is replaced by the document; a part's file (a helmet's, a shield's) is
  worn where the unit's definitions reference it, at any depth (`Pins::focus`), and alone when they never do. The panel says which.
- **Soldiers**: the seed (the editor's generator, not the game's), up to 16 side by side, the animation slot looped, play / pause and
  the time, own colours. **The stage's weather** (`weather.rs`) is set as a tile's: chips at the top left of the viewport, beside the
  compass (climate, season, precipitation, time of day, climate change; the cloud lists the files they let through, with the campaign
  and snow attrition filters, or every `.environment` of the packs, and a click lights the stage with one; the pencil opens the file
  that lights the stage in the Weather tool, the game's default light too, and a save there shows on the stage), on the packs'
  variation database (campaign `default_map` until one is picked, always a land battle); a filter the file no longer passes gives way
  to the first dry one without snow that does. Climate and season pick the ground's grass too
  (`terrain/textures/battle/<climate>/grass/0_<season>_diffuse.dds`, else the climate's summer, else the default climate's). **Pins**
  force what a slot shows (the seed's, nothing, or an alternative), a mesh's tint and its `.texture_array` decal; by default the slots
  above the selected node show it (*Show the selection*), and *Isolate* draws only its parts. A pin changes only its node: each node
  draws from a generator of its own.
- **Structure** (`structure.rs`, laid out as the Tile tool's Scene panel): one row per node, an arrow, its icon (the root, a slot, a
  mesh, a group of slots, a reference), its name (a model's or a file's without the folder) and its details dimmed (attach point,
  probability, tints, decal); at the right edge a warning for its problems (dimmed on a closed node with problems below) and what the
  preview shows (a slot's eye: the seed's pick or nothing; an alternative's target: shown whatever the seed picks). A filter (slots,
  models, files), a toolbar (+ Slot, + Mesh, + Reference, Duplicate, Move up, Move down, Delete), a context menu per row (with Expand /
  Collapse all below; *Generate LODs...*: [lods.md](lods.md)), rename in place for a slot (F2, double-click; a new slot starts
  in it), the arrow keys, Delete, Ctrl+D, and drag and drop: a node among its siblings (one undo entry), a definition from Unit files
  onto a slot (a reference to it). A double-click on a reference opens it. The counts and the problems are at the bottom. The
  **Inspector** edits the selected node: a mesh's model, decals and imposter (with a filtered list of the packs' files), its colour
  mask, tints; a slot's name, attach point (the weapon bones and the points of the model above), probability; a reference's file;
  attributes the panel doesn't know as text.
- **The viewport**: a click selects the part under the cursor (a ray against the soldiers' parts as posed that frame, on the CPU:
  `wce_render::skinned_geometry`); the selected node's parts are outlined as a selected building is (a `selection_mask` overlay of
  their triangles, made again each frame). A part from another file selects its reference.
- **Pictures** (`thumbs.rs`, on the editor's thumbnail renderer, `wce_editor::thumbnails`, which the Create panel uses too): a slot's
  alternatives in the Inspector are pictures (a click shows one, a second lets the seed pick), as are a texture array's decals; each
  file field shows a picture of what it names and a browse button (a grid of pictures or a list, filtered); Unit files and Units show
  pictures with their grid toggle. Parts are rendered alone in the previewed unit's standing pose and colours, from the front; textures
  are a small mip decoded on the CPU. Kept in the cache folder, named by what they show. A field's browser lists only what its node's
  slot takes (`slot_kinds.rs`: per slot name, the folders that hold at least 3 % of what the game's definitions put in slots of that
  name, and the slot's own alternatives' folders; models and definitions apart from decals): a `helmets` slot's model lists helmets.
  *Only what '<slot>' takes* lifts it; a slot name the game never uses, without alternatives, lists everything. `unit_takes <slot
  path>` tells the folders; the example `slot_kinds` reports them for every slot name.
- **Wardrobe** (`wardrobe.rs`, below a slot's alternatives in the Inspector): lists every part slots of that name hold in the game's definitions (a model or a referenced definition), most worn first, as pictures filtered by kind and words. Click a part to try it on (`Pins::tries`): it uses the part's tints, decals and slots, whatever the slot's probability, without changing the file. *Keep* writes its element after the slot's alternatives (`Structural::Wear`, one undo entry); *Keep it alone* replaces them; *Put back* ends the trial. A kept part stays pinned in view. The `unit_try` and `unit_keep` script commands control trials and keeps.
- **A ship's definition** (`ship.rs`: one a `unit_variants_ships` row names, or whose root has `_dm1` slots) is drawn as the ship, not
  worn by a soldier: assembled as the game assembles a ship (its pieces intact, a part on every point of a list), with the oars and
  weapons of its naval unit's logic (the row's; with none naming the file, the unit whose ship's definition is named most like it;
  chosen in the Preview panel), as rigid meshes, its decal and weighted parts (the shields along the sides) and sails at rest by the
  skinned path, its ropes as the file has them, lifted onto its keel and framed. A click picks the nearest part from the parts'
  triangles at rest (the renderer picks only rigid meshes); the selection outlines the rigid parts by their entities and the sails and
  skinned parts by a mask of their triangles. In ship mode the pictures show parts at rest, as the ship draws them (a sail on a
  soldier's palette came out empty). A ship's part file (`variantmeshes/_variantmodels/ships/<ship>/att_sas_01.variantmeshdefinition`:
  its sails) is shown on the first ship row's definition that references it, pinned where it does, with its edits; one no ship
  references, but in the ships' folder, is drawn alone as a ship's pieces, never on a soldier.
- **Slot names** are free labels but for the ones the engine looks up ([re/variant_mesh_slots.md](../re/variant_mesh_slots.md)): a
  soldier's `shield` and `weapon_1` to `weapon_4`, a ship piece's `<piece>_dm<state>`, `misc_99_dm1`, `night_lights_dm1`. The slot's
  name field lists the names the game uses (most used first) and says what the engine makes of one; a name that is nearly one of the
  soldiers' (`weapon_01`, `weapon_5`, `Shield`, `shield 1`) is a warning there and in Problems.
- **Imported parts** (`wear.rs`; [importing.md](../importing.md), "Unit parts and weapons"): a unit part's or a weapon's `.cs2` dropped
  on the soldier joins the choices of the slot under the cursor, or of the selected one, and is pinned, so that the soldier wears it.
  The same from the import notice and from View > Imported assets (**Wear**), which list the slots when none is told. A reimport shows
  at once.
- **Imported animations** (`clips.rs`; [importing.md](../importing.md), "Animations and skeletons"): an animation's `.cs2` dropped on
  the soldier plays at once; **Use for...** gives it to one of the unit's actions, for this unit only (its own animation table,
  fragments and `land_units` row), and **Put back the game's** in the Preview panel removes them, and the events made for the unit only
  (it asks first). "Plays" shows the clip's file while an
  imported one plays.
- **Problems**: files the packs don't have (models, decals and the textures of their arrays, references), masks and probabilities out
  of range, attach points nothing has, references that come back to the file. A click selects the node. Below them, the previewed
  unit's animation data that doesn't load (`wce_render::unit_animation_check`, on a thread; the soldiers' table, then the mount's),
  each with the slots it is wrong for: tables, fragments, skeletons, clips and metadata missing or unreadable, hand poses the table
  hasn't, a clip made for a skeleton that isn't there, the files of props and splices. The preview passes over these, so a weapon held
  wrong is looked for here first. The example `unit_animation_problems` (`wce_render`) reports them for every unit's table.
- **The unit's looks (DB)** (Preview panel): the previewed unit's `unit_variants` row for its faction (the definition it wears, *Wear
  the open file*, *Its own copy...* of its definition under a new name, its height scale and variation), its own colours
  (`unit_variants_colours`), and Revert. Saved at once (not undoable) as the project's own table files,
  `loose/db/<table>_tables/!wce_unit_tool`; they sort before the game's, so they are read first.
- **The viewport's chips** (`view.rs`; under the weather's, from the left). None of them changes a file of the game's; what isn't as
  the game would show it is said under them:
  - *Animation*: play or hold, the time, and a searchable list of the unit's actions and of every clip in `animations/` made for the
    soldiers' skeleton (the clips' headers are read on a thread when the list is first opened).
  - *Skeleton*: the soldiers' skeletons over them as they are posed, with their names: his own, his mount's, and that of what he holds
    when it has a clip of its own (a bow). The cursor on a joint names the bone.
  - *LOD*: everything at one LOD whatever the distance (`RenderSettings::lods`, its `all`), a ship too; a part with fewer LODs shows
    its last. The list says how many triangles one soldier has at each. The LODs window's *Show* goes before it for its own model.
  - *Sun*: its direction and height, for the preview only; so does **Ctrl+L** held over the viewport with the mouse moved
    (`unit.sun_drag`). It stays when another weather is picked, until it is put back or the editor closes. Only the sun moves: the
    file's ambient light and sky stay.
- **LODs** (`lods.rs`): *Generate LODs...* in the right-click menu of a part in the viewport, of a picture and of a row, and in a
  mesh's Inspector ([lods.md](lods.md)).
- While the tool is active the other tools' layers are hidden (`Tool::deactivated` shows them again).
- **Animation events** (`timeline.rs`, `speaker.rs`; a panel below the 3D view): the clip the first soldier plays, on a timeline, with
  a lane for each group of events: sounds, hands and face, weapons, hits and shots, effects and props, other animations. A mark is
  dragged to its moment (to the clip's frames; Shift: freely), and the soldier is shown at it; one that lasts has ends to drag. A click
  on the lanes moves the playhead, a right click adds or removes, Del removes. The selected event's values are at the side, with
  pickers for sounds, bones, effects, models and clips. **Footsteps** puts them where the feet land; **Events of...** takes those of
  one of the unit's actions, fitted ([importing.md](../importing.md), "Events of an animation").
  - A change is kept when the mouse lets go, in the project; Ctrl+Z undoes it, although the definition isn't changed. A button puts the
    game's events back.
  - For whom it is (`own_events.rs`): the game's animations share these files, so where others use them **This unit** (the usual choice)
    or **All** is picked, and the tooltip tells who the others are. *This unit* copies them to `animations/units/wce_<unit>/`, named by
    the unit's own table and fragments ([importing.md](../importing.md), "Animations and skeletons"). So does a first event of an action
    that has none. Undone, or put back, nothing of it stays. An imported clip's are beside it, and beside its source.
  - **Use for...** gives an animation that is played by itself, the game's too, to one of the unit's actions, with its events. It is in
    the *Animation* chip's list as well. Events made for one the game has none for are heard in the game only then.
  - The speaker button plays the sounds with the soldier (`wce_audio::mix`): other variations each round, on the ground and in the
    armour that are the banks' defaults, louder than in the game. The game's banks are read when it is first turned on.
- Script commands: `unit_preview`, `unit_seed`, `unit_select`, `unit_pin`, `unit_set`, `unit_edit`, `unit_play`, `unit_event`,
  `unit_clip`, `unit_isolate`, `unit_reorder`, `unit_click_part`, `unit_lods`, `unit_weather`, `unit_view`, `unit_grid`,
  `unit_takes`, `unit_db`, `unit_export`, `unit_ready` (waits for the soldiers), `unit_summary`.
