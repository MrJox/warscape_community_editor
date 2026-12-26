# LOD generation for rigid models

**Status** (2026-12-26, branch `feature/lod-generation`): steps 1 to 3 and 5 are done and checked in the editor; step 4 lacks a
person's look in the game. What it does now: [tools/lods.md](../tools/lods.md). Next: that look, a look at units, then steps 6 to 8.
Harness:
`lod_check` (example of `wce_lod`). Attila (RMV2 version 6) first.

Goal: make the lower LODs of any `.rigid_model_v2` in the editor, at least as good as the ones Creative Assembly shipped, keeping
textures, shading, bone weights and **the original silhouette**, with no side of a surface lost, with few settings.

## Summary

- **Feasible.** Reading and writing RMV2 was done (`rpfm_lib`, byte-exact); only the simplifier and its UI were missing.
- **Simplygon can't be used**: paid per title and closed, while this repository is GPL-3.0-only. Unreal's code can't be copied either.
  `meshoptimizer` (MIT) is the library candidate.
- **A prototype already matches or beats the game's own LOD 1 and 2 on most types** at the same triangle counts. It is weaker on the
  farthest LODs (under about 100 triangles) of buildings, ships and siege gear.
- **Trees need a method of their own**: leaves are cards the shader expands, and the last LOD is a billboard with its own texture.
- **The need is real**: 1,761 of 7,568 models in TDD's packs have no real LODs, about 1,040 of them with 500 triangles or more.

## Vanilla ratios

Measured on 7,591 vanilla models (the tiles' own models under `terrain/tiles` left out). Triangles left as a share of LOD 0, median
(middle half in brackets), over models with several LODs and at least 50 triangles.

| Type | Models | LOD 0 triangles (median, all) | LOD 1 | LOD 2 | LOD 3 | LOD 4 |
|---|---|---|---|---|---|---|
| Heads and skin | 654 | 4,524 | 73 % (71-73) | 52 % (50-52) | 21 % (20-23) | |
| Clothes | 405 | 932 | 70 % (63-75) | 36 % (29-41) | 17 % (12-21) | |
| Armour | 157 | 816 | 66 % (59-73) | 34 % (30-40) | 16 % (13-20) | |
| Helmets | 248 | 699 | 58 % (50-65) | 23 % (18-30) | 8 % (6-12) | |
| Hair, beards | 148 | 686 | 64 % (53-74) | 35 % (23-44) | 23 % (11-27) | |
| Cloaks | 96 | 1,422 | 53 % (43-59) | 19 % (9-24) | 7 % (3-10) | |
| Shields | 184 | 320 | 54 % (50-62) | 21 % (15-28) | 9 % (4-13) | |
| Weapons | 171 | 408 | 51 % (42-64) | 21 % (16-29) | 10 % (8-14) | |
| Accessories | 110 | 184 | 70 % (60-73) | 20 % (11-35) | 11 % (7-16) | |
| Horses and other animals | 160 | 961 | 71 % (63-79) | 39 % (30-49) | 26 % (14-35) | |
| Battle buildings | 1,348 | 1,025 | 64 % (50-73) | 33 % (18-42) | 13 % (7-21) | 4 % (2-8) |
| Ship parts | 428 | 3,823 | 77 % (66-87) | 59 % (44-78) | 35 % (21-48) | 7 % (2-11) |
| Siege vehicles | 46 | 248 | 64 % (50-77) | 58 % (13-71) | 3 % (1-3) | |
| Artillery | 30 | 3,734 | 74 % (19-83) | 37 % (1-70) | under 1 % (6 models) | |
| Trees and shrubs | 173 | 94 | 48 % (41-54) | 15 % (9-20) | billboard | |
| Grass | 136 | 152 | 56 % (50-58) | 21 % (18-35) | | |

- **Switch distances** are the same nearly everywhere: 100, 200, 400, 500 m.
- **Rule of thumb**: each step keeps 50 to 75 %, then 40 to 60 %, then 30 to 50 % of the one before.
- **No LODs at all**: all campaign settlements, 72 naval models, 133 of 180 siege pieces and 627 of 2,099 building pieces.
- **Deviation from LOD 0** (95th percentile, share of the model's size) at LOD 1 / 2 / 3: clothes 0.8 / 1.4 / 2.3 %, helmets 1.1 / 2.9
  / 4.4 %, buildings 0.4 / 1.1 / 1.9 % and 3.7 % at LOD 4. These are the measured thresholds to stay within.
- Materials and textures stay the same through the LODs (over 90 % of models; billboards and a few buildings differ). The bones per
  vertex stay too, but for 32 cinematic heads that go from 4 to 2.

## Prototype against the game's LODs

A simplifier written for this check, run on every second vanilla model with several LODs (2,179; vegetation left out) down to exactly
CA's triangle counts. Median values, prototype / CA; lower is better.

| Type | Deviation LOD 1 (%) | LOD 2 | LOD 3 | Shading angle LOD 2 (deg) | Bone weight moved LOD 2 |
|---|---|---|---|---|---|
| Heads and skin | 0.04 / 0.34 | 0.13 / 0.46 | 0.41 / 0.76 | 1.5 / 7.5 | 0.022 / 0.054 |
| Clothes | 0.22 / 0.90 | 0.71 / 1.46 | 1.73 / 2.27 | 12 / 32 | 0.060 / 0.088 |
| Armour | 0.24 / 0.76 | 0.80 / 1.31 | 2.19 / 2.00 | 13 / 30 | 0.054 / 0.111 |
| Helmets | 0.47 / 1.05 | 1.81 / 2.71 | **5.19 / 4.11** | 22 / 46 | - |
| Cloaks | 0.47 / 1.25 | 1.21 / 1.98 | 2.70 / 2.92 | 30 / 63 | 0.108 / 0.131 |
| Shields | 0.55 / 0.76 | 2.07 / 1.91 | 4.11 / 4.35 | 7 / 13 | - |
| Weapons | 0.11 / 0.16 | 0.46 / 0.36 | **1.02 / 0.74** | 8 / 12 | - |
| Accessories | 0.26 / 1.01 | **3.22 / 1.68** | **13.2 / 3.84** | 37 / 53 | - |
| Animals | 0.16 / 0.51 | 0.74 / 0.96 | 1.17 / 1.25 | 7 / 13 | 0.044 / 0.074 |
| Battle buildings | 0.18 / 0.35 | 1.03 / 1.08 | **5.97 / 1.90** | 16 / 24 | - |
| Ship parts | 0.01 / 0.01 | 0.03 / 0.07 | 0.12 / 0.19 | 0.8 / 2.2 | - |
| Siege vehicles | 0.00 / 0.18 | 0.05 / 0.27 | **5.60 / 4.49** | 1.2 / 4.8 | - |

- Building LOD 4 is 11.0 / 3.7 %, ship LOD 4 1.6 / 1.5 % (but a worse shading angle, 47 / 41 degrees).
- Every written file read back, with LOD 0 unchanged.
- Speed: 12 ms for a typical model's LOD 1, 1.2 s for one of 177,000 triangles.
- Seen in offline pictures: LOD 1 and 2 of heads, trousers, sleeves, ship hull and rubble look like LOD 0. Faults: a helmet lost its
  spike at LOD 2 and broke at LOD 3 (55 triangles); a saddle strap left a loose piece in the air; a sleeve has dents at 96 triangles.
- **Limits of this check**: "deviation" is the distance to LOD 0, and CA may have simplified on purpose. Nothing was seen in the game
  or drawn by the editor. Simplygon and Unreal were not compared.

## Holes and silhouette

Opaque models are drawn with back faces culled (only trees, ropes and campaign vegetation are two-sided), so a lost sheet is a hole
from that side. Measured from 14 directions with culling on every eighth model (544). *Outline*: pixels gained or lost, in % of LOD 0's
picture. *Holes*: pixels inside it where nothing, or only something far behind, is seen. Means, outline / holes:

| LOD | CA | Prototype | With limits | Triangles the limits add: median, mean |
|---|---|---|---|---|
| 1 | 6.4 / 3.3 | 2.5 / 1.5 | 0.6 / 0.2 | 0 %, 17 % |
| 2 | 10.1 / 7.7 | 8.7 / 6.8 | 2.4 / 1.0 | 0 %, 87 % |
| 3 | 15.0 / 14.1 | 15.2 / 14.2 | 4.8 / 2.1 | 26 %, 156 % |
| 4 | 18.9 / 24.8 | 30.9 / 35.3 | 7.9 / 7.9 | 339 %, 703 % |

- **Limits**: measure the result, and add triangles until outline and holes are both within 2 / 4 / 8 / 12 % at LOD 1 to 4 (or LOD 0 is
  reached). This is what works. The pictured helmet keeps its spike and shell (197 triangles instead of 55), the saddle its straps.
- The holes are surface that is missing (parts dropped, shapes collapsed), hardly ever faces turned round: 0.1 % at LOD 1 and 0.5 % at
  LOD 2, CA 0.8 and 2.7 %. Forbidding faces to turn changed nothing.
- Making parts that shape the outline dearer to drop helps little alone (outline 2.5 to 2.1 % at LOD 1, 8.7 to 8.2 % at LOD 2). Never
  dropping parts is worse from LOD 2 on: the triangles then lack elsewhere.
- The limits cost too much for layered fur and hair (a mantle: 915 triangles instead of 142) and for building LOD 4 (six times and
  more). So they need a triangle ceiling, and those cases a method of their own ("Far LODs").
- Not tried: moving kept vertices to hold the outline, as CA's LODs seem to do. It would cost the exact normals, UVs and weights.

## Generators compared

198 vanilla models of 13 types, each reduced to the triangle count of CA's own (hand-made) LOD, then judged alike. *Picture*: mean
colour difference from LOD 0 in 14 textured, lit views with back faces culled, in % (lower is better). *O / H*: outline change / holes,
in %. Only LODs where every tool gave a result are averaged (196, 180 and 138).

| | LOD 1 picture | O / H | LOD 2 picture | O / H | LOD 3 picture | O / H |
|---|---|---|---|---|---|---|
| CA, by hand | 3.0 | 4 / 3 | 4.7 | 9 / 6 | 6.8 | 13 / 13 |
| Prototype | 1.2 | 2 / 2 | 3.0 | 6 / 4 | 6.0 | 14 / 11 |
| meshoptimizer | 1.5 | 3 / 3 | 3.2 | 8 / 6 | 6.4 | 19 / 17 |
| Blender 5.2 Decimate | 2.1 | 2 / 1 | 3.9 | 5 / 2 | 6.2 | 12 / 8 |
| MeshLab, quadric with texture | 2.4 | 3 / 1 | 4.5 | 7 / 6 | 7.2 | 15 / 16 |
| Better of prototype and meshoptimizer | 1.1 | | 2.7 | | 5.4 | |

- Units: meshoptimizer is level with the prototype or a little better (LOD 2: 3.1 against 3.4). Buildings, ships, siege vehicles and
  artillery: the prototype is clearly better (LOD 2: 2.2 against 3.3), as meshoptimizer drops thin loose parts such as posts.
- meshoptimizer takes about 1 ms a model, the prototype 12 to 19 ms. It overshoots CA's triangle count (by over 10 %) in 9 % of LOD 2
  and 17 % of LOD 3; the prototype in 1 % or less. MeshLab overshoots in 21 % and 50 %, so its row is flattered.
- With the silhouette limits (triangles at most tripled) both come to about 1.8 at LOD 2 and 4.0 at LOD 3.
- CA wins at LOD 3 on helmets and on some buildings: by hand, unseen inner faces go first and overlapping parts become one. No
  simplifier tried does that. Going by pictures (step 5, "Far LODs") does the first.
- CA's score is held down on purpose-made changes too (hidden insides removed, other textures), so "beats CA" means nearer to LOD 0.
- Settings used: meshoptimizer with normals 0.5 and UVs 1.0, moved vertices, parts dropped only when needed, permissive when the target
  is missed; MeshLab with boundary and normal preservation; Blender's collapse at defaults. Blender and MeshLab keep no normals or bone
  weights of their own here: both were taken from the nearest LOD 0 surface.

## Library or our own

| Option | Licence | Verdict |
|---|---|---|
| Simplygon | Commercial: list price $42k per title and year, indie from $6,300 a year (its site, 2026-12-26). The evaluation terms forbid distribution and commercial use | No. A closed SDK can't be shipped in a GPL-3.0 program either |
| Unreal Engine 5 | Its EULA bars combining engine code with GPL code | No code; its documented behaviour (quadric simplification, prioritised bones, locked edges) is a fair reference |
| meshoptimizer 1.3, crate `meshopt` 0.7.0 | MIT; the crate MIT or Apache-2.0 | **Good, second to ours on structures**: attribute-aware, locks, crossing seams, dropping loose parts. C++, built by the crate |
| The prototype's method, rewritten properly | ours | Works today, no dependency; the far LODs need more work |

Chosen: our own method alone. With the limits both came out equal, so `meshopt` isn't worth a dependency yet; it could come back as a
second attempt for each LOD, keeping whichever is nearer to LOD 0. Whoever holds a Simplygon licence could run it as a separate program
on exported models; the editor would not contain it.

## How it should work

1. Join all drawn meshes of LOD 0 into one, so the material borders stay closed and the triangles go where they are needed.
2. Collapse edges by quadric cost over position, normal, UV and bone weights. **Collapse only onto existing vertices**: each kept
   vertex keeps its exact normal, tangent, UVs, bone indices and weights.
3. UV seams, hard edges and open borders move only along themselves; seams are crossed only when the target can't be reached otherwise.
4. Small loose parts go when their loss costs less than the next collapse; a part that shapes the outline (a spike, a crest) counts
   more.
5. Stop at the triangle target, then check deviation, outline and holes (back faces culled) and add triangles until they are within the
   limits or the ceiling is reached. The result says which limit decided, and warns when one is not met.
6. Each LOD from LOD 0, never from the previous file LOD. LOD 0 is never touched.
7. Far LODs of rigid things go by their pictures ("Far LODs").

## Faces the game's LODs leave out

Measured on 461 vanilla clothes, armour, cloaks and helmets. *Openness*: the share of rays from a face's front that leave the model.
Area CA's LOD 3 leaves out, by the openness of the smooth patch it belongs to:

| Openness | 0.2 | 0.3 | 0.4 | 0.5 | 0.6 | 0.7 | 0.8 | 0.9 |
|---|---|---|---|---|---|---|---|---|
| Clothes | 99 % | 89 % | 68 % | 17 % | 6 % | 8 % | 5 % | 3 % |
| Armour | 70 % | 71 % | 48 % | 59 % | 14 % | 32 % | 19 % | 4 % |
| Helmets | 65 % | 89 % | 83 % | 76 % | 46 % | 41 % | 27 % | 15 % |

- So linings are recognised by openness. Caps that close an opening are open themselves (a trouser waist: 0.78, as the legs' outside);
  CA drops them in 14 to 39 % of cases on clothes, hence a choice of its own, off by default.
- Buildings, ships and siege gear show no such break: an early rule took outer walls of a ruined fort. Only what no view sees goes
  there.

## Far LODs

Why the first version missed its limits there: a quarter to a third of a building's triangles show from nowhere, many models are a
hundred loose parts with a budget of 200 triangles, and quadrics know neither. A shell (hull) of new vertices was not tried: it would
need textures of its own. Instead the last steps are chosen by what they change in small pictures. 93 vanilla models, share within the
limits, and triangles against the target (mean):

| | LOD 3 before | LOD 3 by pictures | LOD 4 before | LOD 4 by pictures |
|---|---|---|---|---|
| Buildings (57) | 65 %, 1.9 | 98 %, 1.4 | 42 %, 2.4 | 82 %, 1.7 |
| Siege vehicles (16) | 56 %, 2.3 | 100 %, 1.4 | | |
| Ship parts (20) | 100 %, 1.0 | 100 %, 1.0 | 100 %, 1.3 | 95 %, 1.1 |

- With the 96 triangles always allowed, LOD 4 is within its limits for 95 % of 106 other buildings, with twice CA's triangles; CA's own
  are within them for 38 % of the 16 measured.
- Outline and depth alone put the wrong bit of an atlas on far walls and shaded gables wrongly: shading and texture place had to count.
- Pictures of 96 pixels instead of 64 gained nothing in outline and holes (they do in the look: below).
- LOD 2 by pictures was worse for weapons (60 instead of 100 % within): 64 pixels are too few from 200 m. At LOD 3 weapons went from 55
  to 85 % and accessories from 54 to 88 %.
- A tower lost its base to the rubble on its top, also in the first version: seams could only be crossed when nothing else was left,
  and rubble is all seams. They may now be crossed from a cost of 1e-5 on; no kind got worse.

### Second round, after a look at three of TDD's buildings

`gondor_tower_medium_1`, `gondorean_reskin_new_3` and `dome_of_stars`, judged by a person in the editor: LOD 4 and sometimes
LOD 3 looked odd although their outline and holes were within the limits.

| Seen | Cause | Now |
|---|---|---|
| A tower's roofs float at LOD 4: the columns went | The picture was framed by the model's ball: a tower was 13 pixels wide, a column less than one | The model fills the picture, 96 pixels |
| A wall with pilasters crumples at LOD 4 | Nothing asked for more triangles when only the shading was wrong | A limit on the look: 1 / 2 / 3 % at LOD 2 / 3 / 4 |
| Bright patches of sills on walls | A normal turned by 90 degrees counted half | It counts whole |
| A dome has bites at LOD 2, and LOD 3 looked better | LOD 2 went by quadrics | Buildings, props and ship parts go by pictures from LOD 2 |

- It costs triangles: LOD 4 has about six times CA's (median of 71 vanilla buildings, most of them small: 50 to 550 triangles), LOD 3
  2.5 times, LOD 2 1.5 times. Milder limits (1.5 / 3 / 5 %) and 256 free triangles saved little and the wall crumpled again.
- Within all limits, the look included: 70 / 68 / 42 % at LOD 2 / 3 / 4; the rest stops at three times the target. Outline changes and
  holes are 1.3 % on average at LOD 4.
- The look limit is not for what is carried or turns: a shield's LOD 3 would have needed four times CA's triangles.
- Siege gear counts as moving (wheels, ramps): seen from all round.
- Time: 1 to 5 s a building, 9 s for a large siege tower. Three things made ruins slow (37 s): scoring by drawing everything again,
  pricing large parts whole, and pricing anew around hidden faces.

## Traps

- **Two-bone vertices** store one weight; the second is `1 - w` (`Vertex::skinning_weights`). Taking the stored one is wrong.
- **Blocks without vertices** (`NonRenderable`, `StaticPointLight`, ropes' extra indices) index another mesh's vertices: they must be
  renumbered with it. The prototype doesn't.
- **Cloth and ropes** carry simulation tables over their vertices: copy, don't simplify.
- **Low quality settings switch the first LODs off** for some materials (docs/re/graphics_options.md), so LOD 1 and 2 are seen up
  close.
- **Double-sided meshes** (shields, cloaks) have four triangles on an edge: a simplifier that refuses those stalls.
- 16-bit indices: 65,535 vertices a mesh.

## Steps

| # | Step | Status |
|---|---|---|
| 1 | Compare generators and choose | done 2026-12-26 |
| 2 | Core crate `wce_lod`: simplifier, types, limits, inner faces, tests | done 2026-12-26; `lod_check` 0 failures |
| 3 | The LODs window in the Unit and Tile tools, preview, commands, revert | done 2026-12-26 |
| 4 | Check in the editor, then in game by a person | editor done 2026-12-26, buildings by a person too (their LOD 3 and 4 were improved after it); units by a person and game: open |
| 5 | Far LODs of buildings and siege gear | done 2026-12-26, by pictures instead of a shell; second round the same day |
| 6 | Batch over a folder or pack, with a list of models without real LODs | open |
| 7 | Trees: thin out and enlarge leaf cards; billboards kept, not made | open |
| 8 | Other games: Warhammer's versions 7 and 8 have more vertex and material kinds | open |

## Decisions

| Question | Answer (2026-12-26) |
|---|---|
| Method | The prototype with limits; no new library |
| Inner faces | As CA: units from LOD 2, all else from LOD 3; changeable. Since the second round LOD 2 of buildings also leaves out what no view shows |
| Where first | Unit parts, and buildings and props in the Tile tool |
| Existing LODs | Only missing or fake ones by default; the artist ticks which to make and sees which exist |
