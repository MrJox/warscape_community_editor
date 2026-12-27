# Unit tool (`wce_unit_tool`)

Edits a unit's looks: its **variant mesh definitions** (VMDs), worn by a unit of the DB in the viewport
([plans/unit_editor.md](../plans/unit_editor.md); the rendering is [plans/units.md](../plans/units.md)'s). The document is one
`.variantmeshdefinition` (`VmdDocument`, the lossless `XmlDoc` as in the Weather tool: value edits change their span, structural edits
are snapshots, one undo entry per drag or typing), opened from the **Units** panel or File > Open, or made with File > New definition.
Save writes `loose/<its path in the packs>`. A
file that isn't XML (TDD has 11) opens as the game most likely reads it, with a warning, and Save writes that repaired text.

- **Units** (`panel.rs`; its lists are made by `library.rs` from the unit tables and from what every definition names, on a thread):
  everything there is to open, in five scopes:
  - *Units*: a unit once for each definition it wears, by its name on the screen. One whose definition no pack has is marked.
  - *Parts*: what other definitions are put together from.
  - *Characters*: personalities, uniforms, mounts, and the definitions in `variantmeshdefinitions/` that nothing names (scripts and the
    game's code may).
  - *Ships*: what the ships' rows name with their parts, and the files of the ships' folder.
  - *All*: every definition file.

  They are shown as pictures of the models, as the game's unit cards (units only; one without a card shows its model) or as a list; the
  scope and the view are remembered. The filter takes a unit's name, key, factions and file; a scope with no match offers those of All.
  The disk button keeps the project's own. A picture tells how many units wear the definition, since a change shows on all of them; the
  tooltip has the model and the card side by side. A click opens it, worn by that unit; it can be dragged onto a slot; the right-click
  menu opens it as another of its factions, starts a new definition from it, or generates LODs.
- **New definition** (`new_definition.rs`; File > New definition..., the + in Units, *New from this...*): empty, or a copy of another
  one, written into the project's loose folder and opened. A name that exists is refused. No unit wears it until its row says so (*Wear
  the open file*, below) or another definition references it.
- **Whom it is shown on** (`preview.rs`): the unit and faction wearing the file give the skeleton, animations, mount, size and colours:
  the one it was opened as in Units (*Open as*; remembered per file, `[games.<id>.tools.unit] preview`), else a unit that wears it
  (searched on a thread for a part's file), else the game's default. The unit's own definition (or its mount's) is replaced by the document; a part's file (a
  helmet's, a shield's) is worn where the unit's definitions reference it, at any depth (`Pins::focus`), and alone when they never do,
  which is said under the chips.
- **Men** (the *Preview* chip): 1 to 16, in one rank up to five and in ranks behind it from six on; the camera moves so that all are seen and
  keeps its direction. The button beside it puts other men there (the next seeds, of the editor's generator, not the game's).
- **Close up** (`come_close`; `Viewport::set_close_up`): the game's battle camera cuts what is nearer than 1 m. In this tool the near
  plane comes as near as 5 cm while the eye is by the men or the ship, and goes back to the game's a few metres off, so that far depth
  keeps its precision; the orbit camera goes to 15 cm of its target.
- **The stage's weather** (`weather.rs`) is set as a tile's: chips at the top left of the viewport (climate, season, precipitation,
  time of day, climate change; the cloud lists the files they let through, with the campaign and snow attrition filters, or every
  `.environment` of the packs, and a click lights the stage with one; the pencil opens the file that lights the stage in the Weather
  tool, the game's default light too, and a save there shows on the stage), on the packs' variation database (campaign `default_map`
  until one is picked, always a land battle); a filter the file no longer passes gives way to the first dry one without snow that does.
  Climate and season pick the ground's grass too (`terrain/textures/battle/<climate>/grass/0_<season>_diffuse.dds`, else the climate's
  summer, else the default climate's).
- **Pins** force what a slot shows (the seed's, nothing, or an alternative), a mesh's tint and its `.texture_array` decal; by default
  the slots above the selected node show it (*Always wear the selected part*), and *Only the selected part* draws only its parts. Both
  are in the *Preview* chip, with a button to let go of the pins. A pin changes only its node: each node draws from a generator of its
  own.
- **Structure** (`structure.rs`, laid out as the Tile tool's Scene panel): one row per node, an arrow, its icon (the root, a slot, a
  mesh, a group of slots, a reference), its name (a model's or a file's without the folder) and its details dimmed (attach point,
  probability, tints, decal); at the right edge a warning for its problems (dimmed on a closed node with problems below) and what the
  preview shows (a slot's eye: the seed's pick or nothing; an alternative's target: shown whatever the seed picks). A filter (slots,
  models, files), a toolbar (+ Slot, + Mesh, + Reference, Duplicate, Move up, Move down, Delete), a context menu per row (with Expand /
  Collapse all below; *Generate LODs...*: [lods.md](lods.md)), rename in place for a slot (F2, double-click; a new slot starts
  in it), the arrow keys, Delete, Ctrl+D, and drag and drop: a node among its siblings (one undo entry), a definition from Units
  onto a slot (a reference to it). A double-click on a reference opens it. The counts and the problems are at the bottom. The
  **Inspector** edits the selected node: a mesh's model, decals and imposter (with a filtered list of the packs' files), its colour
  mask, tints; a slot's name, attach point (the weapon bones and the points of the model above), probability; a reference's file;
  attributes the panel doesn't know as text.
- **The viewport**: a click selects the part under the cursor (a ray against the soldiers' parts as posed that frame, on the CPU:
  `wce_render::skinned_geometry`); the selected node's parts are outlined as a selected building is (a `selection_mask` overlay of
  their triangles, made again each frame). A part from another file selects its reference.
- **Pictures** (`thumbs.rs`, on the editor's thumbnail renderer, `wce_editor::thumbnails`, which the Create panel uses too): a slot's
  alternatives in the Inspector are pictures (a click shows one, a second lets the seed pick), as are a texture array's decals; each
  file field shows a picture of what it names and a browse button (a grid of pictures or a list, filtered). Parts are
  rendered alone in the previewed unit's standing pose and colours, from the front; textures are a small mip decoded on the CPU. Those
  of the Units panel (`figures.rs`, put together on a thread) do not depend on what is previewed: a unit stands as in the game, mounted
  and in its own colours, any other definition is on a unit that wears it (else the game's default), a ship is at rest. Kept in the
  cache folder, named by what they show, the project's own files among all that a definition is put together from included, so an edit
  of a part makes the pictures of all that wear it again. A field's browser lists only what its node's
  slot takes (`slot_kinds.rs`: per slot name, the folders that hold at least 3 % of what the game's definitions put in slots of that
  name, and the slot's own alternatives' folders; models and definitions apart from decals): a `helmets` slot's model lists helmets.
  *Only what '<slot>' takes* lifts it; a slot name the game never uses, without alternatives, lists everything. `unit_takes <slot
  path>` tells the folders; the example `slot_kinds` reports them for every slot name.
- **Wardrobe** (`wardrobe.rs`, below a slot's alternatives in the Inspector): lists every part slots of that name hold in the game's definitions (a model or a referenced definition), most worn first, as pictures filtered by kind and words. Click a part to try it on (`Pins::tries`): it uses the part's tints, decals and slots, whatever the slot's probability, without changing the file. *Keep* writes its element after the slot's alternatives (`Structural::Wear`, one undo entry); *Keep it alone* replaces them; *Put back* ends the trial. A kept part stays pinned in view. The `unit_try` and `unit_keep` script commands control trials and keeps.
- **A ship's definition** (`ship.rs`: one a `unit_variants_ships` row names, or whose root has `_dm1` slots) is drawn as the ship, not
  worn by a soldier: assembled as the game assembles a ship (its pieces intact, a part on every point of a list), with the oars and
  weapons of its naval unit's logic (the row's; with none naming the file, the unit whose ship's definition is named most like it;
  chosen in the *Preview* chip), as rigid meshes, its decal and weighted parts (the shields along the sides) and sails at rest by the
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
  fragments and `land_units` row), and **Put back the game's** in the *Animation* chip removes them, and the events made for the unit only
  (it asks first). "Plays" shows the clip's file while an
  imported one plays.
- **Problems**: files the packs don't have (models, decals and the textures of their arrays, references), masks and probabilities out
  of range, attach points nothing has, references that come back to the file. A click selects the node. Below them, the previewed
  unit's animation data that doesn't load (`wce_render::unit_animation_check`, on a thread; the soldiers' table, then the mount's),
  each with the slots it is wrong for: tables, fragments, skeletons, clips and metadata missing or unreadable, hand poses the table
  hasn't, a clip made for a skeleton that isn't there, the files of props and splices. The preview passes over these, so a weapon held
  wrong is looked for here first. The example `unit_animation_problems` (`wce_render`) reports them for every unit's table.
- **Looks of <the unit>** (in the Inspector, with the root or nothing selected; closed until it is opened): the previewed unit's `unit_variants` row for its faction (the definition it wears, *Wear
  the open file*, *Its own copy...* of its definition under a new name, its height scale and variation), its own colours
  (`unit_variants_colours`), and Revert. Saved at once (not undoable) as the project's own table files,
  `loose/db/<table>_tables/!wce_unit_tool`; they sort before the game's, so they are read first.
- **The viewport's chips** (`view.rs`; at the top right, left of snapping and the camera, as the Tile tool's). None of them changes a
  file of the game's; what isn't as the game would show it is said under them:
  - *Preview*: how many men, what is shown of the selection (above), the **field of view** (10° to 120°; 60°, the Assembly Kit's Variant
    Editor's, until it is changed; [re/variant_editor.md](../re/variant_editor.md)), and, while the animation is a rider's, the **mount**
    shown or hidden. An animation on foot of a mounted unit shows none.
  - *Animation*: play or hold, the time, and a searchable list of the unit's actions and of every clip in `animations/` made for the
    soldiers' skeleton (the clips' headers are read on a thread when the list is first opened).
  - *Skeleton*: the soldiers' skeletons over them as they are posed, with their names: his own, his mount's, and that of what he holds
    when it has a clip of its own (a bow). The cursor on a joint names the bone.
  - *LOD*: everything at one LOD whatever the distance (`RenderSettings::lods`, its `all`), a ship too; a part with fewer LODs shows
    its last. The list says how many triangles one soldier has at each. The LODs window's *Show* goes before it for its own model.
  - *Sun*: its direction and height, for the preview only; so does **Ctrl+L** held over the viewport with the mouse moved
    (`unit.sun_drag`). It stays when another weather is picked, until it is put back or the editor closes. Only the sun moves: the
    file's ambient light and sky stay.
  - *Card and portraits*: the window below.
- **Unit cards and portraits** (`card.rs`; the last chip): a window that draws the previewed soldier alone on a clear ground, in the size
  the game has: a **unit card** (64 x 152), a **porthole** (180 x 240) or a **unit portrait** (64 x 152, or that of the picture it
  replaces). Its camera and sun are its own, remembered for each kind; the ambient light is that of the stage's weather. Drag turns,
  right drag moves, the wheel comes nearer; the sliders do the same, and *Frame* puts him as the game's pictures have him, or all of him
  in it. *Armed* takes his weapons and shield away; *Look ahead* finds the moment of the animation at which his head is straight, which
  a portrait starts with.
  - **Use for the unit** writes the card into the project over the unit's own (`ui/units/icons/`); when other units share that one, a new
    one of the unit's name, which its `unit_variants` row then names.
  - **Use as portrait** writes the picture the game's `portrait_settings.bin` names for the open definition (a picker when it names
    several), with its three masks; the picture is then without the faction's colours, which the masks bring back in the campaign. A mod's
    picture with shared masks gets the colours of the previewed faction and those masks stay. For a definition the file doesn't name, a
    new picture goes into the culture's folder that is picked, and the game shows it only once the file names it, which this tool doesn't
    do ([formats/portrait_settings.md](../formats/portrait_settings.md)).
  - **Save as PNG...** writes the same into a file of your choice.
- **LODs** (`lods.rs`): *Generate LODs...* in the right-click menu of a part in the viewport, of a picture and of a row, and in a
  mesh's Inspector ([lods.md](lods.md)).
- With nothing open the stage's ground is there already, under the stage's weather; another tool gets its own view back.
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
  `unit_clip`, `unit_isolate`, `unit_reorder`, `unit_click_part`, `unit_lods`, `unit_weather`, `unit_view`, `unit_card`, `unit_list`,
  `unit_new`, `unit_takes`, `unit_db`, `unit_export`, `unit_ready` (waits for the soldiers), `unit_summary`.
