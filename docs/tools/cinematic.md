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
this view into it, Cut to it here). A unit's animation keys offer its own animations (by family; red when it has not the one keyed). A
run of keys plays as one sequence, each animation blending into the next; a key may name a `.anim` of the packs (`file:`, a matched
combat's clip) and place it (x, z, turn). Each man is one of 12 soldiers of his unit, picked by his place; a unit's command group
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
