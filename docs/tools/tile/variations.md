# Tile tool: Tile variations

## Tile variations

(combined projects; `wce_tile::variations`, `tile_document/edits/variations.rs`, `combine_ui.rs`, the Scene panel's
`shown_variation_checkboxes`; [plans/tile_variations.md](../../plans/tile_variations.md), the format in
[formats/tile_wce.md](../../formats/tile_wce.md)): a tile's variations (a settlement's `minor`, `small`, `medium`; random alternatives
`aa`, `ab`) as **one tile** the user works on, what they share kept once. Layers, groups, variation folders and terrain layers say
which variations they belong to (all by default); an export makes the variation it is asked for, everything that belongs to it and
nothing else. Only the editor knows combined projects: the kit and the packs get each variation as its own tile.
- **Combine** (Tile > Variations > Combine..., a tile of several variations not combined; `tile_combine [--ref <v>] [--align] <v>...`):
  the dialog lists the entry's variations, where each comes from (its project in the projects, else the kit, else the packs, decompiled
  when read) and the share of its instances the reference has too; none is ticked at first, and nothing combines by itself (opening a
  tile never offers it). The **reference** (the one sharing the most at first) is the project's first variation and gives the terrain's
  base. The scenes are merged (what every variation has once, the rest in folders for its variations, an instance whose height alone
  differs kept once with each variation's height); the terrains become **patches that build on each other**: each variation in turn,
  against what the patches so far give it, a 64 x 64 block it differs in goes into a "Variation patch" layer of it and every later
  variation with that block the same (`small`'s changes one layer of `small, medium`, `medium`'s own one of `medium` over it); heights
  are compared as each stores them. Files every variation has the same are kept once, the others in `variations/<v>/` (a decompiled
  tile's `decompiled_terrain` and `decompiled_vegetation` among them). **Align heights** (the checkbox): a level that is another's copy
  saved again with another height range (its ground a little higher or lower) takes that one's heights where it is the same (per block,
  read the way that agrees with it) and that one's range, and its buildings' own heights that only followed the shift go; its export
  changes there (the report says how much). Before anything is written each variation is written back from the result and compared with
  its source (its scene through the conversion for TEd, its maps, its files; an aligned one with its aligned heights). Then the
  projects that went in are moved to `<projects>/backup/combine/<when>/`, the combined project takes their place and the tile opens
  again. The kit and the packs are never written. The tile must be saved first.
- **The view: everything, with filters.** A combined project shows every variation at once, each element once; **Show:** over the Scene
  panel's tree (and Tile > Variations > Show; `tile_variations_shown <list|all>`) has a checkbox per variation: what belongs to no
  variation shown is hidden, as a hidden layer. A filter of the view, not an edit and not saved; the last one shown can't be unticked.
  One shown alone is exactly its tile, terrain too. An element several variations have that differs between them (a building's height
  on each level's ground) is drawn as the first shown variation it belongs to has it; the first shown is also the tile's own (its
  height range, what the editor makes over the terrain). The terrain is the base with the layers of the variations shown; the minimap
  follows.
- **Editing**: an edit changes every variation the element is in. A move moves each by the same amount (each keeps its own height on
  its own terrain); another value becomes the same in each. Something meant for some variations goes in a layer, group or folder of
  theirs: the Scene panel's **Variations** column (an element's own bright, inherited dimmed; a click on a layer's, group's or folder's
  ticks them; its header's left edge resizes it), the Inspector's checkboxes for a layer, a group or a folder (`tile_variations
  <list|all>`; an instance shows its folder's, read-only). The tree's context menu: **Move to a variation folder** (*Only in <v>*, *In
  all but <v>*; `tile_to_variation_folder <list>`) and **Split for a variation** (`tile_split_variation <v>`: the selection copied into
  a folder for it, the originals into one for the others, the copies selected; one undo step). **Tile > Variations > Tidy**
  (`tile_variation_tidy`) joins side-by-side folders with the same contents and takes away folders holding every variation of their
  parent, empty ones and those of no variation; no export changes. New elements go into the working layer and get its variations.
  Problems lists tags naming a variation the project does not have or the parent excludes, and folders of no variation.
- **Terrain patches**: the Terrain layers section has a variations button on every layer (its checkboxes in a popup) and **New layer
  for...** (the variations ticked): a patch of `small, medium` under one of `medium` builds a level on the one below. A layer in no
  variation shown is dimmed, and the section warns when the working layer is in none (the paint would not show).
- **Made per variation**: the procedural roads' terrain layers and pieces and the kit walls' height layers and layout are made for the
  tile's variation (the first shown), laid on its ground (their layers' owners name it); an export makes those of each variation it
  writes. The prefab references' ground is made for every reference, its layer of the reference's variations. **Generate SiegeAI**
  needs one variation shown alone: its layout goes into a layer of it alone (an earlier generated one of it replaced; the layouts in
  layers other variations share are left as they are).
- **Exports**: File > Export ticks the variations to write (all at first; the commands' `--variations a,b`). For Assembly Kit writes
  each in its folder of the kit and the entry with every row; As exported tile and To mod pack compile each; **Tile > Launch in game**
  asks which variation (`tile_launch_game --variation <v>`), with its deployment zones. Each is first written as a project of its own
  under `<projects>/build/variations/raw_data` (`variations::materialize`): its scene, its maps composed from the layers that are its
  (its height map in its row's range while the heights fit it, else in theirs, the entry written with it), its files. The map context
  and the Terrain tool find a combined project's variation the same way (`sources::find_tile`), written again when the project changed
  (a stamp).
- **Separate** (Tile > Variations > Separate > <v>; `tile_separate <v>`): the variation made a project of its own again in its folder
  and taken out of the combined project (what only it has, the layers only it has); the others are checked to stay as they were before
  anything is written, and the old files go to `<projects>/backup/separate/<when>/`. The tile is saved first and opened again. The last
  variation separated leaves no combined project.
