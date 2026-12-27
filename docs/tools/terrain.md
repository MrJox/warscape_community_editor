# Terrain tool (`wce_terrain_tool`)

Behind the `terrain` feature (on by default, not in releases); the plan, its decisions and what is open are
[plans/terrain_editor.md](../plans/terrain_editor.md). It replaces the Assembly Kit's Terry: a battle or campaign map
(`terrain/battles/<map>`, `terrain/campaigns/<map>`) opens as a `MapDocument`, read on a worker (a kit map is filled as BOB fills it)
and streamed around the camera (`wce_map_view::MapView`). Kit maps of Attila and Thrones of Britannia are edited in their raw form;
Rome 2's maps, which exist only built, are edited in that form. The **Map** panel picks the map and shows it from above (the rings, the
view distance); the **Terrain** panel has the editing sections: the LF brush, cell layers, explicit tiles, placements, Terry entities,
the land LF region as a 16-bit PNG, validation (*Check the map*), Export (*Export built files...*, also File > Export > Built files...,
`terrain_export`) and *Launch in game* (`terrain_launch`, as the Tile tool's). Save writes into the projects folder: a kit map into its
kit layout (`assembly_kit/raw_data/terrain/battles`, `.../campaigns`), a built map its working files. Commands start with `terrain_`
(`help` lists them).

## Armies, navies and agents

The Terrain panel's section of a campaign map whose start is edited as tables (section "Campaign start"). Every edit is one undo step
on the project's `start_pos_*` tables; the figures are drawn from the tables, so they show it at once. Export makes the campaign's
`startpos.esf` from the tables.

- **Edit on the map:** click a figure to select it, drag it to move it. The hex under it is green where it may start and red where not:
  armies and agents on land or in a settlement of their faction's, navies at sea, one to a hex. The other generals of its faction on
  its hex go with an army. Mountains and other ground nobody can walk on are not known, and not checked.
- **New:** the faction, army, navy or agent (the kinds the faction has), and for a force who leads it: a new general, with one of the
  faction's names, or one of its generals who leads nothing. "Place on the map", then a click. A new navy has one ship besides its
  flagship, as the game takes none without.
- **Inspector** (a selected one): faction, name, family name, looks (the character art set; empty: the game draws one), where it
  starts, the general's own unit, and the units: add, replace, copy, remove, the percentage of its men it starts with. Up to 20 units
  with the general's. Units the faction can't recruit are listed on request and allowed ("Check the map" tells of them). The game
  orders the units.
- **Disband** takes the force away and the general off the map; **Delete** the character with it. A faction's leader can't be deleted
  or given to another faction.
- **Command:** `terrain_army` (its usage lists the forms), for scripts.

