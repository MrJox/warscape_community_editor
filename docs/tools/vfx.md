# VFX tool (`wce_vfx_tool`)

Behind the `vfx` feature of `wce_app` (on by default, not in releases yet); the plan and its decisions are
[plans/vfx_tool.md](../plans/vfx_tool.md). It opens `vfx/*.xml` (`Tool::opens_under`: a file under `vfx/` comes here whichever tool is
active) as an `XmlFileDocument`, so saving, autosave, undo and the byte-identical round trip are the Weather tool's: Save writes the
project's loose copy, different from the pack's file in the edited spans only.

- **Files**: the effects of the packs (and the project's loose copies), filtered; mod files in blue; double-click opens. *New...*
  writes a new effect into the project and opens it (`new.rs`): a copy of the open one (its edits included), or one that plays a
  library effect as the game's own do (an empty `<vfx>` and one reference enabling every emitter of the library, in the game's text
  layout: UTF-16 with a BOM, CRLF, tabs). A name the packs or the project have is refused.
- **Viewport**: the effect plays where the *spot* is (a `Payload::VfxEmitter` entity in the document's layer, the path tile
  VFXInstances use), on the sample map or the open tile, lit by the editor's weather preview (else the Weather tool's open environment,
  taken when the tool activates; else the default day). The spot is dropped on the ground where the camera looks; *Here* moves it there
  again, the move gizmo drags it. The tool's own edits play live: the editor's **particle overlay** (`wce_editor::particle_overlay`)
  feeds every open vfx / weather definitions document to the particle reader, whichever tool is active, and the placed effects that
  read a changed file (their own or a library they play) read their definitions again, in place, the others not
  (`RenderSettings::vfx_changed`, `ParticleSystem::reload_world_files`).
- **VFX preview** panel: Play / Pause (**Space**), Restart (**R**), speed (`RenderSettings::particle_time_scale`: the particles' clock,
  the weather's included), loop every N seconds, the spot, handles on or off, what the move gizmo moves (the spot, or the focused
  part's `SpawnPosition` / the focused reference's `pos_*`, an edit of the file), and the **Parts**: each emitter and reference with
  Solo, Mute and Focus. Solo and mute are preview-only bytes laid over the file in the overlay (`Editor::set_particle_override`), never
  saved.
- **Inspector** (the shared framework): *Effect* (the `<vfx>` attributes, the quality variant edited, a property filter, only the
  focused part), then a section per emitter (its properties grouped Emission, Particles, Spawn shape, Motion, Culling, Rigid models,
  Other; readable labels, what each does and its XML name in the tooltip; a property the chosen variant lacks shows the base one dim),
  per behaviour chain (each modifier's properties; `vs_colour` with its colour ramp, `vs_vertex_alpha` with its opacity over life), the
  render stacks, and per reference (position, scale, start time, and per library emitter enable, tint range, lifetime biases; *Open the
  library*). Curves (`SpawnAreaCurve`, `SpawnAreaBox`, `EmissionRateCurve`...) are **curve editors** (`Inspector::edit_curve`): drag a
  key, double-click to add one, right-click to remove one; the drag plays live and is written as one undo entry when it ends, rewriting
  only that property's text (`XmlDoc::with_inner_text`). A drag over several attributes (a colour's channels, min and max) is one undo
  entry (`XmlFileDocument::set_attrs`). Numbers keep the file's style (`0.00` stays two decimals unless the value needs more).
  Duplicate an emitter (with a render stack of its own, so the copy draws), a chain or a reference; delete an emitter (with its place
  in the stacks), an unused chain or a reference: one undo entry each. *Add a property* (per emitter and modifier) lists the properties
  the game's own emitters of its type (or modifiers of its fragment) have and this one lacks, and adds one as they most often write it
  (`defaults.rs`: the engine's defaults are not decoded, so vanilla's files, read once on a thread of their own, are the defaults);
  with a lower quality variant edited, it also adds that variant of a property the emitter has only in the base (a copy of the base
  line). Editing a dim row (the base shown for a variant) edits the base.
- **Handles** of the focused part: the emitter's spawn ring (inner and outer radius, its arc) and box drawn where particles are born,
  turned by `EmitterRotation` and moved by `SpawnPosition`, its spawn directions (the `SpawnSpread` cone, or straight out); their dots
  drag the ring's radius and the box's x, z and y size (the curves scaled; Ctrl to tenths; a shape of size 0 has a hollow dot to drag
  out). A dot under the mouse hides the move gizmo, whose arrows it may sit on. References show where they play and their scale.
- **Commands**: `vfx_play [on|off]`, `vfx_speed`, `vfx_restart`, `vfx_mute`, `vfx_solo`, `vfx_focus`, `vfx_only_focused`, `vfx_filter`,
  `vfx_quality`, `vfx_set <emitter> <property> <attribute> <value>`, `vfx_curve <emitter> <property> <curve> <t,v;...>`,
  `vfx_interpolation <emitter> <property> <curve> <key> <arrives> <leaves>` (Three Kingdoms),
  `vfx_duplicate`, `vfx_delete`, `vfx_new <name> copy | plays <library>`, `vfx_add_property <emitter> [property [quality]]`,
  `vfx_handles` (the handles' pixels and values), `vfx_drag_handle <handle> <dx> <dy>` (a mouse drag from where it is), `vfx_frame`,
  `vfx_info` (the parts, their curves, what plays, the particles and their errors).

## Three Kingdoms

The files open, are edited and saved as Attila's (the curves: [formats/weather_files.md](../formats/weather_files.md), "VFX"). The
particles are not drawn (`GameProfile::draws_particles`): its shaders simulate them in compute shaders, which the particle system does
not run. The VFX preview panel says so and its playback is off. Until the renderer draws this game, the viewport has no ground and no sky
either: it shows the handles alone.

A moved key of a curve keeps what follows its numbers (its interpolations and tangents) and its place in the file, a new one gets as
many fields as its neighbours, straight. Two keys at one time are read in the file's order, so a key dragged onto another's time may
change places with it. Under a curve of two keys or more that says how it runs between them, *Interpolation* chooses a key and sets how
the curve arrives at it and leaves it; the lines are drawn straight all the same. The other curves (keys of `t,value` alone: 1,255 of
the game's 7,092 with two keys or more) are linear and have no such row. `vfx_curve` takes keys of a time and a value and refuses the
longer form `vfx_info` prints.

The groups, tooltips and handles know Attila's names: a property they do not know is in the group its name's start gives, or *Other*,
and the spawn ring and box are drawn at the effect's origin, not at the emitter's `EmitterPosition` and `EmitterOrientation`.

Gate: `cargo run --release -p wce_vfx_tool --example vfx_files_check` (every effect of the game's packs: byte-identical saves, and the
edits of every curve text).
