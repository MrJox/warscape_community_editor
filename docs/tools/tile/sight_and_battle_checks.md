# Tile tool: Sight points and battle checks

## Sight points

(`WceSightPoint`; not TEd's): (every length here is the game's metres: a sight point's eye, men and range rows, the units' projectiles
as their tables give them, the checks' own eyes, men, steps and ranges; the grid is in the scene's units, half of them on a battle
tile, and is told so, `Grid::metres`, the projectiles going in through `Projectile::in_units`; until 2026-11-29 the projectiles'
ranges, speeds and gravity and the eyes went in unconverted, so the shooting reached twice as far and the men were twice as tall) the
Create panel's References category places a point whose view of the tile is shaded on the ground: green where a man standing there is
seen whole (from his shins, `wce_tile::sight::LOW_M` 0.3 m, to his head), amber where only his head shows, red where he is hidden,
nothing past its range. Its rows: *Eye height* over the ground under it (`sight_eye_height`, 1.7 m; the *Line of sight* section's *Eye*
presets on foot 1.7, mounted 2.5, elephant 4), *Men's height* (`sight_target_height`, 1.8 m) and *Range* (`sight_range`, 500 m; the
unit's range instead, read only, while its unit shoots), all metres. The section below the grid (`sight_ui.rs`, rows lined up with the
grid's: `styled::inspector_row`) has the presets, the *Unit*, what it *Shoots*, the *Arcs*, the *Ground* shares keyed by the shading's
colours and the *Firing check*. A point on a wall or a roof stands on its top. The visible points' views are shaded as one (each cell
as well as the best of them sees it); a hidden point drops out; the ground views chip's *Line of sight* (`TileDisplay::show_sight`, on)
turns the shading off. What hides: the heights, the building pieces' tops (`ModelTop`, as the polygons' covers; procedural walls'
previews too) and the trees drawn (the generated list and the static instances: a column over 0.7 of each model's width, from 0.3 m
over its foot to its top, which a ray goes through 8 m of before it is stopped, `FOLIAGE_OPAQUE_M`: one tree hides little, a wood hides
what is in it). The tile only, on a grid of about 768 cells along its longer side (1 m cells at most; 1.33 m on an 8 x 8), worked out
on a thread (`tile_document/sight.rs`): again at once when only the points changed, once the tile has been still for 0.3 s when what
hides changed; nothing is looked at while nothing moved (the history, the heights, the scene's entities, the tops and bounds known).
Painted as the polygon areas are (`areas.rs`; so on the walls, roofs and trees there too, in the colour of their place on the
ground): the cells' colours with single specks folded in (a 3 x 3 majority), each colour's share blurred (two box blurs of a cell) and
cut against the strongest other colour's by marching squares over a lattice (2 m nodes on a 4 x 4, 4 m on an 8 x 8), the cells wholly
in one colour joined into rectangles, the rest filled piece by piece and the edges as ribbons. A view with its areas takes about 0.18 s
on a 4 x 4 farm (15 845 trees), 0.3 s on `western_city_a`; taken off when another tool is switched to. Kept in tile.wce only, never written for the Assembly Kit or the game. ASSUMPTION: geometry
only; the game's own spotting rules (how a unit sees, hides in a wood, what its stance changes) are not researched. Command:
`tile_sight [on|off | unit <key|none>]` (each visible point's share seen whole, partly and not at all, or hit, hit by an arc only and
out of reach).

## Shooting range and the firing check

A sight point's *Unit* (`sight_unit`, a `main_units` key; the Inspector's combo lists the units that shoot, and picking one sets the
eye to a man on foot or a rider) makes it show what that unit can shoot from there instead of what it sees: within its projectile's
range (`land_units.primary_missile_weapon` -> `missile_weapons.default_projectile` -> `projectiles`: `effective_range`,
`minimum_range`, `max_elevation`, `muzzle_velocity`, `gravity`; read with the references' `UnitCatalog`, `Missile`), green where a shot
lands on a man's chest (`wce_tile::sight::AIM`, 0.55 of his height) and he is seen, amber where a shot lands but he is not seen, red
where nothing gets there; nothing under the minimum or past the range. A shot is a parabola at the muzzle velocity (`Projectile::arcs`,
`Grid::arc_clear`), stopped by the ground, the buildings' tops and 8 m of foliage as a sight line is. *Arcs: Low and high*
(`TileDisplay::sight_high_arc`, Low) lets the high arc count, up to the projectile's highest elevation: Attila's archers allow 88
degrees, so with it nearly everything in range is reached (a projectile that can't go over 45 degrees has no high arc on flat ground:
the row says so). *Firing check* (`TileDisplay::firing_unit`, `tile_firing [<unit>|off] [arcs low|high] [worst n]`) looks at every
firing position of the shown buildings and walls, the procedural walls' pieces too: the formation lines whose action shoots
(`tech::FIRING_ACTIONS`: `LowWall`, `HighWall`, `Window`, the four `Crenel*`; `Overflow` rows wait), every 2 m along each, a man 1.7 m
over the line (`FIRING_EYE`; ASSUMPTION: the line is at his feet), and how much of the ground within the range and 45 degrees either
side of the line's facing (`FIRING_ARC`) he reaches (`sight::coverage`, about 40 cells along the range); each position's stretch is
drawn over its line with a tick the way it faces: green 75 % or more (`FIRING_GOOD`), amber 40 % or more (`FIRING_POOR`), red less,
grey facing no ground on the tile, blue under a roof (the solid surface over it 1 m above the man's head, `FIRING_ROOF_M`: a tower's
window, which a grid of tops can't judge). On `western_city_a` (medium) with `att_rom_sagittarii`: 2 743 positions, low arc 237 poor
and 111 under a roof, both arcs none poor; about 0.25 s with a sight point. ASSUMPTIONS: no air resistance (`high_air_resistance`
unused; `fixed_elevation` and `trajectory_sight` not read either), the world's 9.81 m/s² where the table gives no gravity, the arc the
engine takes and when it refuses to fire not traced (a Ghidra spike on the firing solution is the next step).

## Battle checks

(the Tile panel's section, `battle_ui.rs`; `tile_document/sight.rs`, `wce_tile::sight::{reach_union, sight_union, exposed,
zone_stats}`; `tile_battle [defenders <unit>|off] [shade off|reach|sight] [attackers <unit>|off] [zones on|off] [arcs low|high]`): the
sight grid and ballistics of the sight points, applied to the battle the tile is for. *Defenders*: the unit on the walls (the firing
check's, `TileDisplay::firing_unit`) and a shading of the ground in front of the firing positions (`TileDisplay::defence_view`) by what
they cover together, from a position every 4 m of each firing line (those under a roof left out), facing as the firing check has them:
*Shading: Can't hit* (`DefenceView::Reach`: green hit and seen, amber hit only by an arc, red in range of a position but hit by none:
the dead ground where attackers are safe) or *Can't see* (`DefenceView::Sight`, within 500 m, no unit needed: red where nobody on the
walls sees a man standing, the blind approaches; amber heads only); worked out on every other cell, drawn as the sight points' areas
are (the sight points' own views are not drawn meanwhile). *Attackers*: their unit that shoots (`TileDisplay::attack_unit`): every
firing position (each 2 m) marked a little over its line, pink where that unit can land a shot on a man there from somewhere in the
attackers' deployment zone (`alliance_id` not 1, as the siege layout takes it; additive polygons less subtractive ones, guerrilla ones
left out; about 1500 points over it, the nearest first), blue where it can't. *Deployment zones* (`TileDisplay::fairness`): each
alliance's zone against the other's: its area, its mean height against the tile's, the share of it higher than the other's mean, the
share under cover (a tree's crown or a building), the share of the other zone a man in it sees (from about 64 points of it, within 1000
m), and its middle's distance to each capture point (in exported layers). All on the sight job's thread, with its grid; on
`western_city_a` with `att_rom_sagittarii`: 0.7 s the reach shading (3 % of the ground in front is dead ground), 1.4 s the sight
shading, the attackers' check and the zones under 0.2 s. The section is laid out as the sight point's Inspector rows are
(`styled::inspector_row`; the helpers shared from `sight_ui.rs`): each side's *Unit*, what it *Shoots*, its *Positions* keyed by the
colours they are drawn in (the firing check's classes; pink can be hit and blue can't, with the nearest shot's distance), *Shading* as
segmented Off / Can't hit / Can't see and its *Ground* shares keyed by the shading's colours, the one *Arcs* setting (every check's and
the sight points'), and the zones' *Compare* toggle with a table of the two zones side by side (Defenders, alliance 1; Attackers when
there is one other alliance). The header shows swords while a check is on; `tile_battle` opens the section and scrolls to it.
