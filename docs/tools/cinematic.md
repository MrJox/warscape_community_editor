# Cinematic tool (`wce_cinematic_tool`)

Movies, scenes and historical battles ([plans/cinematic.md](../plans/cinematic.md)). The Movies list and the Movie viewer (sound,
subtitles; the Movie panel's Edit subtitles, Subtitles pack..., Replace sound...; File > Export > movie from a video or PNGs). A scene
is a document (`<projects>/cinematics/<key>/project.json`) filled the Tile tool's way: the **Create** panel (search, Units as the
game's cards with the chosen army's faction's first, Effects, Armies by faction; click an entry, then click the viewport's ground or
the Layout for each copy, R / Shift+R turn, Esc or a right click stops, Space over the viewport for the quick-add popup; the Inspector
shows what every copy takes), the **Scene** panel (the battle, the armies with their units, the clip's cameras with their keys and its
effects; eyes, drag a unit onto an army, right-click menus), the shared **Inspector** (the selected item's rows; a key clicked on the
Timeline), the editor's gizmo (units, effects, cameras, camera keys, deployment zones; a unit with a path in the clip, and a camera,
are keyed at the playhead; one undo entry a drag), clicks and box select in the viewport, the viewport's chips (play, free camera, key
this view, battle preview), the **Timeline** (clips, tracks, keys; a double-click adds a key; the Camera Cuts track says which camera
is live when: the clip's shots), the **Layout** (the field from above), **Logic** (the battle's node graph). **Cameras** are objects
(Camera tracks: drawn with the frame they see, moved and turned by the gizmo, an Inspector with the focal length, Look through it, Key
this view into it, Cut to it here). A camera's **Depth of field** is one of its channels, keyed like its lens (Inspector > Depth of
field, its own lane under the camera): focus distance and sharp zone in metres and the blur amount, the battle's
`cam:change_depth_of_field` values; the live camera's applies, and a cut to a camera without one turns it off. The graphics options'
`gfx_depth_of_field` 0 turns it off here as in the game (the Inspector says so). A scene's old Depth of field track moves onto its
cameras when it opens. A unit's animation keys offer its own animations (by family; red when it has not the one keyed). A
run of keys plays as one sequence, each animation blending into the next; a key may name a `.anim` of the packs (`file:`, a matched
combat's clip) and place it (x, z, turn). A unit's track has lanes: **Animations**; **Row 1..n** (track menu > Split into rows: a lane
per rank of the unit, front first; a row's sections play instead of the unit's, and a matched combat made on a row lane pairs that row
with the opponent's same row); **Weapon** (keys switching the weapon fragment: the unit starts with its missile weapon when it has one,
so archers stand in `SHOOT_STAND`); **Officers**, **Standard bearers** and **Musicians**, each with a weapon lane (track menu > Split
out command group: the kinds the unit has; they play and hold what these lanes say, from their own animation tables, and the unit's
where a lane has nothing); for riders **Mount's** (the mount's own animations; empty: it follows the rider); **Blood** (how bloodied
its men are at least, 0 to 1) and **Burning** (how charred, 0 to 1; they are in flames while it isn't 0), for movies only.
**Blood, cut limbs and fire** ([re/units.md](../re/units.md) "Blood, burns and cut limbs"): the men's own animations play their sprays,
bloody them for the rest of the clip and cut off the limbs the game's do, with no key. A clip's **Gore** and **Burning** switches (the
Timeline's, and the Render video window's; both on to start with) turn each off, in the viewport as in the movie. A rider's
weapon pose (`RIDER_CARRY_WEAPON`, the lance's charge) is laid over the riding clip whose legs it matches, the horse playing that
clip. The Timeline groups its tracks as the Scene panel does (Battle, each army, Cameras, Effects; click a group to close it) and its
rows grow taller with Alt+wheel or the *rows* slider. A keyed camera is held as keyed (no smoothing or limits pull it off; it may look
straight up), and a cut resets the exposure and the shadows' depth range so the first frames of a shot don't flicker. Each man is one of 12 soldiers of his unit, picked by his place; a unit's command group
(officers, standard bearers, musicians) stands before or behind it (*Command group*), and a unit can be one *Character* alone (an
officer, standard bearer, musician or a general's uniform, on the unit's mount) in movies. File > Open scene file... opens a scene's
`project.json` from anywhere. The scene lists (the Scene panel's, File > Open cinematic scene) show the projects folder's scenes and
the sample scenes shipped beside the program (a `samples/cinematic` folder there or above it: a checkout's `target/release` finds the
repository's), marked; a sample opened is copied into the projects folder first, the shipped one left as it is. Every open from a menu
or a panel happens at the next frame (opening inside the menu broke ImGui's draw list: a crash). File > Export > Historical battle
pack, and Render video (a window: MP4 as H.264 or H.265 with a quality preset or a bitrate, through an ffmpeg found, picked or downloaded from
BtbN's builds; or the game's ca_vp8 as a movie pack or as loose `.ca_vp8` + `.wem` files; size, frame rate, sound, burned-in subtitles
in the game's font, whole or a file a shot with handles; ca_vp8 starts as vanilla's movies are; the size estimated; a modal progress window with
the frame being rendered, the time left and Cancel). **Cinematic > Launch in game** (as Tile > Launch in game; also the viewport's launch chip: the battle's pack as the launch
pack, the game started from the battle's own XML with the editor's mods, the pack removed when the game exits). Keys: Delete, Ctrl+D,
Space, R / Shift+R, Escape (Settings > Shortcuts). Gate: `scripts/cinematic_check.sh`.
