# Unit tool (`wce_unit_tool`)

Edits a unit's looks: its **variant mesh definitions** (VMDs), worn by a unit of the DB in the viewport
([plans/unit_editor.md](../plans/unit_editor.md); the rendering is [plans/units.md](../plans/units.md)'s). The document is one
`.variantmeshdefinition` (`VmdDocument`, the lossless `XmlDoc` as in the Weather tool: value edits change their span, structural edits
are snapshots, one undo entry per drag or typing), opened from the **Units** panel or File > Open, or made with File > New definition.
In Three Kingdoms a unit's `unit_variants` rows stand under it, with how many men wear each: soldiers, standard bearers, officers,
a hero. Save writes `loose/<its path in the packs>`. A
file that isn't XML (TDD has 11) opens as the game most likely reads it, with a warning, and Save writes that repaired text.

The Three Kingdoms Unit tool is a viewer. You can inspect definitions, try on parts, switch factions and save a standalone PNG.
You cannot edit, create or save definitions, change unit colours, put cards or portraits in the project, or export a Unit mod pack.
Animation events (`.anm.meta`) are unavailable. There is no Ships tab.

- **Units** (`panel.rs`; its lists are made by `library.rs` from the unit tables and from what every definition names, on a thread):
  everything there is to open, in six scopes:
  - *Units*: a unit once for each definition it wears, by its name on the screen. One whose definition no pack has is marked.
  - *Parts*: what other definitions are put together from.
  - *Characters*: personalities, uniforms, and the definitions in `variantmeshdefinitions/` that nothing names (scripts and the game's
    code may). The trolls, ents and Sauron, which TDD rides as mounts, are here too.
  - *Fauna*: the mounts, and what nothing names that is made for an animal's skeleton: one named `fauna_...`, with a tail, or without
    hands (`wce_render::unit_animation::is_animal`). Models that name no skeleton (TDD's wargs) have that of the mounts that wear them,
    here and in the viewport (`UnitCatalog::mount_table`).
  - *Ships*: what the ships' rows name with their parts, the files of the ships' folder, and what nothing names that has a model of
    that folder (a culture's copies, the campaign map's ships).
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
  (searched on a thread for a part's file), else the game's default. The unit's own definition (or its mount's) is replaced by the
  document; a part's file (a helmet's, a shield's) is worn where the unit's definitions reference it, at any depth (`Pins::focus`),
  else where the definition it was opened from does, and alone when neither does, which is said under the chips. One made for another
  skeleton than the soldier's (a boar, a horse, a character of `battle_personalities`) then stands on its own (`UnitModel::stand_as`):
  the character's animation table, else the table most units use of the skeleton its models name, else the skeleton as it is bound. One
  with a part made for `rome_man` (the cinematics' and the campaign's: `rome_man_game` and a face's 55 bones after it) stands on that,
  with a soldier's actions, as no table has it; the list of animations then has the clips of both skeletons. The example
  `unworn_skeletons_check` (`wce_render`) goes over them all. The faction is the one last picked in the *Colours* chip (the game's
  default at first) unless the file has its own: most `unit_variants` rows are any faction's and have no colours to show.
- **A definition in another** (`UnitTool::enter`): the folder at the right of a reference's row, a double-click on it, or *Open it* in
  the Inspector opens the file on the same soldiers, seen as they were. The way to it stands above the tree; a click on a part of it
  goes back there, with what was selected. The mouse's side buttons go back to the outer definition and into the inner one again
  (Alt+Left and Alt+Right too; Settings > Shortcuts), wherever the mouse is and whatever menu is open (it closes). A definition picked
  in Units is under none: nothing leads back from it.
- **Men** (the *Preview* chip): 1 to 16, in one rank up to five and in ranks behind it from six on; the camera moves so that all are
  seen and keeps its direction. They stand as far apart as the unit does in close formation (`unit_spacings`), what no unit wears by
  its size; the camera is farther from what is bigger than a rider. The button beside it puts other men there (the next seeds, of the
  editor's generator, not the game's).
- **Close up** (`come_close`; `Viewport::set_close_up`): the game's battle camera cuts what is nearer than 1 m. In this tool the near
  plane comes as near as 5 cm while the eye is by the men or the ship (and the orbit camera as near the ground), and goes back to the
  game's a few metres off, so that far depth keeps its precision; the orbit camera goes to 15 cm of its target.
- **The stage's weather** (`weather.rs`) is set as a tile's: chips at the top left of the viewport (climate, season, precipitation,
  time of day, climate change; the cloud lists the files they let through, with the campaign and snow attrition filters, or every
  `.environment` of the packs, and a click lights the stage with one; the pencil opens the file that lights the stage in the Weather
  tool, the game's default light too, and a save there shows on the stage), on the packs' variation database (campaign `default_map`
  until one is picked, always a land battle); a filter the file no longer passes gives way to the first dry one without snow that does.
  Climate and season pick the ground's grass too (`terrain/textures/battle/<climate>/grass/0_<season>_diffuse.dds`, else the climate's
  summer, else the default climate's).
- **Pins** force what a slot shows (the seed's, nothing, or an alternative), a mesh's tint and its `.texture_array` decal; by default
  the slots above the selected node show it (*Always wear the selected part*, in the *Preview* chip, with a button to let go of the
  pins). A pin changes only its node: each node draws from a generator of its own.
- **Only the selected part** (`isolate`): **I** or *Show only this* (the menus of a part and of a row, the button beside the
  Structure's filter) draws the selected node's parts alone, whichever node is selected next, until it is pressed again or nothing is
  selected; a line under the chips says so. **F** or *Look at it* puts the camera on them (`Tool::focus`), on all that stands there
  with nothing selected.
- **Structure** (`structure.rs`, laid out as the Tile tool's Scene panel): above the tree the unit that wears the file and its faction,
  and the file. With nothing open it has the nine definitions opened last (`[tools.unit] recent`; not those opened from within another)
  and the project's own, as pictures. One row per node, an arrow, its icon (the root, a slot, a mesh, a group of slots, a reference),
  its name (a model's or a file's without the folder; a long one is cut in the middle) and its details dimmed (attach point,
  probability, tints, decal); at the right edge a warning for its problems (dimmed on a closed node with problems below) and what the
  preview shows (a slot's eye: the seed's pick or nothing; an alternative's target: shown whatever the seed picks); a reference has the
  folder that opens its file in the eyes' column, its target left of that. A filter (slots, models, files), a toolbar
  (+ Slot, + Mesh, + Reference, Duplicate, Move up, Move down, Delete), a context menu per row (with Expand / Collapse all below;
  *Generate LODs...*: [lods.md](lods.md)), rename in place for a slot (F2, double-click; a new slot starts in it), the arrow keys,
  Delete, Ctrl+D, and drag and drop: a node among its siblings (one undo entry), a definition from Units onto a slot (a reference to
  it). The counts and the problems are at the bottom.
- **A slot's settings** (`slot_bar.rs`; at the top of the Inspector, for the selected slot or the one the selected node is in): its
  name; what its part *hangs from*, a list that is searched or typed into: the body, the weapon bones that the animations move, the
  points of the model above the slot (a name that none of them has can be used, with a warning beside it); how often it is *filled*, in
  percent (`probability`; no attribute is always). A ship's slot, and one that names several points, ticks them in the list, and
  *Another part on each point* (`use_different_attach_point_parts`) picks one of the slot's parts for each point in place of the same
  for all.
- **Inspector** (`inspector.rs`), below the slot's settings: a mesh's model, tints, decals, colour mask, imposter and meta data; a
  group's or the root's model and meta data; a reference's file; attributes the panel doesn't know as text. **Tints** are swatches: a
  click has the soldiers wear one and edits it below (colour, *Varies by*: `random_range`, percent of its brightness either way, with
  the darkest and lightest shown), *Any* lets the seed pick again; + adds one like the last or the chosen, and copy and paste take all
  of them to another mesh. **Meta data** is a word for the game; its files have only `female`, on groups of women's parts.
- **Tints and decals of what is worn** (`worn.rs`): for a slot, a group or a reference the Inspector has those of the meshes that the
  first soldier (or the ship) wears there, up to six; with more, a part below is to be picked. Those of the open file are edited there.
  Most parts are in files of their own: a click tries a tint or a decal on (`Pins::tints_in`, `decals_in`, by the file and the mesh's
  place in it, `AssembledPart::origin`) and changes no file; *Edit in <file>* opens that file at the mesh, on the same unit, and
  everything that wears it changes with it.
- **The viewport**: a click selects the part under the cursor (a ray against the soldiers' parts as posed that frame, on the CPU:
  `wce_render::skinned_geometry`); the selected node's parts are outlined as a selected building is (a `selection_mask` overlay of
  their triangles, made again each frame). A part from another file selects its reference. A right click on a part has *Show only
  this*, *Look at it*, *Hide* (and *Show the hidden*), *Open its definition*, *Generate LODs...* and *Delete*. There is no gizmo, so no
  mode strip and no snapping chip (`Tool::uses_gizmo`).
- **Pictures** (`thumbs.rs`, on the editor's thumbnail renderer, `wce_editor::thumbnails`, which the Create panel uses too): a slot's
  wardrobe is pictures, as are a texture array's decals (a click shows one, a second lets the seed pick); each
  file field shows a picture of what it names and a browse button (a grid of pictures or a list, filtered). Parts are
  rendered alone in the previewed unit's standing pose and colours, from the front; textures are a small mip decoded on the CPU. Those
  of the Units panel (`figures.rs`, put together on a thread) do not depend on what is previewed: a unit stands as in the game, mounted
  and in its own colours, any other definition is on a unit that wears it (else the game's default), a ship is at rest, seen from its side. Kept in the
  cache folder, without the sun's shadows, named by what they show, the project's own files among all that a definition is put together
  from included, so an edit
  of a part makes the pictures of all that wear it again. A field's browser lists only what its node's
  slot takes (`slot_kinds.rs`: per slot name, the folders that hold at least 3 % of what the game's definitions put in slots of that
  name, and the slot's own alternatives' folders; models and definitions apart from decals): a `helmets` slot's model lists helmets.
  *Only what '<slot>' takes* lifts it; a slot name the game never uses, without alternatives, lists everything. `unit_takes <slot
  path>` tells the folders; the example `slot_kinds` reports them for every slot name.
- **Wardrobe** (`wardrobe.rs`, `wardrobe_panel.rs`; a panel of its own, below the Inspector): every part that slots of the selected slot's
  name hold in the game's definitions (a model or a referenced definition), most worn first, as pictures filtered by kind and words; the
  slot can be picked in the panel too. A click tries a part on (`Pins::tries`), with its tints, decals and slots, whatever the slot's
  probability, without changing the file. *Keep* writes its element after the slot's alternatives (`Structural::Wear`, one undo entry);
  *Keep it alone* replaces them; *Put back* ends the trial. A kept part stays pinned in view. Script commands: `unit_try`, `unit_keep`.
- **A ship's definition** (`ship.rs`: one a `unit_variants_ships` row names, or whose root has `_dm1` slots) is drawn as the ship, not
  worn by a soldier: assembled as the game assembles a ship (its pieces intact, a part on every point of a list), with the oars and
  weapons of its naval unit's logic (the row's; with none naming the file, the unit whose ship's definition is named most like it;
  chosen in the *Preview* chip), as rigid meshes, its decal and weighted parts (the shields along the sides) and sails by the skinned
  path, and framed. Its origin is its waterline: it floats on the game's sea, in the pictures too. It moves as the tile's ships do
  (`move_ship`; `wce_render::cloth_sim`, [re/cloth.md](../re/cloth.md)): it rides the waves under its buoyancy spheres, its sails and
  ropes are the game's cloth in the game's one wind (30 along +Z, the ship's heading here, whatever the weather), its oars row.
  *Motion* and *Oars* in the *Preview* chip hold it, or its oars, still, and *Wind from* turns the wind, for the preview only: the
  sails do as on a ship of that heading to the game's wind, hanging when it is against the bow; still, it is level and its sails are as
  the file has them. A click picks the nearest part from the parts' triangles as they are drawn (the renderer picks only rigid meshes);
  the selection outlines the rigid parts by their entities and the sails and skinned parts by a mask of their triangles, which follows
  them. In ship mode the pictures show parts at rest, as the ship draws them (a sail on a soldier's palette came out empty). A ship's
  part file (`variantmeshes/_variantmodels/ships/<ship>/att_sas_01.variantmeshdefinition`: its sails) opened from within a ship stays
  on it, pinned where it is, with its edits; picked on its own it is drawn alone, without sea, oars or weapons, its sails in the wind,
  never on a soldier.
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
  fragments and `land_units` row), and **Put back the game's** in the timeline's list of animations removes them, and the events made
  for the unit only (it asks first). "Plays" shows the clip's file while an
  imported one plays.
- **Problems**: files the packs don't have (models, decals and the textures of their arrays, references), masks and probabilities out
  of range, attach points nothing has, references that come back to the file. A click selects the node. Below them, the previewed
  unit's animation data that doesn't load (`wce_render::unit_animation_check`, on a thread; the soldiers' table, then the mount's),
  each with the slots it is wrong for: tables, fragments, skeletons, clips and metadata missing or unreadable, hand poses the table
  hasn't, a clip made for a skeleton that isn't there, the files of props and splices. The preview passes over these, so a weapon held
  wrong is looked for here first. The example `unit_animation_problems` (`wce_render`) reports them for every unit's table.
- **The viewport's chips** (`view.rs`; at the top right, left of snapping and the camera, as the Tile tool's). None of them changes a
  file of the game's; what isn't as the game would show it is said under them:
  - *Preview*: what the men play (a button with a searchable list of the unit's actions and of every clip in `animations/` made for
    their skeleton, whose headers are read on a thread when it is first opened; the timeline below plays and holds it); how many men;
    the **skeleton** of each over him as he is posed, with its name, his mount's, and that of what he holds when it has a clip of its
    own (a bow), the cursor on a joint naming the bone; the **mount** shown or hidden while the animation is a rider's (one on foot
    shows none), or over a mount's definition the **rider**, with the men a howdah carries; the **field of view** (10° to 120°; 60°,
    the Assembly Kit's Variant Editor's, until it is changed; [re/variant_editor.md](../re/variant_editor.md); the orbit camera moves
    with it, so that the man keeps his size and only the perspective widens or narrows); the **LOD** (`RenderSettings::lods`, its
    `all`: everything at one whatever the distance, a part with fewer at its last; the list has one soldier's triangles at each, and
    the LODs window's *Show* goes before it for its own model); the **sun**'s direction and height, for the preview only, as **Ctrl+L**
    held over the viewport with the mouse moved (`unit.sun_drag`): it stays when another weather is picked, until it is put back or the
    editor closes, and the file's ambient light and sky stay; the **ground**, or a ship's **sea**, shown or not; a ship's **motion**;
    what is shown of the selection.
  - *Colours* (`colours.rs`): the faction whose colours are worn, and *The unit's own colours* in their place
    (`unit_variants_colours`): ticked, the three colours can be changed, show at once, and are written to the project's table when the
    picker is let go; unticked, the project's row goes. A row of the game's can be changed but not taken away.
  - *Card and portraits*: the window below.
- **The camera's views** (`cameras.rs`; in the viewport's camera chip): *Look at* fits the whole man, his upper body, head, feet or the
  selected part into the picture, as he stands at that moment; *From* goes to a side of him; both are lists. *My views* saves where the camera is under a
  name (`[tools.unit] views`, in metres), for any unit. Script command: `unit_camera`.
- **Unit cards and portraits** (`card.rs`; the last chip): a window that draws the previewed soldier alone on a clear ground, in the size
  the game has: a **unit card** (64 x 152), a **porthole** (180 x 240) or a **unit portrait** (64 x 152, or that of the picture it
  replaces). Its camera and sun are its own, remembered for each kind; the ambient light is that of the stage's weather. Drag turns,
  right drag moves, the wheel comes nearer; the sliders do the same, and *Frame* puts him as the game's pictures have him, or all of him
  in it. *Armed* takes his weapons and shield away; *Shuffle* puts another man there (the preview's next seed; what is pinned stays);
  *Look ahead* finds the moment of the animation at which his head is straight, which a portrait starts with.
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
- **Animation** (`timeline.rs`, `speaker.rs`; a panel below the 3D view): what the soldiers play is picked at its left, one of the
  unit's actions or any animation made for its skeleton; beside it the take, as an action may have several, played one after the other.
  The clip the first soldier plays is on a timeline, with a lane for each group of events: sounds, hands and face, weapons, hits and
  shots, effects and props, other animations. A mark is dragged to its moment (to the clip's frames; Shift: freely), and the soldier is
  shown at it; one that lasts has ends to drag. A click on the lanes moves the playhead, a right click adds or removes, Del removes.
  The selected event's values are at the side, with pickers for sounds, bones, effects, models and clips. **Footsteps** puts them where
  the feet land; **Events of...** takes those of one of the unit's actions, fitted ([importing.md](../importing.md), "Events of an
  animation").
  - A change is kept when the mouse lets go, in the project; Ctrl+Z undoes it, although the definition isn't changed. A button puts the
    game's events back.
  - For whom it is (`own_events.rs`): the game's animations share these files, so where others use them *Changes for* has **This unit**
    (the usual choice) and **All that use it**, and the tooltip tells who the others are. *This unit* copies them to
    `animations/units/wce_<unit>/`, named by the unit's own table and fragments ([importing.md](../importing.md), "Animations and
    skeletons"). So does a first event of an action that has none. Undone, or put back, nothing of it stays. An imported clip's are
    beside it, and beside its source.
  - **Use for...** gives an animation that is played by itself, the game's too, to one of the unit's actions, with its events. Events
    made for one the game has none for are heard in the game only then.
  - The speaker button plays the sounds with the soldier (`wce_audio::mix`): other variations each round, on the ground and in the
    armour that are the banks' defaults, louder than in the game. It is on until it is turned off, which is remembered; the game's
    banks are read the first time there is something to hear.
- Script commands: `unit_preview`, `unit_seed`, `unit_select`, `unit_pin`, `unit_set`, `unit_edit`, `unit_play`, `unit_event`,
  `unit_clip`, `unit_isolate`, `unit_reorder`, `unit_click_part`, `unit_lods`, `unit_weather`, `unit_view`, `unit_card`, `unit_list`,
  `unit_new`, `unit_takes`, `unit_db`, `unit_export`, `unit_ready` (waits for the soldiers), `unit_summary`.
