//! Undo of tile document edits gives the exact bytes back: the cases the differential dump found broken in the C++ code (and fixed in both).

use std::collections::BTreeMap;
use std::io::Write;

use wce_editor_core::document::Document;
use wce_editor_core::inspector::{InspectTarget, Inspector};
use wce_foundation::math::{Double3, Float3};
use wce_scene::render_scene::SourceRef;
use wce_tile::tile_project::TileProject;
use wce_tile_editor::tile_document::river_tile_gen::RiverTileRoad;
use wce_tile_editor::tile_document::{BrushKind, BrushSettings, Create, TileDocument, item_of};

const TED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="16">
    <scene>
        <SCENE_GRAPH name="root" position="vector(0,0,0)" orientation="euler(0,0,0)">
            <children>
                <LayerInstance flags=" OIF_VISIBLE|OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="Buildings" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)">
                    <children>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(10.50,2,30)" name="a" surface_mode="MSM_LANDSCAPE" orientation="euler(0.0,0,0)" key="house" opacity="1" burn="false" glow_amount="1" bounds_colour="argb(1.0,0.0,0.0,1.0)"/>
                        <AI_HINT_POLYGON_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(50,0,50)" name="p" surface_mode="MSM_LANDSCAPE" orientation="euler(0,0,0)" area="12.5" generated="false" is_generated="false" hint_type="AIH_COVER_LINE" polygon_shape="PS_POLYGON">
                            <points>
                                <point position="0,0,0"/>
                                <point position="10.0,0,0"/>
                                <point position="0,0,10"/>
                            </points>
                        </AI_HINT_POLYGON_INSTANCE>
                    </children>
                </LayerInstance>
            </children>
        </SCENE_GRAPH>
    </scene>
</project>
"#;

/// A loose tile (no kit) with a height map.
/// A document whose element index patches are checked against a full build after each structural edit (`set_index_checks`).
fn checked(project: TileProject, files: Option<std::sync::Arc<dyn wce_vfs::files::Files>>) -> TileDocument {
    let mut d = TileDocument::new(project, files);
    d.set_index_checks(true);
    d
}

fn open() -> (tempfile::TempDir, TileDocument) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::File::create(dir.path().join("tile.ted")).unwrap().write_all(TED.as_bytes()).unwrap();
    let (w, h) = (64u32, 64u32);
    let pixels = (0..h).flat_map(|y| (0..w).flat_map(move |x| ((x * 300 + y * 200) as u16).to_be_bytes())).collect();
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 16,
        color_type: 0,
        pixels,
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.path().join("height_map_0.png"), png.write().unwrap()).unwrap();
    let doc = checked(TileProject::open(dir.path()).unwrap(), None);
    (dir, doc)
}

fn text(d: &TileDocument) -> Vec<u8> {
    d.tile().tscene().save()
}

#[test]
fn flags_are_toggled_only_where_the_file_has_them() {
    let (_dir, mut d) = open();
    let original = text(&d);

    // The scene graph has no flags attribute: nothing to toggle, no text added.
    let graph = d.tile().tscene().scene_graph().unwrap();
    assert!(!d.set_flag(graph, "OIF_VISIBLE", false));
    assert_eq!(text(&d), original);

    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    assert!(d.set_flag(layer, "OIF_VISIBLE", false));
    assert!(!d.tile().shown(layer));
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn moves_undo_to_the_file_text() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    assert!(d.set_local(b, Some(Double3::new(1.0, 2.0, 3.0)), Some(Double3::new(0.5, 0.0, 0.0)), 0));
    d.history_mut().undo();
    assert_eq!(text(&d), original, "\"10.50\" and \"0.0\" come back as they were written, not as TEd would write them");

    let p = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    assert!(d.tile().is_polygon(p));
    assert_eq!(d.set_placement(&[p], wce_tile_editor::tile_document::Placement::Landscape), 1);
    assert!(d.tile().off_terrain(-1.0, Some(&[p])).is_empty(), "a polygon's pivot is no height: nothing to report");
    d.history_mut().undo();
    d.polygon_point(p, "move", 1, Float3::new(30.0, 0.0, 30.0), 0).unwrap();
    d.history_mut().undo();
    assert_eq!(text(&d), original, "the point and the polygon's area come back as they were written");
}

#[test]
fn a_stroke_interrupted_by_another_edit_is_two_entries_with_their_own_heights() {
    let (_dir, mut d) = open();
    let heights = || -> fn(&TileDocument) -> Vec<u16> { |d| d.project().height.as_ref().unwrap().samples().to_vec() };
    let h0 = heights()(&d);
    let s = BrushSettings::default();
    d.brush_step(BrushKind::Raise, 40.0, 40.0, s.clone(), 0.05);
    let h1 = heights()(&d);
    assert_ne!(h1, h0);

    // The stroke stays open (no mouse up), another edit comes in, then the brush goes on.
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    assert!(d.set_local(b, Some(Double3::new(1.0, 2.0, 3.0)), None, 0));
    d.brush_step(BrushKind::Raise, 90.0, 90.0, s, 0.05);
    d.end_stroke();
    assert_eq!(d.history().size(), 3, "the second stroke is an entry of its own");

    d.history_mut().undo();
    assert_eq!(heights()(&d), h1, "undoing the second stroke keeps the first one's heights");
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(heights()(&d), h0);
}

/// A group the game stands on the ground (a Three Kingdoms prefab instance) goes up and down with it, with what has a height of its own in
/// it; any other group stays.
#[test]
fn a_group_the_game_stands_on_the_ground_follows_a_height_edit_with_all_in_it() {
    use wce_scene::render_scene::RenderScene;

    let house = |name: &str, x: i32, mode: &str| {
        format!(
            r#"<BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector({x},1,0)" name="{name}" surface_mode="{mode}" orientation="euler(0,0,0)" key="house"/>"#
        )
    };
    let group = |name: &str, x: i32, mark: &str| {
        let houses = house("own height", 2, "MSM_FREEFORM") + &house("on the ground", -2, "MSM_LANDSCAPE");
        format!(
            r#"<UserInstanceGroup flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector({x},3.50,40)" name="{name}" orientation="euler(0,0,0)"{mark}><children>{houses}</children></UserInstanceGroup>"#
        )
    };
    let groups = group("stands", 40, r#" wce_on_ground="true""#) + &group("floats", 44, "");
    let (dir, _) = open();
    let open_text = |ted: &[u8]| {
        std::fs::write(dir.path().join("tile.ted"), ted).unwrap();
        checked(TileProject::open(dir.path()).unwrap(), Some(std::sync::Arc::new(HouseFiles)))
    };
    let mut d = open_text(TED.replace("<AI_HINT_POLYGON_INSTANCE", &format!("{groups}<AI_HINT_POLYGON_INSTANCE")).as_bytes());
    let original = text(&d);
    let sc = d.tile().tscene();
    let (groups, houses) = (sc.find_all("UserInstanceGroup"), sc.find_all("BUILDING_INSTANCE"));
    let heights = |d: &TileDocument| [groups[0], houses[1], groups[1], houses[3]].map(|e| d.tile().world_position(e).y);
    let at = d.tile().world_position(groups[0]);
    let ground = |d: &TileDocument| d.tile().terrain_height(at.x, at.z);

    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    d.history_mut().take_dirty();
    let (was, before) = (heights(&d), ground(&d));
    for _ in 0..2 {
        d.brush_step(BrushKind::Raise, at.x + 1.0, at.z, BrushSettings::default(), 0.05);
    }

    d.end_stroke();
    let up = ground(&d) - before;
    assert!(up > 0.1, "{up}");
    let went = |now: [f32; 4]| was.iter().zip(now).map(|(was, now)| now - was).collect::<Vec<_>>();
    let as_far = |now: [f32; 4]| went(now).iter().zip([up, up, 0.0, 0.0]).all(|(went, up)| (went - up).abs() < 1e-3);
    assert!(as_far(heights(&d)), "{:?}, the ground {up}", went(heights(&d)));

    // What is shown of it is what a new publish shows.
    let dirty = d.history_mut().take_dirty();
    assert!(!dirty.all);
    d.republish(&mut scene, layer, &dirty);
    let mut new = RenderScene::default();
    let layer = new.add_layer(d.id(), "tile");
    d.publish(&mut new, layer);
    assert_eq!(items_shown(&scene), items_shown(&new));

    let edited = text(&d);
    d.history_mut().undo();
    assert_eq!(text(&d), original);
    assert_eq!(heights(&d), was);
    assert!(as_far(heights(&open_text(&edited))), "as the file has it");
}

#[test]
fn a_stroke_that_changes_nothing_does_not_undo_the_stroke_before_it() {
    let (_dir, mut d) = open();
    let heights = |d: &TileDocument| d.project().height.as_ref().unwrap().samples().to_vec();
    let h0 = heights(&d);
    d.brush_step(BrushKind::Raise, 40.0, 40.0, BrushSettings::default(), 0.05);
    d.end_stroke();
    let h1 = heights(&d);
    assert_ne!(h1, h0);

    // No sample changes: the height field keeps no record for this stroke, but the history has its entry.
    d.brush_step(BrushKind::Raise, 40.0, 40.0, BrushSettings { strength: 0.0, ..BrushSettings::default() }, 0.05);
    d.end_stroke();
    assert_eq!(heights(&d), h1);
    assert_eq!(d.history().size(), 2);

    d.history_mut().undo();
    assert_eq!(heights(&d), h1, "undoing the empty stroke keeps the first stroke's heights");
    d.history_mut().undo();
    assert_eq!(heights(&d), h0);
    d.history_mut().redo();
    assert_eq!(heights(&d), h1);
    d.history_mut().redo();
    assert_eq!(heights(&d), h1);
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(heights(&d), h0, "undo and redo stay paired with the field's records");
}

#[test]
fn paint_after_an_undo_back_to_the_saved_depth_is_saved() {
    use wce_editor_core::document::SaveTarget;
    let (dir, mut d) = open_with_blend();
    let file = || std::fs::read(dir.path().join("blend_map.tif")).unwrap();
    let weights = |d: &TileDocument| d.project().blend.as_ref().unwrap().weights().to_vec();
    let s = BrushSettings { opacity: 1.0, ..BrushSettings::default() };
    let here = SaveTarget { path: std::path::PathBuf::new() };
    let b0 = file();

    d.brush_step(BrushKind::Paint(9), 40.0, 40.0, s.clone(), 0.05);
    d.end_stroke();
    Document::save(&mut d, &here).unwrap();
    let b1 = file();
    assert_ne!(b1, b0, "the first stroke is saved");

    // A save with nothing new: the map on disk is the one in memory, nothing marks it to be written again.
    Document::save(&mut d, &here).unwrap();
    assert_eq!(file(), b1);

    // Back to the saved number of records, then a different stroke: as many records as at the save, but not the same ones.
    d.history_mut().undo();
    let w = weights(&d);
    d.brush_step(BrushKind::Paint(9), 90.0, 90.0, s, 0.05);
    d.end_stroke();
    assert_ne!(weights(&d), w);
    Document::save(&mut d, &here).unwrap();
    assert_ne!(file(), b1, "the second stroke is saved too");
}

#[test]
fn the_game_view_shows_the_layers_of_a_tiles_own_object_files() {
    use wce_scene::render_scene::RenderScene;
    let shown_in_game = |reference: &str| {
        let (dir, _) = open();
        let ted =
            TED.replace("LayerExportType_Normal", "LayerExportType_Off").replace("key=\"house\"", &format!("key=\"house\"{reference}"));
        std::fs::write(dir.path().join("tile.ted"), ted).unwrap();
        let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
        let house = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        assert!(d.tile().shown(house), "the editor's view shows what is not exported");
        d.tile_mut().set_game_layers(&mut scene, Some(0));
        let walked = d.tile().shown(house);
        d.publish(&mut scene, layer);
        assert_eq!(d.tile().shown(house), walked, "as the index has it");
        walked
    };
    assert!(!shown_in_game(""), "a layer that is not exported is not in the game");
    assert!(shown_in_game(" wce_district_ref=\"bmd_data.override.buildings.bin#B0\""), "but one of a file of the tile is");
}

/// `open`'s tile as a decompiled Three Kingdoms one: its ground two 8 x 8 DXT5 maps, all the first texture.
fn open_with_three_kingdoms_ground() -> (tempfile::TempDir, TileDocument) {
    let (dir, _) = open();
    // both of a block's colours `colour` (R5 G6 B5), its alpha 0
    let dds = |colour: u16| {
        let mut f = vec![0u8; 128];
        let numbers = [(0, u32::from_le_bytes(*b"DDS ")), (12, 8), (16, 8), (28, 1), (80, 4), (84, u32::from_le_bytes(*b"DXT5"))];
        for (at, v) in numbers {
            f[at..at + 4].copy_from_slice(&u32::to_le_bytes(v));
        }

        for _ in 0..4 {
            f.extend([0; 8]);
            f.extend(colour.to_le_bytes().repeat(2));
            f.extend([0; 4]);
        }

        f
    };
    let carried = dir.path().join("decompiled_terrain");
    std::fs::create_dir(&carried).unwrap();
    std::fs::write(carried.join("blend0.dds"), dds(0xf800)).unwrap();
    std::fs::write(carried.join("blend1.dds"), dds(0)).unwrap();
    let doc = checked(TileProject::open(dir.path()).unwrap(), None);
    (dir, doc)
}

#[test]
fn a_save_to_a_dotted_folder_leaves_the_tile_in_its_parent_alone() {
    use wce_editor_core::document::SaveTarget;
    let (source, mut d) = open_with_three_kingdoms_ground();
    let out = tempfile::tempdir().unwrap();
    let parent = out.path();
    let map = "decompiled_terrain/blend0.dds";
    let original = std::fs::read(source.path().join(map)).unwrap();
    std::fs::create_dir(parent.join("decompiled_terrain")).unwrap();
    std::fs::write(parent.join(map), "parent").unwrap();
    std::fs::write(parent.join("tile.wce"), "parent").unwrap();
    std::fs::create_dir(parent.join("existing.wce")).unwrap();
    std::fs::write(parent.join("occupied.v1"), "unrelated file").unwrap();
    assert!(Document::save(&mut d, &SaveTarget { path: parent.join("occupied.v1") }).is_err());
    assert_eq!(std::fs::read(parent.join("occupied.v1")).unwrap(), b"unrelated file");
    for (target, folder) in
        [("copy.v1", "copy.v1"), ("existing.wce", "existing.wce"), ("copy.wce", "copy.wce"), ("a/tile.ted", "a"), ("b/tile.WCE", "b")]
    {
        Document::save(&mut d, &SaveTarget { path: parent.join(target) }).unwrap();
        assert!(parent.join(folder).join("tile.wce").is_file());
        assert_eq!(std::fs::read(parent.join(folder).join(map)).unwrap(), original);
        assert_eq!(std::fs::read(parent.join("tile.wce")).unwrap(), b"parent");
        assert_eq!(std::fs::read(parent.join(map)).unwrap(), b"parent");
    }
}

#[test]
fn a_painted_three_kingdoms_ground_is_saved_into_the_map_it_changed_or_the_save_says_no() {
    use wce_editor_core::document::SaveTarget;
    let (dir, mut d) = open_with_three_kingdoms_ground();
    let map = |n: usize| std::fs::read(dir.path().join(format!("decompiled_terrain/blend{n}.dds"))).unwrap();
    let before = [map(0), map(1)];
    let here = SaveTarget { path: std::path::PathBuf::new() };
    // channel 5 is texture 6, the second map's green
    d.paint_whole_tile(BrushKind::Paint(5), &BrushSettings { opacity: 1.0, ..BrushSettings::default() }).unwrap();

    let e = Document::save(&mut d, &here).unwrap_err();
    assert!(e.contains("no DXT5 compressor"), "{e}");
    assert_eq!([map(0), map(1)], before);
    assert!(d.modified(), "still to be saved");

    // one that finds nothing changed where the map is all zero (the first here, painted over)
    d.set_blend_encoder(|file, bgra, w, h| {
        assert_eq!((file.len(), bgra.len()), (128 + 64, w * h * 4));
        bgra.contains(&255).then(|| bgra.to_vec())
    });
    Document::save(&mut d, &here).unwrap();
    let said = &d.tile().last_message;
    assert!(said.contains("blend1.dds saved") && !said.contains("blend0.dds"), "{said}");
    assert_eq!(map(0), before[0]);
    assert_eq!(map(1), [0, 255, 0, 0].repeat(64));
    assert!(!dir.path().join("blend_map.tif").exists());

    // undone: compared with the file it was opened with, not with the painted one, and that file again
    d.history_mut().undo();
    d.set_blend_encoder(|file, _, _, _| {
        assert_eq!(file.len(), 128 + 64);
        None
    });
    Document::save(&mut d, &here).unwrap();
    assert_eq!([map(0), map(1)], before);
}

#[test]
fn a_road_is_made_in_a_three_kingdoms_tile_which_has_no_ground_type_map() {
    let (dir, mut d) = open_with_three_kingdoms_ground();
    let line = [10.0, 30.0, 50.0].map(|x| Float3::new(x, 0.0, 30.0));
    let road = d.add_polygon(None, wce_tile::new_instances::ROAD_SPLINE, "", &line).unwrap();
    d.tile_mut().finish_road_jobs();
    let p = d.project();
    let ground = p.ground.as_ref().unwrap();
    assert_eq!((ground.width(), ground.height()), (8, 8), "the blend maps' size");
    let layers = p.layers.as_ref().unwrap();
    assert!(layers.height.as_ref().unwrap().layers.iter().any(|l| l.owner.starts_with("road:")), "the road {road} is graded");
    assert!(!dir.path().join("ground_type_map.png").exists(), "none is written before a save");
}

#[test]
fn a_three_kingdoms_tile_is_painted_in_the_textures_it_has() {
    let (dir, mut d) = open_with_three_kingdoms_ground();
    let whole = |d: &mut TileDocument, channel: u8| d.paint_whole_tile(BrushKind::Paint(channel), &BrushSettings::default());

    // no entry and no database here: numbered; the first map's are the groups' first variations, the second one's their second ones
    let names = d.tile().three_kingdoms_textures().unwrap();
    assert_eq!(names, std::array::from_fn(|i| format!("texture {}", i + 1)));
    assert!(whole(&mut d, 13).unwrap(), "texture 8");
    let e = whole(&mut d, 2).unwrap_err();
    assert!(e.contains("no texture there"), "a group's third variation is none: {e}");
    let version = d.history().version();
    d.brush_step(BrushKind::Paint(2), 10.0, 10.0, BrushSettings::default(), 0.1);
    assert_eq!(d.history().version(), version, "nor does the brush lay it");

    // a tile of four textures
    std::fs::remove_file(dir.path().join("decompiled_terrain/blend1.dds")).unwrap();
    assert_eq!(d.tile().three_kingdoms_textures().unwrap()[4..], ["", "", "", ""]);
    assert!(whole(&mut d, 1).is_err(), "it has no texture 5");
    assert_eq!(d.tile().no_such_texture(4), None, "its second");

    // another game's tile has every variation
    let (_dir, d) = open();
    assert!(d.tile().three_kingdoms_textures().is_none() && d.tile().no_such_texture(15).is_none());
}

/// An inspector that records the rows and applies one scripted edit.
#[derive(Default)]
struct Rows {
    target: InspectTarget,
    fields: Vec<String>,
    edit: Option<(String, Edit)>,
}

#[derive(Clone)]
enum Edit {
    Float(f32),
    Bool(bool),
    Int(i64),
    Choice(i32),
    Text(String),
    Colour([f32; 4]),
}

impl Rows {
    fn on(&mut self, field: &str) -> Option<Edit> {
        self.fields.push(field.to_owned());
        self.edit.as_ref().filter(|(f, _)| f == field).map(|(_, e)| e.clone())
    }
}

impl Inspector for Rows {
    fn target(&self) -> InspectTarget {
        self.target
    }

    fn set_target(&mut self, target: InspectTarget) {
        self.target = target;
    }

    fn section(&mut self, _: &str) {}

    fn text(&mut self, field: &str, _: &str, _: &str) {
        self.fields.push(format!("text:{field}"));
    }

    fn edit_float(&mut self, field: &str, _: &str, v: &mut f32, _: f32, _: f32, _: f32) -> bool {
        if let Some(Edit::Float(x)) = self.on(field) {
            *v = x;
            return true;
        }

        false
    }

    fn edit_float3(&mut self, field: &str, _: &str, _: &mut [f32; 3], _: f32) -> bool {
        self.on(field);
        false
    }

    fn edit_float2(&mut self, field: &str, _: &str, _: &mut [f32; 2], _: f32) -> bool {
        self.on(field);
        false
    }

    fn edit_int(&mut self, field: &str, _: &str, v: &mut i64, _: f32) -> bool {
        if let Some(Edit::Int(x)) = self.on(field) {
            *v = x;
            return true;
        }

        false
    }

    fn edit_color3(&mut self, field: &str, _: &str, _: &mut [f32; 3]) -> bool {
        self.on(field);
        false
    }

    fn edit_color4(&mut self, field: &str, _: &str, v: &mut [f32; 4]) -> bool {
        if let Some(Edit::Colour(x)) = self.on(field) {
            *v = x;
            return true;
        }

        false
    }

    fn edit_bool(&mut self, field: &str, _: &str, v: &mut bool) -> bool {
        if let Some(Edit::Bool(x)) = self.on(field) {
            *v = x;
            return true;
        }

        false
    }

    fn edit_string(&mut self, field: &str, _: &str, v: &mut String) -> bool {
        if let Some(Edit::Text(x)) = self.on(field) {
            *v = x;
            return true;
        }

        false
    }

    fn edit_choice(&mut self, field: &str, _: &str, index: &mut i32, _: &[String]) -> bool {
        if let Some(Edit::Choice(x)) = self.on(field) {
            *index = x;
            return true;
        }

        false
    }

    fn gesture_ended(&mut self) -> bool {
        // Typing ends at once in the script.
        matches!(self.edit, Some((_, Edit::Text(_))))
    }
}

fn inspect(d: &mut TileDocument, elem: usize, edit: Option<(&str, Edit)>) -> Vec<String> {
    let mut rows = Rows { edit: edit.map(|(f, e)| (f.to_owned(), e)), ..Default::default() };
    let item = SourceRef { doc: d.id(), item: item_of(elem) };
    d.inspect(item, &mut rows);
    rows.fields
}

#[test]
fn the_grid_of_a_building_is_teds_and_every_row_edits_the_file() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let rows = inspect(&mut d, b, None);
    for f in [
        "flags",
        "surface_mode",
        "position",
        "euler",
        "key",
        "opacity",
        "bounds_colour",
        "burn",
        "burn_amount",
        "destruction_level",
        "indestructible",
        "toggleable",
        "capture_location",
    ] {
        assert!(
            rows.iter().any(|r| r == f || r == &format!("text:{f}") || r.starts_with(&format!("{f}."))),
            "{f} is in the grid: {rows:?}"
        );
    }

    // TEd shows these, wce does not: nothing uses them (docs/re/buildings.md); the file keeps them as they are.
    for f in ["dirt_level", "glow_amount", "building_tech_level"] {
        assert!(!rows.iter().any(|r| r == f || r == &format!("text:{f}") || r.starts_with(&format!("{f}."))), "{f} is hidden: {rows:?}");
    }

    // TEd shows these for a fort wall only.
    for f in ["weak_wall", "ai_breachable", "dockable"] {
        assert!(!rows.iter().any(|r| r == f), "{f} is not for this building");
    }

    // A ranged float: the text is TEd's, and the undo gives the file's bytes back.
    inspect(&mut d, b, Some(("opacity", Edit::Float(0.25))));
    assert_eq!(d.tile().tscene().doc().get(b, "opacity").as_deref(), Some("0.25"));
    d.history_mut().undo();
    assert_eq!(text(&d), original);

    // A bool, a colour (r, g, b, a with one decimal at least), an enum the element lacks (added), the text of a key.
    inspect(&mut d, b, Some(("burn", Edit::Bool(true))));
    assert_eq!(d.tile().tscene().doc().get(b, "burn").as_deref(), Some("true"));
    inspect(&mut d, b, Some(("bounds_colour", Edit::Colour([0.5, 1.0, 0.0, 1.0]))));
    assert_eq!(d.tile().tscene().doc().get(b, "bounds_colour").as_deref(), Some("argb(0.5,1.0,0.0,1.0)"));
    inspect(&mut d, b, Some(("key", Edit::Text("tower".to_owned()))));
    assert_eq!(d.tile().tscene().doc().get(b, "key").as_deref(), Some("tower"));

    // The level is clamped to the building's levels (one, without the models).
    inspect(&mut d, b, Some(("destruction_level", Edit::Int(5))));
    assert_ne!(d.tile().tscene().doc().get(b, "destruction_level").as_deref(), Some("5"));

    // Everything comes back in reverse.
    while d.history().position() > 0 {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

// While the game applies a building's scale (twdll's building scale hook, `Tile::building_scale`, on until the editor can tell from the
// mod packs; docs/plans/building_scale.md). The state without the hook (only a prop has a scale) gets its test with that detection.
#[test]
fn a_buildings_scale_is_drawn_and_never_mirrored() {
    use wce_foundation::math::Float4x4;
    use wce_tile_editor::tile_document::FlipPlane;

    let (_dir, mut d) = open();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let item = SourceRef { doc: d.id(), item: item_of(b) };
    let scale = |d: &TileDocument| d.tile().tscene().doc().get(b, "scale");
    let axis = |d: &TileDocument, c: usize| {
        let m = d.tile().world_matrix(b).m;
        (m[0][c] * m[0][c] + m[1][c] * m[1][c] + m[2][c] * m[2][c]).sqrt()
    };
    let handedness = |d: &TileDocument| {
        let m = d.tile().world_matrix(b).m;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[2][1] * m[1][2]) - m[1][0] * (m[0][1] * m[2][2] - m[2][1] * m[0][2])
            + m[2][0] * (m[0][1] * m[1][2] - m[1][1] * m[0][2]);
        det.signum()
    };
    let one = axis(&d, 0);
    let row = |rows: &[String], f: &str| rows.iter().any(|r| r == f || r == &format!("text:{f}") || r.starts_with(&format!("{f}.")));

    // Without the non-vanilla features (the game's setting, off at first): no row, drawn at the model's size whatever the file says.
    assert!(!row(&inspect(&mut d, b, None), "scale"));
    d.set_non_vanilla_features(true);

    // The row is there and the gizmo works: its factor is since the drag began, so its steps do not add up; the next drag goes on from
    // there.
    assert!(row(&inspect(&mut d, b, None), "scale"));
    d.scale_items(&[item], [2.0; 3], &Float4x4::IDENTITY, 1);
    d.scale_items(&[item], [3.0, 2.0, 2.0], &Float4x4::IDENTITY, 1);
    assert_eq!(scale(&d).as_deref(), Some("vector(3,2,2)"));
    d.scale_items(&[item], [2.0, 1.0, 1.0], &Float4x4::IDENTITY, 2);
    assert_eq!(scale(&d).as_deref(), Some("vector(6,2,2)"));
    assert!((axis(&d, 0) / one - 6.0).abs() < 1e-4, "the viewport follows");
    assert!((axis(&d, 1) / one - 2.0).abs() < 1e-4, "non-uniform");

    // A negative axis would mirror it, which the game draws inside out: the sign is dropped, from the gizmo and a typed value alike.
    let before = handedness(&d);
    d.scale_items(&[item], [-1.0, 1.0, 1.0], &Float4x4::IDENTITY, 3);
    assert_eq!(scale(&d).as_deref(), Some("vector(6,2,2)"));
    d.set_common(&[b], "scale", "vector(-4,1,1)").unwrap();
    assert_eq!(scale(&d).as_deref(), Some("vector(4,1,1)"));

    // Flip keeps its handedness: it goes to its mirrored place, turned, its scale as it was.
    d.flip(&[b], FlipPlane { x: 40.0, z: 0.0, angle: 30.0 }, None).unwrap();
    assert_eq!(scale(&d).as_deref(), Some("vector(4,1,1)"));
    assert_eq!(handedness(&d), before);

    // Off again: kept in the file, unused (drawn at the model's size, no row).
    d.set_non_vanilla_features(false);
    assert_eq!(scale(&d).as_deref(), Some("vector(4,1,1)"));
    assert!((axis(&d, 0) / one - 1.0).abs() < 1e-4, "drawn at the model's size: {}", axis(&d, 0) / one);
    assert!(!row(&inspect(&mut d, b, None), "scale"));
}

#[test]
fn the_scale_gizmo_works_on_everything_with_a_scale() {
    use wce_foundation::math::Float4x4;

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let add = |d: &mut TileDocument, tag: &str, scale: &str| {
        let attrs = [("key", "k"), ("scale", scale), ("surface_mode", "MSM_FREEFORM"), ("flags", " OIF_VISIBLE|OIF_ACTIVE")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()));
        let mut scene = wce_tile::ted_scene::TedScene::parse_any(d.tile().tscene().save()).unwrap();
        scene.add_instance(Some(layer), tag, &attrs).unwrap();
        scene.save()
    };

    // A fresh document of the tile with the four types in it.
    let text = add(&mut d, "SIMPLE_MESH_INSTANCE", "vector(1,2,3)");
    std::fs::write(_dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(_dir.path()).unwrap(), None);
    for (tag, scale) in [("ProjectedDecalInstance", "vector(12,20,-3)"), ("VFXInstance", "0.15"), ("VEGETATION_INSTANCE", "1")] {
        let text = add(&mut d, tag, scale);
        std::fs::write(_dir.path().join("tile.ted"), text).unwrap();
        d = checked(TileProject::open(_dir.path()).unwrap(), None);
    }

    let find = |d: &TileDocument, tag: &str| d.tile().tscene().find_all(tag)[0];
    let (mesh, decal, vfx, tree) =
        (find(&d, "SIMPLE_MESH_INSTANCE"), find(&d, "ProjectedDecalInstance"), find(&d, "VFXInstance"), find(&d, "VEGETATION_INSTANCE"));
    let items = [mesh, decal, vfx, tree].map(|e| SourceRef { doc: d.id(), item: item_of(e) });
    let scale = |d: &TileDocument, e: usize| d.tile().tscene().doc().get(e, "scale").unwrap();
    let before = d.history().size();

    // All at once, one undo entry; steps of a drag do not add up; the axis that moved most drives the single numbers.
    d.scale_items(&items, [3.0, 1.0, 1.0], &Float4x4::IDENTITY, 7);
    d.scale_items(&items, [1.5, 2.0, 1.0], &Float4x4::IDENTITY, 7);
    assert_eq!(scale(&d, mesh), "vector(1.5,4,3)");
    assert_eq!(scale(&d, decal), "vector(18,40,-3)", "a decal's z stays negative");
    assert_eq!(scale(&d, vfx), "0.3");
    assert_eq!(scale(&d, tree), "2");
    assert_eq!(d.history().size(), before + 1);

    // A tree stops where its byte would wrap.
    d.scale_items(&items, [5.0; 3], &Float4x4::IDENTITY, 8);
    assert_eq!(scale(&d, tree), "2");
    assert_eq!(scale(&d, vfx), "1.5");

    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!((scale(&d, mesh), scale(&d, vfx), scale(&d, tree)), ("vector(1,2,3)".to_owned(), "0.15".to_owned(), "1".to_owned()));
}

#[test]
fn a_fill_is_the_general_value_times_its_types() {
    use wce_tile_editor::tile_document::PolygonLook;

    let mut look = PolygonLook::default();
    assert_eq!(look.fill_of("NOGO_REGION_POLYGON_INSTANCE"), 0.3);
    look.fill = 0.8;
    look.set_type_factor("NOGO_REGION_POLYGON_INSTANCE", 0.5);
    look.set_type_factor("ZONE_POLYGON_INSTANCE", 0.0);
    assert_eq!(look.fill_of("NOGO_REGION_POLYGON_INSTANCE"), 0.4);
    assert_eq!(look.fill_of("ZONE_POLYGON_INSTANCE"), 0.0);
    assert_eq!(look.fill_of("AI_HINT_POLYGON_INSTANCE"), 0.8, "a type untouched follows the general value");

    // Back at 1 it is not kept, so a reset look compares equal.
    look.set_type_factor("NOGO_REGION_POLYGON_INSTANCE", 1.0);
    look.set_type_factor("ZONE_POLYGON_INSTANCE", 1.0);
    assert!(look.type_fill.is_empty());
}

/// A building sunk into the ground follows it at its depth: sculpted, moved, copied; undone, it is as it was.
#[test]
fn a_building_keeps_its_height_over_the_ground() {
    use wce_tile::project_files::GROUND_OFFSET_ATTR;

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let text = format!(
        "<BUILDING_INSTANCE flags=\" OIF_VISIBLE|OIF_ACTIVE\" key=\"rock\" name=\"sunk\" position=\"vector(0,0,0)\" \
         orientation=\"euler(0,0,0)\" surface_mode=\"MSM_LANDSCAPE\" {GROUND_OFFSET_ATTR}=\"-0.8\"/>"
    );
    let e = d.place_text("Add rock", text.as_bytes(), layer, Float3::new(20.0, 0.0, 30.0), None, true).unwrap();
    let over = |d: &TileDocument, e: usize| {
        let p = d.tile().world_position(e);
        let file = d.tile().tscene().position(e).unwrap();
        (p.y - d.tile().terrain_height(p.x, p.z), file)
    };
    let near = |a: f32, b: f32| (a - b).abs() < 2e-3;
    assert!(near(over(&d, e).0, -0.8), "{:?}", over(&d, e));

    // As the editor does each frame: indexed.
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let shown = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, shown);
    wce_editor_core::document::Document::republish(&mut d, &mut scene, shown, &wce_editor_core::command::Dirty::default());
    assert!(near(over(&d, e).0, -0.8), "{:?}", over(&d, e));
    assert!(d.tile().off_terrain(0.01, Some(&[e])).is_empty(), "where it should be");

    // The ground raised under it: it goes along.
    let ground = d.tile().terrain_height(20.0, 30.0);
    for _ in 0..20 {
        d.brush_step(BrushKind::Raise, 20.0, 30.0, BrushSettings { radius_m: 15.0, strength: 20.0, ..Default::default() }, 0.05);
    }
    d.end_stroke();
    assert!(d.tile().terrain_height(20.0, 30.0) > ground + 0.1, "raised");
    assert!(near(over(&d, e).0, -0.8), "{:?}", over(&d, e));

    // Moved, and copied.
    assert!(d.set_world_metres(e, Float3::new(40.0, 99.0, 35.0), 0));
    assert!(near(over(&d, e).0, -0.8), "{:?}", over(&d, e));
    let copied = d.copy_items(&[e]);
    let copy = d.paste(&copied, layer, Float3::new(-15.0, 0.0, 0.0)).unwrap()[0];
    assert!(near(over(&d, copy).0, -0.8), "{:?}", over(&d, copy));

    // Another height, by a drag's steps (one undo entry), and undone; one on the ground gets one, and loses it again.
    let (before, n) = (d.tile().tscene().save(), d.history().position());
    assert_eq!(d.set_ground_offset(&[copy], -0.2, 7), 1);
    assert_eq!(d.set_ground_offset(&[copy], 0.5, 7), 1);
    assert!(near(over(&d, copy).0, 0.5), "{:?}", over(&d, copy));
    assert_eq!(d.history().position(), n + 1);
    d.history_mut().undo();
    assert!(near(over(&d, copy).0, -0.8), "{:?}", over(&d, copy));
    assert_eq!(d.tile().tscene().save(), before);
    let plain = d.tile().tscene().find_all("BUILDING_INSTANCE").into_iter().find(|&b| d.tile().tscene().name(b) == "a").unwrap();
    d.set_ground_offset(&[plain], 0.0, 0);
    assert_eq!(d.tile().tscene().save(), before, "on the ground already: not an edit");
    d.set_ground_offset(&[plain], -1.5, 0);
    assert!(near(over(&d, plain).0, -1.5), "{:?}", over(&d, plain));
    d.history_mut().undo();
    assert_eq!(d.tile().tscene().save(), before);

    // TEd and the game get it freeform, at the height it is shown at.
    let y = over(&d, copy).1.y;
    let ted = wce_tile::project_files::to_ted_for_compile(d.text_for_export(false).unwrap(), false).unwrap().0;
    let ted = String::from_utf8(ted).unwrap();
    assert!(!ted.contains(GROUND_OFFSET_ATTR));
    let sunk = ted.lines().filter(|l| l.contains("name=\"sunk\"")).collect::<Vec<_>>();
    assert!(sunk.len() == 2 && sunk.iter().all(|l| l.contains("MSM_FREEFORM")), "{sunk:?}");
    let ys = sunk.iter().map(|l| l.split("vector(").nth(1).unwrap().split(',').nth(1).unwrap().parse::<f64>().unwrap());
    assert!(ys.into_iter().any(|v| (v - y).abs() < 1e-3), "{y} in {sunk:?}");
}

#[test]
fn a_preview_turns_without_being_made_again_and_as_the_item_will_be() {
    use wce_scene::render_scene::RenderScene;
    use wce_tile_editor::tile_document::{tilt_to, tilted, turned};

    let (_dir, mut d) = open_with_house();
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    let text = b"<BUILDING_INSTANCE key=\"house\" name=\"h\" position=\"vector(0,0,0)\" orientation=\"euler(0,0,0)\" surface_mode=\"MSM_FREEFORM\"/>".to_vec();
    let at = Float3::new(20.0, 3.0, 30.0);
    let shown = |s: &RenderScene| s.entities().iter().filter(|e| e.transient).map(|e| (e.id, e.world)).collect::<Vec<_>>();

    d.tile_mut().set_preview(&mut scene, Some(&text), at, 0.0, None, false);
    let (before, structure) = (shown(&scene), scene.structure_revision());
    assert!(!before.is_empty(), "the preview shows");

    d.tile_mut().set_preview(&mut scene, Some(&text), at, 37.0, None, false);
    let by_yaw = shown(&scene);
    assert_eq!(by_yaw.iter().map(|e| e.0).collect::<Vec<_>>(), before.iter().map(|e| e.0).collect::<Vec<_>>(), "the same entities");
    assert_eq!(scene.structure_revision(), structure, "nothing was made again");
    assert!(by_yaw[0].1 != before[0].1, "it turned");

    // What a click places, shown from its turned text.
    d.tile_mut().set_preview(&mut scene, Some(&turned(&text, 37.0)), at, 0.0, None, false);
    let placed = shown(&scene);
    assert_eq!(placed.len(), by_yaw.len());
    let same = |a: &[(u32, wce_foundation::math::Float4x4)], b: &[(u32, wce_foundation::math::Float4x4)]| {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            for r in 0..3 {
                for c in 0..4 {
                    assert!((a.1.m[r][c] - b.1.m[r][c]).abs() < 1e-3, "[{r}][{c}]: {:?} for {:?}", a.1.m, b.1.m);
                }
            }
        }
    };

    same(&by_yaw, &placed);

    // Tilted to a surface as well: the same entities again, and what a click places: turned, then tilted.
    let normal = Double3::new(0.3, 1.0, -0.2);
    d.tile_mut().set_preview(&mut scene, Some(&text), at, 0.0, None, false);
    let (before, structure) = (shown(&scene), scene.structure_revision());
    d.tile_mut().set_preview(&mut scene, Some(&text), at, 37.0, Some(tilt_to(normal)), false);
    let by_matrix = shown(&scene);
    assert_eq!(by_matrix.iter().map(|e| e.0).collect::<Vec<_>>(), before.iter().map(|e| e.0).collect::<Vec<_>>(), "the same entities");
    assert_eq!(scene.structure_revision(), structure, "nothing was made again");
    d.tile_mut().set_preview(&mut scene, Some(&tilted(&turned(&text, 37.0), normal)), at, 0.0, None, false);
    same(&by_matrix, &shown(&scene));

    // Upright on a slope (Follow slope): what a click places, turned then stood on the slope, as the preview shows it.
    let tilt = d.tile().slope_preview_tilt(&text, at, 37.0);
    assert!((tilt.m[1][1] - 1.0).abs() > 1e-4, "the test tile's ramp tilts it: {tilt:?}");
    d.tile_mut().set_preview(&mut scene, Some(&text), at, 37.0, Some(tilt), false);
    let by_slope = shown(&scene);
    let placed = d.tile().slope_tilted_text(&turned(&text, 37.0), at);
    d.tile_mut().set_preview(&mut scene, Some(&placed), at, 0.0, None, false);
    same(&by_slope, &shown(&scene));
}

#[test]
fn a_map_context_lifts_what_is_drawn_not_the_items_positions() {
    use wce_scene::render_scene::{LfMap, LfSamples, Payload, RenderScene};

    let (_dir, mut d) = open_with_house();
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    let original = text(&d);
    let drawn = |s: &RenderScene| {
        let models = s.entities().iter().filter(|e| matches!(e.payload, Payload::MeshInstance(_)));
        models.map(|e| e.world).collect::<Vec<_>>()
    };
    let before = drawn(&scene);
    assert_eq!(before.len(), 2, "the house's pieces");

    // Rising along x from 0 to 100 over 1000 units.
    let values = LfSamples::new(vec![0, u16::MAX, 0, u16::MAX]);
    let lf = std::sync::Arc::new(LfMap { step: 1000.0, nx: 2, nz: 2, values, scale: 100.0, id: 1, ..Default::default() });
    d.tile_mut().set_context_lf(&mut scene, Some(lf.clone()), true);
    let lifted = drawn(&scene);
    assert_eq!(lifted.len(), before.len());
    for (a, b) in before.iter().zip(&lifted) {
        let (up, lift) = (b.m[1][3] - a.m[1][3], lf.height_at(a.m[0][3], a.m[2][3]));
        assert!(lift > 0.0 && (up - lift).abs() < 1e-3, "lifted by {up}, the LF there is {lift}");
    }
    assert_eq!(text(&d), original);

    d.tile_mut().set_context_lf(&mut scene, None, false);
    assert_eq!(drawn(&scene), before, "without the context where they were");
    d.tile_mut().set_context_lf(&mut scene, Some(lf), false);
    assert_eq!(drawn(&scene), before, "a game whose objects are not lifted");
}

#[test]
fn on_a_map_contexts_lf_the_marks_the_mouse_and_the_gizmo_meet_what_is_drawn() {
    use wce_foundation::math::{length, normalize};
    use wce_scene::render_scene::{LfMap, LfSamples, Overlay, Payload, RenderScene};

    let (_dir, mut d) = open_with_house();
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    let house = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let item = SourceRef { doc: d.id(), item: item_of(house) };
    let mark = {
        let mut o = Overlay::default();
        o.line(Float3::new(5.0, 1.0, 5.0), Float3::new(25.0, 2.0, 9.0), 0xFFFF_FFFF);
        o
    };

    // Every line and shape drawn over the tile, the tool's own mark with them.
    let marks = |d: &mut TileDocument, scene: &mut RenderScene| {
        d.tile_mut().update_view(scene, Float3::new(0.0, 100.0, 0.0));
        d.tile_mut().set_highlight(scene, &[house], None, 1.0, &mark);
        let overlays = scene.entities().iter().filter_map(|e| match &e.payload {
            Payload::Overlay(o) => Some(o.lines.iter().chain(&o.triangles).map(|v| v.p).collect::<Vec<_>>()),
            _ => None,
        });
        let mut all = overlays.flatten().map(|p| [p.x, p.z, p.y]).collect::<Vec<_>>();
        all.sort_by(|a, b| a.partial_cmp(b).unwrap());
        all
    };
    let flat = marks(&mut d, &mut scene);
    assert!(flat.contains(&[25.0, 9.0, 2.0]) && flat.len() > 2, "the tool's mark and the tile's own: {}", flat.len());

    // Rising along x from 0 to 100 over 1000 units.
    let values = LfSamples::new(vec![0, u16::MAX, 0, u16::MAX]);
    let lf = std::sync::Arc::new(LfMap { step: 1000.0, nx: 2, nz: 2, values, scale: 100.0, id: 1, ..Default::default() });
    let at = d.tile().world_position(house);
    let there = lf.height_at(at.x, at.z);
    assert!(there > 0.1, "the test's LF is off its reference under the house: {there}");
    let place = d.item_transform(item);
    assert_eq!(d.item_lift(item), 0.0);
    d.tile_mut().set_context_lf(&mut scene, Some(lf.clone()), true);
    assert_eq!(d.item_lift(item), there, "the gizmo's");
    assert_eq!(d.item_transform(item), place, "its place stays");
    let lifted = marks(&mut d, &mut scene);
    assert_eq!(lifted.len(), flat.len());
    for (a, b) in flat.iter().zip(&lifted) {
        let lift = lf.height_at(a[0], a[1]);
        assert!(a[..2] == b[..2] && (b[2] - a[2] - lift).abs() < 1e-3, "{a:?} drawn at {b:?}, the LF there is {lift}");
    }

    // Slanted rays at the ground and the house where they are drawn.
    let dir = normalize(Float3::new(0.6, -0.5, 0.1));
    let ground = Float3::new(at.x + 20.0, d.tile().terrain_height(at.x + 20.0, at.z), at.z);
    let from = |d: &TileDocument, p: Float3| d.tile().shown_point(p) - dir * 100.0;
    let hit = d.tile().pick_terrain(from(&d, ground), dir).expect("the ground");
    assert!(length(hit - ground) < 0.05, "{hit:?} for {ground:?}: its own height, where it is drawn");
    let middle = Float3::new(at.x, at.y + d.tile().marker_radius(house) * 0.5, at.z);
    assert_eq!(d.tile().pick_instance(from(&d, middle), dir, false), Some(house));

    // A preview stands where its item would be drawn.
    let text = b"<BUILDING_INSTANCE key=\"house\" name=\"h\" position=\"vector(0,0,0)\" orientation=\"euler(0,0,0)\" surface_mode=\"MSM_FREEFORM\"/>".to_vec();
    let previewed = |d: &mut TileDocument, scene: &mut RenderScene| {
        d.tile_mut().set_preview(scene, Some(&text), ground, 0.0, None, false);
        scene.entities().iter().filter(|e| e.transient).map(|e| e.world.m[1][3]).collect::<Vec<_>>()
    };
    let up = previewed(&mut d, &mut scene);
    d.tile_mut().set_context_lf(&mut scene, None, false);
    let down = previewed(&mut d, &mut scene);
    assert!(!up.is_empty() && up.len() == down.len(), "the house's pieces: {} and {}", up.len(), down.len());
    for (a, b) in up.iter().zip(&down) {
        assert!((a - b - lf.height_at(ground.x, ground.z)).abs() < 1e-3, "{a} over {b}");
    }
    d.tile_mut().set_preview(&mut scene, None, ground, 0.0, None, false);
    assert_eq!(marks(&mut d, &mut scene), flat, "without the context as they were");
}

/// What a scene shows of the items: (item, kind, its matrix's bits), sorted.
fn items_shown(scene: &wce_scene::render_scene::RenderScene) -> Vec<(u64, String, Vec<u32>)> {
    let mut out = scene
        .entities()
        .iter()
        .filter(|e| e.source.item != 0)
        .map(|e| (e.source.item, format!("{:?}", e.kind()), e.world.m.iter().flatten().map(|v| v.to_bits()).collect()))
        .collect::<Vec<_>>();
    out.sort();
    out
}

fn two_layers() -> String {
    TED.replace(
        "</LayerInstance>",
        r#"</LayerInstance>
                <LayerInstance flags=" OIF_VISIBLE|OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="Later" orientation="euler(0,0,0)">
                    <children>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(80,0,30)" name="b" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)" key="house"/>
                        <AI_HINT_POLYGON_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(90,0,50)" name="q" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)">
                            <points>
                                <point position="0,0,0"/>
                                <point position="10.0,0,0"/>
                                <point position="0,0,10"/>
                            </points>
                        </AI_HINT_POLYGON_INSTANCE>
                        <AI_HINT_LOCATOR_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(95,0,55)" name="m" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)"/>
                    </children>
                </LayerInstance>"#,
    )
}

#[test]
fn edits_of_a_part_of_the_tile_leave_the_scene_as_a_new_publish_would() {
    use wce_scene::render_scene::RenderScene;

    let (dir, _) = open();
    let tile = dir.path().join("tile.ted");
    let open_text = |text: &[u8]| {
        std::fs::write(&tile, text).unwrap();
        checked(TileProject::open(dir.path()).unwrap(), Some(std::sync::Arc::new(HouseFiles)))
    };

    let mut d = open_text(two_layers().as_bytes());
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    let eye = Float3::new(0.0, 100.0, 0.0);
    d.publish(&mut scene, layer);
    d.tile_mut().update_view(&mut scene, eye);
    let fresh = |text: &[u8]| {
        let mut d = open_text(text);
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        d.tile_mut().update_view(&mut scene, eye);
        items_shown(&scene)
    };

    let same = |d: &mut TileDocument, scene: &mut RenderScene, what: &str| {
        let dirty = d.history_mut().take_dirty();
        assert!(!dirty.all, "not everything: {what}");
        d.republish(scene, layer, &dirty);
        d.tile_mut().update_view(scene, eye);
        let (mine, new) = (items_shown(scene), fresh(&text(d)));
        assert_eq!(mine.len(), new.len(), "{what}");
        for (a, b) in mine.iter().zip(&new) {
            assert_eq!((a.0, &a.1), (b.0, &b.1), "{what}");
            assert!(a.2.iter().zip(&b.2).all(|(x, y)| (f32::from_bits(*x) - f32::from_bits(*y)).abs() < 1e-3), "{what}: {a:?} {b:?}");
        }
    };

    let sc = d.tile().tscene();
    let (first, later) = (sc.find_all("LayerInstance")[0], sc.find_all("LayerInstance")[1]);
    let a = sc.find_all("BUILDING_INSTANCE")[0];
    let polygon = sc.find_all("AI_HINT_POLYGON_INSTANCE")[1];

    assert!(d.rename(a, "another"));
    same(&mut d, &mut scene, "a rename");
    assert_eq!(d.tile().tscene().name(a), "another");

    assert!(d.set_attribute(a, "opacity", "0.5"));
    same(&mut d, &mut scene, "a property the file did not have");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");

    assert!(d.set_attribute(a, "key", "elsewhere"));
    same(&mut d, &mut scene, "another key");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");

    let at = Double3::new(7.0, 0.0, 9.0);
    assert!(d.set_local(later, Some(at), None, 1));
    same(&mut d, &mut scene, "a layer moved");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");

    assert!(d.set_flag(later, "OIF_VISIBLE", false));
    same(&mut d, &mut scene, "a layer hidden");
    d.history_mut().undo();
    same(&mut d, &mut scene, "shown again");
    assert!(d.set_flag(first, "OIF_ACTIVE", false));
    same(&mut d, &mut scene, "a layer locked");
    assert!(scene.entities().iter().any(|e| e.source.item == item_of(a) && e.locked), "its buildings cannot be picked");
    d.history_mut().undo();
    same(&mut d, &mut scene, "unlocked");
    assert!(!scene.entities().iter().any(|e| e.source.item == item_of(a) && e.locked));

    let new = d.add_layer(d.tile().tscene().scene_graph(), "New").unwrap();
    same(&mut d, &mut scene, "a new layer");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");
    assert!(new > first);

    d.polygon_point(polygon, "insert", 0, Float3::new(95.0, 0.0, 55.0), 0).unwrap();
    same(&mut d, &mut scene, "a point added");
    d.polygon_point(polygon, "remove", 3, Float3::default(), 0).unwrap();
    same(&mut d, &mut scene, "a point removed");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");
    d.history_mut().undo();
    same(&mut d, &mut scene, "the first one's undo");

    let copy = d
        .add_polygon(
            Some(first),
            "AI_HINT_POLYGON_INSTANCE",
            "",
            &[Float3::new(1.0, 0.0, 1.0), Float3::new(5.0, 0.0, 1.0), Float3::new(1.0, 0.0, 5.0)],
        )
        .unwrap();
    same(&mut d, &mut scene, "a new polygon");
    d.history_mut().undo();
    same(&mut d, &mut scene, "its undo");
    assert!(copy > a);

    // Moved in the list (a move to a layer, a group made or taken apart): the scene is renumbered, only what moved is made again.
    let undo_redo = |d: &mut TileDocument, scene: &mut RenderScene, what: &str| {
        same(d, scene, what);
        d.history_mut().undo();
        same(d, scene, &format!("{what}: undone"));
        d.history_mut().redo();
        same(d, scene, &format!("{what}: done again"));
    };

    let a = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let later = d.tile().tscene().find_all("LayerInstance")[1];
    d.move_items(&[a], later, None).unwrap();
    undo_redo(&mut d, &mut scene, "a building moved to a later layer");
    d.history_mut().undo();
    same(&mut d, &mut scene, "back in its layer");
    assert!(d.move_to_layer(a, later).unwrap());
    undo_redo(&mut d, &mut scene, "a building moved to a later layer alone");

    let sc = d.tile().tscene();
    let (first, later) = (sc.find_all("LayerInstance")[0], sc.find_all("LayerInstance")[1]);
    let polygon = sc.find_all("AI_HINT_POLYGON_INSTANCE")[0];
    d.move_items(&[later], first, None).unwrap();
    undo_redo(&mut d, &mut scene, "a layer moved into another");

    let sc = d.tile().tscene();
    let first = sc.find_all("LayerInstance")[0];
    let (b, polygon) = (sc.find_all("BUILDING_INSTANCE")[0], sc.find_all("AI_HINT_POLYGON_INSTANCE").into_iter().next().unwrap_or(polygon));
    let g = d.group_instances(&[b, polygon], first, "").unwrap();
    undo_redo(&mut d, &mut scene, "a group made");

    let first = d.tile().tscene().find_all("LayerInstance")[0];
    let g = d.tile().tscene().find_all("UserInstanceGroup").into_iter().next().unwrap_or(g);
    d.ungroup(&[g], first).unwrap();
    undo_redo(&mut d, &mut scene, "the group taken apart");

    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    d.group_items(&[b], "Grouped").unwrap();
    undo_redo(&mut d, &mut scene, "a building grouped into a new layer");

    // The Inspector's edit of several items: what is shown follows as a layer's eye does, a move as the gizmo's.
    let all = d.tile().tscene().find_all("BUILDING_INSTANCE");
    assert!(d.set_attribute_all(&all, "flags", " OIF_ACTIVE"));
    undo_redo(&mut d, &mut scene, "buildings hidden together");
    assert!(d.set_attribute_all(&all, "position", "vector(3,0,4)"));
    undo_redo(&mut d, &mut scene, "buildings moved together");
    assert!(d.set_attribute_all(&all, "surface_mode", "MSM_FREEFORM"));
    undo_redo(&mut d, &mut scene, "buildings off the ground together");

    // The area brush: an area grown, cut in two (the second piece a copy of it), taken away whole.
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let attrs = BTreeMap::from([("name".to_owned(), "Marsh".to_owned())]);
    let new =
        wce_tile_editor::tile_document::area_brush::NewArea { kind: "NOGO_REGION_POLYGON_INSTANCE", into: layer, key: "", attrs: &attrs };
    let line = (0..8).map(|i| (10.0 + i as f32 * 3.0, 20.0)).collect::<Vec<_>>();
    let area = d.area_stroke(None, Some(new), &line, 4.0, false).unwrap()[0];
    same(&mut d, &mut scene, "an area painted");
    let more = (0..6).map(|i| (34.0 + i as f32 * 3.0, 20.0)).collect::<Vec<_>>();
    assert_eq!(d.area_stroke(Some(area), None, &more, 4.0, false).unwrap(), [area]);
    undo_redo(&mut d, &mut scene, "an area grown");
    let cut = (0..6).map(|i| (27.0, 10.0 + i as f32 * 4.0)).collect::<Vec<_>>();
    assert_eq!(d.area_stroke(Some(area), None, &cut, 3.0, true).unwrap().len(), 2);
    undo_redo(&mut d, &mut scene, "an area cut in two");
    d.history_mut().undo();
    same(&mut d, &mut scene, "one area again");
    let all = (0..20).flat_map(|i| (0..4).map(move |j| (8.0 + i as f32 * 2.5, 12.0 + j as f32 * 5.0))).collect::<Vec<_>>();
    assert!(d.area_stroke(Some(area), None, &all, 6.0, true).unwrap().is_empty());
    undo_redo(&mut d, &mut scene, "an area taken away whole");

    // A holder's shape drawn again: the one it replaces goes, the new one comes in its place, the holder follows.
    let graph = d.tile().tscene().scene_graph().unwrap();
    let node = d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(60.0, 0.0, 60.0)), "").unwrap();
    same(&mut d, &mut scene, "a siege AI node");
    let boundary = BTreeMap::from([("name".to_owned(), "Boundary".to_owned())]);
    let tri = Create::Line(vec![Float3::new(55.0, 0.0, 55.0), Float3::new(64.0, 0.0, 55.0), Float3::new(59.0, 0.0, 62.0)]);
    d.create_with("SIEGE_AI_POLYGON_INSTANCE", node, &tri, "", &boundary).unwrap();
    undo_redo(&mut d, &mut scene, "a node's boundary drawn again");
    let bbox = BTreeMap::from([("name".to_owned(), "Bounding Box".to_owned())]);
    d.create_with("SIEGE_AI_POLYGON_INSTANCE", node, &tri, "", &bbox).unwrap();
    undo_redo(&mut d, &mut scene, "a node's bounding box drawn again");

    // One undo entry of an add and edits after it (a river drawn and snapped to its links): the scene follows the add, then the edits.
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let added = d.duplicate(b).unwrap();
    assert!(d.set_attribute(added, "opacity", "0.5"));
    assert!(d.set_attribute(b, "opacity", "0.25"));
    d.join_last(3, "Duplicate and fade");
    undo_redo(&mut d, &mut scene, "an add with edits after it");
}

#[test]
fn an_item_added_or_removed_leaves_the_scene_as_a_new_publish_would_without_making_the_rest_again() {
    use wce_scene::render_scene::RenderScene;
    use wce_tile_editor::tile_document::FlipPlane;

    let two_layers = two_layers();
    let (dir, _) = open();
    let tile = dir.path().join("tile.ted");
    let open_text = |text: &[u8]| {
        std::fs::write(&tile, text).unwrap();
        checked(TileProject::open(dir.path()).unwrap(), Some(std::sync::Arc::new(HouseFiles)))
    };

    let mut d = open_text(two_layers.as_bytes());
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    let eye = Float3::new(0.0, 100.0, 0.0);
    d.publish(&mut scene, layer);
    d.tile_mut().update_view(&mut scene, eye);
    let fresh = |text: &[u8]| {
        let mut d = open_text(text);
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        d.tile_mut().update_view(&mut scene, eye);
        items_shown(&scene)
    };

    let follow = |d: &mut TileDocument, scene: &mut RenderScene| {
        let dirty = d.history_mut().take_dirty();
        assert!(!dirty.all, "not everything: {}", d.history().name(d.history().position().saturating_sub(1)));
        d.republish(scene, layer, &dirty);
        d.tile_mut().update_view(scene, eye);
    };

    let sc = d.tile().tscene();
    let (first_layer, a) = (sc.find_all("LayerInstance")[0], sc.find_all("BUILDING_INSTANCE")[0]);
    let later = sc.find_all("BUILDING_INSTANCE")[1];
    let terrain_and_later = scene.entities().iter().filter(|e| e.source.item == item_of(later)).map(|e| e.id).collect::<Vec<_>>();
    assert!(!terrain_and_later.is_empty(), "the building has its pieces");
    let original = items_shown(&scene);

    // Pasted into the first layer: all that is in the second one takes other numbers.
    let items = d.copy_items(&[a]);
    let new = d.paste(&items, first_layer, Float3::new(5.0, 0.0, 5.0)).unwrap();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after an insert");
    let moved = scene.entities().iter().filter(|e| e.source.item == item_of(later + 1)).map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(moved, terrain_and_later, "the entities stay, with the new number");

    // A flip touches what it moves alone.
    d.flip(&new, FlipPlane { x: 40.0, z: 0.0, angle: 30.0 }, None).unwrap();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after a flip");
    d.history_mut().undo();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after its undo");

    // A copy across, its undo, the redo.
    let polygon = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    d.flip(&[polygon], FlipPlane { x: 40.0, z: 0.0, angle: 0.0 }, Some(first_layer)).unwrap();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after a copy across");
    d.history_mut().undo();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after its undo");
    d.history_mut().redo();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after its redo");
    d.history_mut().undo();
    follow(&mut d, &mut scene);

    // Removed: what it held goes, the numbers come back; undone: it comes back.
    assert!(d.remove(new[0]));
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), original, "after a removal");
    d.history_mut().undo();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), fresh(&text(&d)), "after its undo");
    d.history_mut().undo();
    follow(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), original, "the paste undone");
}

#[test]
fn a_flip_leaves_a_splines_unused_handles_turns_a_walls_side_and_mirrors_a_shelters_target() {
    use wce_tile::splines;
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::FlipPlane;

    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<SplineRiverInstance flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,10)" name="r" surface_mode="MSM_FREEFORM" orientation="euler(0,0.4,0)" wce_river_height="game">
                            <points>
                                <point position="0,0,0" controlIn="0,0,0" controlOut="4,0,0"/>
                                <point position="10,0,0" controlIn="6,0,1" controlOut="14,0,-1"/>
                                <point position="20,0,5" controlIn="16,0,5" controlOut="0,0,0"/>
                            </points>
                        </SplineRiverInstance>
                        <WceWallSpline flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(0,0,0)" name="w" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)" polygon_closed="0" wall_base="barbarian_fort_straight" wall_side="kit">
                            <points>
                                <point position="60,0,60"/>
                                <point position="80,0,60"/>
                            </points>
                        </WceWallSpline>
                        <CivilianShelter flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(30,0,30)" name="s" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)" target="vector(35,0,32)"/>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let original = self::text(&d);
    let unit = d.tile().unit();
    let sc = d.tile().tscene();
    let (river, wall, shelter) =
        (sc.find_all("SplineRiverInstance")[0], sc.find_all("WceWallSpline")[0], sc.find_all("CivilianShelter")[0]);
    let world = |d: &TileDocument, p: Double3| {
        let w = world_transform(d.tile().tscene(), river);
        w.position + w.rotation * p
    };

    let before = splines::read(d.tile().tscene(), river);
    let (mid, handle) = (world(&d, before[1].position), world(&d, before[1].control_out));
    let plane = FlipPlane { x: 50.0, z: 0.0, angle: 0.0 };
    let mirrored = |p: Double3| Double3::new(2.0 * 50.0 * unit - p.x, p.y, p.z);
    let near = |a: Double3, b: Double3| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3;

    d.flip(&[river, wall, shelter], plane, None).unwrap();

    let after = splines::read(d.tile().tscene(), river);
    assert!(near(world(&d, after[1].position), mirrored(mid)), "{:?}", world(&d, after[1].position));
    assert!(near(world(&d, after[1].control_out), mirrored(handle)), "the handles go with the points");
    assert_eq!(after[0].control_in, Double3::ZERO, "an unused handle stays unused");
    assert_eq!(after[2].control_out, Double3::ZERO, "an unused handle stays unused");

    assert_eq!(d.tile().tscene().doc().get(wall, "wall_flip").as_deref(), Some("true"), "its outer face stays the outer one");
    let target = d.tile().tscene().doc().get(shelter, "target").unwrap();
    let t = wce_tile::ted_scene::parse_vec3(&target, "vector").unwrap();
    assert!(near(t, Double3::new(100.0 * unit - 35.0, 0.0, 32.0)), "{target}");

    d.history_mut().undo();
    assert_eq!(self::text(&d), original, "undo gives the file back");
}

#[test]
fn a_flip_keeps_what_follows_the_landscape_as_high_above_the_ground() {
    use wce_tile::splines;
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::FlipPlane;

    // The height map of `open` rises along x, so the other side of the plane is higher.
    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<SplineRiverInstance flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,10)" name="land" surface_mode="MSM_LANDSCAPE" orientation="euler(0,0,0)" wce_river_height="game">
                            <points>
                                <point position="0,1,0" controlIn="0,0,0" controlOut="4,1,0"/>
                                <point position="10,2,0" controlIn="6,2,1" controlOut="0,0,0"/>
                            </points>
                        </SplineRiverInstance>
                        <SplineRiverInstance flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,10)" name="free" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)" wce_river_height="game">
                            <points>
                                <point position="0,1,0" controlIn="0,0,0" controlOut="4,1,0"/>
                                <point position="10,2,0" controlIn="6,2,1" controlOut="0,0,0"/>
                            </points>
                        </SplineRiverInstance>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let sc = d.tile().tscene();
    let (land, free) = (sc.find_all("SplineRiverInstance")[0], sc.find_all("SplineRiverInstance")[1]);
    let unit = d.tile().unit();
    let world = |d: &TileDocument, e: usize, p: Double3| {
        let w = world_transform(d.tile().tscene(), e);
        w.position + w.rotation * p
    };

    let ground = |d: &TileDocument, p: Double3| f64::from(d.tile().terrain_height((p.x / unit) as f32, (p.z / unit) as f32)) * unit;
    let points = |d: &TileDocument, e: usize| splines::read(d.tile().tscene(), e);
    let (before, before_free) = (points(&d, land), points(&d, free));
    let above = before.iter().map(|p| world(&d, land, p.position)).map(|p| p.y - ground(&d, p)).collect::<Vec<_>>();
    let first_y = world(&d, land, before[0].position).y;
    let handle_above = world(&d, land, before[0].control_out).y - world(&d, land, before[0].position).y;
    let free_y = before_free.iter().map(|p| world(&d, free, p.position).y).collect::<Vec<_>>();

    d.flip(&[land, free], FlipPlane { x: 40.0, z: 0.0, angle: 0.0 }, None).unwrap();

    let after = points(&d, land);
    for (p, was) in after.iter().zip(&above) {
        let q = world(&d, land, p.position);
        assert!((q.y - ground(&d, q) - was).abs() < 1e-2, "{} above the ground, was {was}", q.y - ground(&d, q));
    }

    let moved = world(&d, land, after[0].position).y - first_y;
    assert!(moved.abs() > 0.1, "the ground is another height there: {moved}");
    assert!(
        (world(&d, land, after[0].control_out).y - world(&d, land, after[0].position).y - handle_above).abs() < 1e-2,
        "a handle goes with its point"
    );
    assert_eq!(after[1].control_out, Double3::ZERO);

    for (p, y) in points(&d, free).iter().zip(&free_y) {
        assert!((world(&d, free, p.position).y - y).abs() < 1e-6, "a freeform one keeps its height");
    }
}

#[test]
fn a_flipped_river_of_teds_goes_where_the_game_has_it_and_keeps_its_real_heights() {
    use wce_tile::river_files::{Factors, RIVER_HEIGHT_ATTR, river_files};
    use wce_tile::splines;
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::FlipPlane;

    // No mark and no file yet: as TEd's today, at scene / 1.25 in the game.
    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<SplineRiverInstance flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,10,10)" name="r" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)">
                            <points>
                                <point position="0,0,0" controlIn="0,0,0" controlOut="4,0,0"/>
                                <point position="10,5,0" controlIn="6,5,1" controlOut="0,0,0"/>
                            </points>
                        </SplineRiverInstance>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let original = self::text(&d);
    let sc = d.tile().tscene();
    let river = sc.find_all("SplineRiverInstance")[0];
    let layer = sc.find_all("LayerInstance")[0];
    assert_eq!(Factors::of(sc, river, None).height, 1.25, "TEd's");

    let world = |d: &TileDocument, e: usize| {
        let w = world_transform(d.tile().tscene(), e);
        splines::read(d.tile().tscene(), e).iter().map(|p| (w.position + w.rotation * p.position).y).collect::<Vec<_>>()
    };

    let source = world(&d, river);
    let plane = FlipPlane { x: 40.0, z: 0.0, angle: 0.0 };

    // A copy: the source stays as it was, the copy has in the scene the height the source has in game.
    let copy = d.flip(&[river], plane, Some(layer)).unwrap()[0];
    let sc = d.tile().tscene();
    assert!(sc.doc().get(river, RIVER_HEIGHT_ATTR).is_none());
    assert_eq!(sc.doc().get(copy, RIVER_HEIGHT_ATTR).as_deref(), Some("game"));
    assert_eq!(Factors::of(sc, copy, None).height, 1.0);
    for (a, b) in source.iter().zip(world(&d, copy)) {
        assert!((a / 1.25 - b).abs() < 1e-6, "{a} / 1.25 against {b}");
    }

    // Their files: both at the same height for the game.
    let files = river_files(d.tile().tscene(), None, false);
    let first_y = |t: &[u8]| {
        let t = String::from_utf8_lossy(t).into_owned();
        t.split(" y=\"").nth(1).unwrap().split('"').next().unwrap().parse::<f64>().unwrap()
    };
    assert_eq!(first_y(&files[0].1), first_y(&files[1].1), "the same height in game");

    d.history_mut().undo();
    assert_eq!(self::text(&d), original, "undo gives the file back");
}

#[test]
fn a_flip_of_a_prefab_reference_stays_a_reference_with_its_items_as_overrides_and_its_copy_is_refused_inside_one() {
    use wce_tile::project_files::PREFAB_ATTR;
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::FlipPlane;

    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<UserInstanceGroup flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(100,0,100)" name="g" surface_mode="MSM_FREEFORM" orientation="euler(0,0.5,0)" wce_prefab="set">
                            <children>
                                <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,0)" name="in1" surface_mode="MSM_FREEFORM" orientation="euler(0,0.3,0)" key="house"/>
                            </children>
                        </UserInstanceGroup>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let original = self::text(&d);
    let unit = d.tile().unit();
    let sc = d.tile().tscene();
    let (group, item) = (sc.find_all("UserInstanceGroup")[0], sc.find_all("BUILDING_INSTANCE")[1]);
    let p = world_transform(sc, item).position;
    let plane = FlipPlane { x: 50.0, z: 0.0, angle: 0.0 };

    d.flip(&[group], plane, None).unwrap();
    let q = world_transform(d.tile().tscene(), item).position;
    assert!((q.x - (100.0 * unit - p.x)).abs() < 1e-3 && (q.z - p.z).abs() < 1e-3, "{q:?}");
    assert_eq!(d.tile().tscene().doc().get(group, PREFAB_ATTR).as_deref(), Some("set"), "still a reference");
    d.history_mut().undo();
    assert_eq!(self::text(&d), original);

    // A copy cannot go into a reference: its items are values only.
    assert!(d.flip(&[item], plane, Some(group)).is_err());
    assert_eq!(self::text(&d), original);
}

#[test]
fn a_fires_char_moves_the_instances_and_nothing_else() {
    use wce_scene::render_scene::{Payload, RenderScene};

    let (_dir, mut d) = open_with_house();
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    let building = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let burn = |scene: &RenderScene| {
        scene
            .entities()
            .iter()
            .find_map(|e| match &e.payload {
                Payload::MeshInstance(mi) if e.source.item == item_of(building) => Some((mi.p6[0], mi.burning)),
                _ => None,
            })
            .unwrap()
    };

    d.tile_mut().update_fire(&mut scene, 0.0);
    d.tile_mut().fire_start(building, 0.0);
    d.tile_mut().update_fire(&mut scene, 0.1);
    assert!(burn(&scene).1, "it burns");

    let structure = scene.structure_revision();
    let mut cursor = 0;
    let _ = scene.burn_since(&mut cursor);
    let was = burn(&scene).0;
    d.tile_mut().update_fire(&mut scene, 9.0);
    assert!(burn(&scene).0 > was, "the char moves");
    assert_eq!(scene.structure_revision(), structure, "nothing is built again");
    assert!(!scene.burn_since(&mut cursor).unwrap().is_empty(), "the renderer is told");

    // Past stage one a standing piece keeps its flames and 0.3: nothing is built again.
    d.tile_mut().update_fire(&mut scene, 20.0);
    assert!((burn(&scene).0 - 0.3).abs() < 1e-6, "a standing piece holds the first stage's char");
    assert_eq!(scene.structure_revision(), structure);

    // Destroyed (piece01 at its last level), it takes the second stage: what plays changes, and that is built.
    assert!(d.set_attribute(building, "destruction_level", "1"));
    d.publish(&mut scene, layer);
    let structure = scene.structure_revision();
    d.tile_mut().update_fire(&mut scene, 21.0);
    assert!(scene.structure_revision() != structure);
    assert_eq!(d.tile().fire_look(building, 0).map(|l| l.1), Some(2), "the destroyed piece");
    assert_eq!(d.tile().fire_look(building, 1).map(|l| l.1), Some(1), "piece02 has one level: it stands");
    d.tile_mut().update_fire(&mut scene, 22.0);
    assert!((d.tile().fire_look(building, 0).unwrap().0 - 0.7).abs() < 1e-6, "the game's floor");
}

#[test]
fn a_flip_mirrors_places_and_headings_undoes_at_once_and_can_copy() {
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::FlipPlane;

    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<UserInstanceGroup flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(100,0,100)" name="g" surface_mode="MSM_FREEFORM" orientation="euler(0,0.5,0)">
                            <children>
                                <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,0)" name="in1" surface_mode="MSM_FREEFORM" orientation="euler(0,0.3,0)" key="house"/>
                                <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(0,0,40)" name="in2" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)" key="house"/>
                            </children>
                        </UserInstanceGroup>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let original = self::text(&d);
    let unit = d.tile().unit();
    let sc = d.tile().tscene();
    let (group, in1, in2) = (sc.find_all("UserInstanceGroup")[0], sc.find_all("BUILDING_INSTANCE")[1], sc.find_all("BUILDING_INSTANCE")[2]);
    let polygon = sc.find_all("AI_HINT_POLYGON_INSTANCE")[0];
    let pos = |d: &TileDocument, e: usize| world_transform(d.tile().tscene(), e).position;
    let (p1, p2) = (pos(&d, in1), pos(&d, in2));
    let forward = |d: &TileDocument, e: usize| world_transform(d.tile().tscene(), e).rotation.col(2);
    let f1 = forward(&d, in1);
    let world_point = |d: &TileDocument, i: usize| {
        let sc = d.tile().tscene();
        let w = world_transform(sc, polygon);
        w.position + w.rotation * sc.point_position(sc.polygon_points(polygon)[i]).unwrap()
    };

    let q1 = world_point(&d, 1);

    // Across the plane at x = 50 m: every item at its own mirror, so the group's layout mirrors and is not turned as one.
    let plane = FlipPlane { x: 50.0, z: 0.0, angle: 0.0 };
    let before = d.history().size();
    d.flip(&[group, polygon], plane, None).unwrap();
    assert_eq!(d.history().size(), before + 1, "one undo entry");
    let mirrored = |p: Double3| Double3::new(2.0 * 50.0 * unit - p.x, p.y, p.z);
    let near = |a: Double3, b: Double3| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3;
    assert!(near(pos(&d, in1), mirrored(p1)) && near(pos(&d, in2), mirrored(p2)), "{:?}", pos(&d, in1));
    assert!(near(forward(&d, in1), Double3::new(-f1.x, f1.y, f1.z)), "the heading is reflected: {:?} from {f1:?}", forward(&d, in1));
    let r = world_transform(d.tile().tscene(), in1).rotation;
    let det = r.col(0).x * (r.col(1).y * r.col(2).z - r.col(1).z * r.col(2).y)
        - r.col(0).y * (r.col(1).x * r.col(2).z - r.col(1).z * r.col(2).x)
        + r.col(0).z * (r.col(1).x * r.col(2).y - r.col(1).y * r.col(2).x);
    assert!((det - 1.0).abs() < 1e-6, "still a rotation: {det}");

    // On the landscape: its height is the ground's over there (a_flip_keeps_what_follows_the_landscape_as_high_above_the_ground).
    let p = world_point(&d, 1);
    assert!(near(Double3::new(p.x, q1.y, p.z), mirrored(q1)), "a polygon's points mirror: {p:?}");

    d.history_mut().undo();
    assert_eq!(self::text(&d), original, "undo gives the file back");

    // A copy leaves the items where they are and adds the mirrored ones.
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let n = d.tile().tscene().find_all("BUILDING_INSTANCE").len();
    let went = d.flip(&[in2], plane, Some(layer)).unwrap();
    assert_eq!(went.len(), 1);
    assert_eq!(d.tile().tscene().find_all("BUILDING_INSTANCE").len(), n + 1);
    assert!(near(pos(&d, went[0]), mirrored(p2)), "{:?}", pos(&d, went[0]));
    d.history_mut().undo();
    assert_eq!(self::text(&d), original);
}

#[test]
fn a_whole_tile_flip_mirrors_the_items_and_the_ground_under_them_and_undoes_at_once() {
    use wce_tile::world_transform::world_transform;
    use wce_tile_editor::tile_document::TileFlipAxis;

    let (_dir, mut d) = open();
    let original = text(&d);
    let unit = d.tile().unit();
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    let house = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let pos = |d: &TileDocument| world_transform(d.tile().tscene(), house).position;
    let p0 = pos(&d);
    let (hx, hz) = ((p0.x / unit) as f32, (p0.z / unit) as f32);
    let ground_before = d.tile().terrain_height(hx, hz);
    let heights = |d: &TileDocument| {
        (0..9)
            .flat_map(|i| (0..9).map(move |j| (i as f32 * ex / 8.0, j as f32 * ez / 8.0)))
            .map(|(x, z)| d.tile().terrain_height(x, z))
            .collect::<Vec<_>>()
    };
    let before_heights = heights(&d);
    let size = d.history().size();

    for axis in [TileFlipAxis::X, TileFlipAxis::Z] {
        d.flip_tile(axis).unwrap();
        assert_eq!(d.history().size(), size + 1, "one undo entry");
        let p = pos(&d);
        let (mx, mz) = if axis == TileFlipAxis::X { (ex - hx, hz) } else { (hx, ez - hz) };
        assert!(
            ((p.x / unit) as f32 - mx).abs() < 1e-3 && ((p.z / unit) as f32 - mz).abs() < 1e-3,
            "{axis:?}: the house goes across: {p:?}"
        );
        assert!((p.y - p0.y).abs() < 1e-6, "{axis:?}: a landscape item keeps its height, the ground went with it");
        let ground = d.tile().terrain_height(mx, mz);
        assert!((ground - ground_before).abs() < 1e-3, "{axis:?}: the ground under it went with it: {ground} vs {ground_before}");
        let mirrored = heights(&d);
        for i in 0..9 {
            for j in 0..9 {
                let (a, b) = if axis == TileFlipAxis::X { (8 - i, j) } else { (i, 8 - j) };
                assert!((mirrored[i * 9 + j] - before_heights[a * 9 + b]).abs() < 1e-3, "{axis:?}: the heights mirror at ({i}, {j})");
            }
        }

        d.history_mut().undo();
        assert_eq!(text(&d), original, "{axis:?}: undo gives the file back");
        assert_eq!(heights(&d), before_heights, "{axis:?}: and the heights");
        d.history_mut().redo();
        assert!(((pos(&d).x / unit) as f32 - mx).abs() < 1e-3, "{axis:?}: redo");
        assert_eq!(heights(&d), mirrored, "{axis:?}: redo mirrors the heights again");
        d.history_mut().undo();
    }
}

#[test]
fn a_whole_tile_flip_mirrors_the_terrain_layers_and_undoes_them() {
    use wce_tile_editor::tile_document::TileFlipAxis;
    use wce_tile_editor::tile_document::layers::LayerType;

    let (_dir, mut d) = open();
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    let heights = |d: &TileDocument| {
        (0..9)
            .flat_map(|i| (0..9).map(move |j| (i as f32 * ex / 8.0, j as f32 * ez / 8.0)))
            .map(|(x, z)| d.tile().terrain_height(x, z))
            .collect::<Vec<_>>()
    };
    let layer = d.add_terrain_layer(LayerType::Height, "bump").unwrap();
    d.set_working_layer(LayerType::Height, Some(layer));
    d.brush_step(BrushKind::Raise, ex * 0.25, ez * 0.25, BrushSettings::default(), 0.05);
    d.end_stroke();
    d.refresh_terrain();
    let before = heights(&d);

    d.flip_tile(TileFlipAxis::X).unwrap();
    d.refresh_terrain();
    let after = heights(&d);
    for i in 0..9 {
        for j in 0..9 {
            assert!((after[i * 9 + j] - before[(8 - i) * 9 + j]).abs() < 1e-3, "the heights mirror at ({i}, {j})");
        }
    }

    // The layer itself went across: hidden, the bump goes with it from both sides.
    d.set_terrain_layer_visible(LayerType::Height, layer, false);
    d.refresh_terrain();
    let hidden = heights(&d);
    d.set_terrain_layer_visible(LayerType::Height, layer, true);
    d.refresh_terrain();
    assert_eq!(heights(&d), after);
    assert!(hidden.iter().zip(&after).any(|(a, b)| (a - b).abs() > 1e-3), "the bump is in the layer");

    d.history_mut().undo();
    d.history_mut().undo();
    d.history_mut().undo();
    d.refresh_terrain();
    assert_eq!(heights(&d), before, "undo puts the layer back where it was");
}

/// `open`'s tile with a 32 x 32 blend map: all the first texture, but channel 5 in its west quarter.
fn open_with_blend() -> (tempfile::TempDir, TileDocument) {
    let (dir, _) = open();
    let (w, h) = (32u32, 32u32);
    let mut bytes = wce_formats::image_containers::TiffFile::ted_header(w, h);
    for _ in 0..h {
        for x in 0..w {
            let mut px = [0u16; 16];
            px[if x < w / 4 { 5 } else { 0 }] = u16::MAX;
            bytes.extend(px.iter().flat_map(|v| v.to_le_bytes()));
        }
    }

    std::fs::write(dir.path().join("blend_map.tif"), bytes).unwrap();
    let doc = checked(TileProject::open(dir.path()).unwrap(), None);
    (dir, doc)
}

#[test]
fn painting_the_whole_tile_is_one_dab_everywhere_and_one_undo_entry() {
    let (_dir, mut d) = open_with_blend();
    d.tile_mut().load_blend().unwrap();
    let weights = |d: &TileDocument| d.project().blend.as_ref().unwrap().weights().to_vec();
    let before = weights(&d);
    let size = d.history().size();

    // Full strength: every pixel is the texture.
    let s = BrushSettings { opacity: 1.0, ..BrushSettings::default() };
    assert!(d.paint_whole_tile(BrushKind::Paint(9), &s).unwrap());
    assert_eq!(d.history().size(), size + 1);
    assert!(weights(&d).chunks(16).all(|p| p[9] == u16::MAX && p.iter().map(|&v| u32::from(v)).sum::<u32>() == 65535), "all channel 9");
    assert!(!d.paint_whole_tile(BrushKind::Paint(9), &s).unwrap(), "again: nothing changes, no entry");
    assert_eq!(d.history().size(), size + 1);
    d.history_mut().undo();
    assert_eq!(weights(&d), before);
    d.history_mut().redo();
    assert!(weights(&d).chunks(16).all(|p| p[9] == u16::MAX));
    d.history_mut().undo();

    // Half strength: half of what each pixel held moves over, the same everywhere.
    let s = BrushSettings { opacity: 0.5, ..BrushSettings::default() };
    d.paint_whole_tile(BrushKind::Paint(9), &s).unwrap();
    assert!(weights(&d).chunks(16).all(|p| (i32::from(p[9]) - 32768).abs() <= 1), "half: {:?}", &weights(&d)[..16]);
}

#[test]
fn a_whole_tile_flip_mirrors_the_blend_map() {
    use wce_tile_editor::tile_document::TileFlipAxis;

    let (_dir, mut d) = open_with_blend();
    d.flip_tile(TileFlipAxis::X).unwrap();
    let b = d.project().blend.as_ref().unwrap();
    assert!((0..32).all(|x| (b.pixel(x, 7)[5] == u16::MAX) == (x >= 24)), "the painted quarter is in the east now");
    d.history_mut().undo();
    let b = d.project().blend.as_ref().unwrap();
    assert!((0..32).all(|x| (b.pixel(x, 7)[5] == u16::MAX) == (x < 8)));
}

#[test]
fn the_steps_of_a_drag_are_one_entry() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    for v in [0.9, 0.7, 0.4] {
        inspect(&mut d, b, Some(("opacity", Edit::Float(v))));
    }

    assert_eq!(d.history().size(), 1);
    assert_eq!(d.tile().tscene().doc().get(b, "opacity").as_deref(), Some("0.4"));
    d.history_mut().undo();
    assert_eq!(text(&d), original);
    d.history_mut().redo();
    assert_eq!(d.tile().tscene().doc().get(b, "opacity").as_deref(), Some("0.4"));
}

#[test]
fn a_polygon_keeps_its_twins_and_its_rules() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let p = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    let rows = inspect(&mut d, p, None);

    // The area is shown, not edited; the radius of a polygon (not a circle) is not in the grid.
    assert!(rows.iter().any(|r| r == "text:area"));
    assert!(!rows.iter().any(|r| r == "radius" || r == "text:radius"));
    inspect(&mut d, p, Some(("generated", Edit::Bool(true))));
    assert_eq!(d.tile().tscene().doc().get(p, "generated").as_deref(), Some("true"));
    assert_eq!(d.tile().tscene().doc().get(p, "is_generated").as_deref(), Some("true"), "the file keeps both");
    inspect(&mut d, p, Some(("hint_type", Edit::Choice(1))));
    assert_eq!(d.tile().tscene().doc().get(p, "hint_type").as_deref(), Some("AIH_DEFENSIVE_HILL"));
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn layers_show_only_what_teds_grid_shows() {
    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let rows = inspect(&mut d, layer, None);
    assert!(rows.iter().any(|r| r.starts_with("flags")) && rows.iter().any(|r| r == "export_type") && rows.iter().any(|r| r == "position"));
    assert!(!rows.iter().any(|r| r == "surface_mode" || r == "euler"), "a layer has neither: {rows:?}");
    inspect(&mut d, layer, Some(("export_type", Edit::Choice(3))));
    assert_eq!(d.tile().tscene().doc().get(layer, "export_type").as_deref(), Some("LayerExportType_Escalation1"));
}

#[test]
fn a_layer_is_moved_by_its_position_and_everything_below_it_follows() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let before = d.tile().world_position(b);
    assert!(d.set_local(layer, Some(Double3::new(20.0, 0.0, 0.0)), None, 0));
    assert!((d.tile().world_position(b).x - before.x - 10.0).abs() < 1e-3, "the building follows its layer (20 scene units are 10 m)");
    d.history_mut().undo();
    assert_eq!(text(&d), original);
    assert!((d.tile().world_position(b).x - before.x).abs() < 1e-4);
}

/// Two pieces (and a second destruction level of the first) for the building key "house".
struct HouseFiles;

impl wce_vfs::files::Files for HouseFiles {
    fn read(&self, _: &str) -> Result<Vec<u8>, String> {
        Err("no such file".to_owned())
    }

    fn exists(&self, _: &str) -> bool {
        false
    }

    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        if prefix != "rigidmodels/buildings/" || extension != ".rigid_model_v2" {
            return vec![];
        }

        ["house_piece01_destruct01", "house_piece01_destruct02", "house_piece02_destruct01"]
            .iter()
            .map(|f| format!("rigidmodels/buildings/house/{f}.rigid_model_v2"))
            .collect()
    }
}

fn open_with_house() -> (tempfile::TempDir, TileDocument) {
    let (dir, d) = open();
    let project = TileProject::open(dir.path()).unwrap();
    drop(d);
    let d = checked(project, Some(std::sync::Arc::new(HouseFiles)));
    (dir, d)
}

#[test]
fn the_pieces_of_a_building_have_their_own_properties() {
    let (_dir, mut d) = open_with_house();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];

    // One item per piece (the destruction states of a piece are not pieces).
    let count = d.tile().model_of(b).filter(|m| m.ok).map_or(0, |m| m.pieces.len());
    assert_eq!(count, 2, "two pieces");
    let pieces = (0..count)
        .map(|i| wce_scene::render_scene::SourceRef { doc: d.id(), item: wce_tile_editor::tile_document::piece_item(b, i) })
        .collect::<Vec<_>>();

    // The grid of a piece is TEd's: flags, surface_mode, position, orientation, scale, opacity, burn ..., seasons, destruction_level.
    let rows = {
        let mut r = Rows::default();
        d.inspect(pieces[0], &mut r);
        r.fields
    };
    for f in [
        "flags.visible",
        "surface_mode",
        "position",
        "orientation",
        "scale",
        "opacity",
        "burn",
        "burn_amount",
        "bounds_colour",
        "show_collision",
        "seasons.Winter",
        "destruction_level",
    ] {
        assert!(rows.iter().any(|r| r == f), "{f} is in the grid of a piece: {rows:?}");
    }

    // An edit of a piece lives in the session: no undo entry, the tile is not modified, the file is not touched.
    let original = text(&d);
    let mut r = Rows { edit: Some(("opacity".to_owned(), Edit::Float(0.5))), ..Default::default() };
    d.inspect(pieces[1], &mut r);
    assert_eq!(d.history().size(), 0);
    assert_eq!(text(&d), original);
    assert_eq!(d.tile().piece_props(b, 1).map(|p| p.opacity), Some(0.5));
    assert!(d.tile().piece_props(b, 0).is_none(), "the other piece keeps its defaults");

    // The building's destruction level goes up to its number of levels - 1 (the highest destructNN of its piece files).
    inspect(&mut d, b, Some(("destruction_level", Edit::Int(5))));
    assert_eq!(d.tile().tscene().doc().get(b, "destruction_level").as_deref(), Some("1"));

    // The properties of a building are handed on to its pieces (TEd loops over them), also by undo and redo.
    inspect(&mut d, b, Some(("opacity", Edit::Float(0.25))));
    assert_eq!(d.tile().piece_props(b, 0).map(|p| p.opacity), Some(0.25));
    assert_eq!(d.tile().piece_props(b, 1).map(|p| p.opacity), Some(0.25));
    d.history_mut().undo();
    assert_eq!(d.tile().piece_props(b, 0).map(|p| p.opacity), Some(1.0));
    d.history_mut().redo();
    assert_eq!(d.tile().piece_props(b, 1).map(|p| p.opacity), Some(0.25));
}

#[test]
fn a_building_of_another_ones_model_has_its_destruction_levels() {
    let (_dir, mut d) = open_with_house();
    let models = [("tower".to_owned(), "House".to_owned())].into_iter().collect();
    d.set_pack_models(std::sync::Arc::new(models));
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    assert!(d.set_attribute(b, "key", "tower"));
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.republish(&mut scene, layer, &wce_editor_core::command::Dirty::default());
    let shown = d.tile().model_of(b).filter(|m| m.ok).map(|m| (m.pieces.len(), m.levels));
    assert_eq!(shown, Some((2, 2)), "house's pieces, and its levels");
    inspect(&mut d, b, Some(("destruction_level", Edit::Int(5))));
    assert_eq!(d.tile().tscene().doc().get(b, "destruction_level").as_deref(), Some("1"));
}

#[test]
fn a_group_keeps_its_items_in_the_world_and_ungroups_into_a_layer() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let (b, p) = (d.tile().tscene().find_all("BUILDING_INSTANCE")[0], d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    let before = [d.tile().world_position(b), d.tile().world_position(p)];

    // Grouped into the scene graph (no working layer): a UserInstanceGroup at their centre, holding both, which stay where they were.
    let g = d.group_instances(&[b, p], graph, "").unwrap();
    let sc = d.tile().tscene();
    assert_eq!(sc.type_of(g), "UserInstanceGroup");
    assert_eq!(d.tile().tscene().children(graph).last().copied(), Some(g));
    let kids = sc.children(g);
    assert_eq!(kids.iter().map(|&k| sc.type_of(k)).collect::<Vec<_>>(), ["BUILDING_INSTANCE", "AI_HINT_POLYGON_INSTANCE"]);
    let near = |a: Float3, b: Float3| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3;
    assert!(near(d.tile().world_position(kids[0]), before[0]) && near(d.tile().world_position(kids[1]), before[1]));
    let gp = d.tile().world_position(g);
    // Across: the centre of its items. Its height is their files' (a landscape item is shown on the terrain whatever its file's y).
    let centre = (before[0] + before[1]) * 0.5;
    assert!((gp.x - centre.x).abs() < 1e-3 && (gp.z - centre.z).abs() < 1e-3, "the group sits at the centre of its items: {gp:?}");

    // Ungrouped into the layer: the items are its last children, in the same places; the group is gone.
    let layer_now = d.tile().tscene().find_all("LayerInstance")[0];
    assert_eq!(layer_now, layer);
    let freed = d.ungroup(&[g], layer).unwrap();
    let sc = d.tile().tscene();
    assert!(sc.find_all("UserInstanceGroup").is_empty());
    assert_eq!(freed.len(), 2);
    assert!(freed.iter().all(|&f| sc.doc().elements()[f].parent.and_then(|w| sc.doc().elements()[w].parent) == Some(layer)));
    assert!(near(d.tile().world_position(freed[0]), before[0]) && near(d.tile().world_position(freed[1]), before[1]));

    // Each is one undo entry.
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn a_group_saved_as_a_prefab_has_its_origin_on_the_ground_under_what_it_holds() {
    // The building's file y is 2, the hint's 0 and its anchor away from its points: Group's origin, their average, is neither on the ground
    // nor in the middle of them (a prefab placed by it floated and landed away from the mouse).
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (b, p) = (d.tile().tscene().find_all("BUILDING_INSTANCE")[0], d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    let g = d.group_instances(&[b, p], graph, "").unwrap();
    let kids = d.tile().tscene().children(g);
    let worlds = kids.iter().map(|&k| wce_tile::world_transform::world_transform(d.tile().tscene(), k).position).collect::<Vec<_>>();
    let points = d.tile().polygon_world_points(kids[1]);

    assert!(d.ground_group_origin(g).unwrap());
    let t = d.tile();
    let mut xs = points.iter().map(|q| q.x).chain([t.world_position(kids[0]).x]).collect::<Vec<_>>();
    let mut zs = points.iter().map(|q| q.z).chain([t.world_position(kids[0]).z]).collect::<Vec<_>>();
    xs.sort_by(f32::total_cmp);
    zs.sort_by(f32::total_cmp);
    let (cx, cz) = ((xs[0] + xs[xs.len() - 1]) * 0.5, (zs[0] + zs[zs.len() - 1]) * 0.5);
    let gp = t.world_position(g);
    assert!((gp.x - cx).abs() < 1e-3 && (gp.z - cz).abs() < 1e-3, "in the middle of what it holds: {gp:?} vs {cx} {cz}");
    assert!((gp.y - t.terrain_height(cx, cz)).abs() < 1e-3, "on the ground: {gp:?}, ground {}", t.terrain_height(cx, cz));

    // Nothing in it moved.
    for (k, w) in kids.iter().zip(&worlds) {
        let now = wce_tile::world_transform::world_transform(t.tscene(), *k).position;
        assert!((now - *w).to_array().iter().all(|c| c.abs() < 1e-6), "{k} moved: {w:?} -> {now:?}");
    }

    // Already there: nothing to do. One undo entry.
    assert!(!d.ground_group_origin(g).unwrap());
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn duplicating_several_items_copies_each_in_place_after_it() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let (b, p) = (d.tile().tscene().find_all("BUILDING_INSTANCE")[0], d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    let texts = [b, p].map(|e| d.tile().tscene().element_text(e));
    let _ = d.take_selection_hint();
    let copies = d.duplicate_all(&[p, b], None).unwrap();

    // Each copy is its original's text, right after it; the originals are where they were; the copies are selected.
    let sc = d.tile().tscene();
    let (b2, p2) = (sc.find_all("BUILDING_INSTANCE"), sc.find_all("AI_HINT_POLYGON_INSTANCE"));
    assert_eq!((b2.len(), p2.len()), (2, 2));
    assert_eq!(copies, vec![b2[1], p2[1]]);
    assert_eq!([sc.element_text(b2[0]), sc.element_text(p2[0])], texts);
    assert_eq!([sc.element_text(b2[1]), sc.element_text(p2[1])], texts);
    assert_eq!(d.take_selection_hint(), Some(copies.iter().map(|&c| item_of(c)).collect()));

    // One undo entry.
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn duplicates_go_into_the_working_layer_where_their_originals_are() {
    // Both are in the Buildings layer; the working layer is the root: the copies go there, each where its original is in the world.
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (b, p) = (d.tile().tscene().find_all("BUILDING_INSTANCE")[0], d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    let world = |d: &TileDocument, e: usize| wce_tile::world_transform::world_transform(d.tile().tscene(), e);
    let (wb, wp) = (world(&d, b), world(&d, p));
    let points = d.tile().polygon_world_points(p);
    let copies = d.duplicate_all(&[b, p], Some(graph)).unwrap();

    let sc = d.tile().tscene();
    let graph = sc.scene_graph().unwrap();
    assert!(copies.iter().all(|&c| sc.children(graph).contains(&c)), "the copies are the root's: {copies:?}");
    assert_eq!(copies.iter().map(|&c| sc.type_of(c)).collect::<Vec<_>>(), ["BUILDING_INSTANCE", "AI_HINT_POLYGON_INSTANCE"]);
    let close = |a: wce_foundation::math::Double3, b: wce_foundation::math::Double3| (a - b).to_array().iter().all(|c| c.abs() < 1e-6);
    assert!(close(world(&d, copies[0]).position, wb.position) && close(world(&d, copies[1]).position, wp.position));
    let now = d.tile().polygon_world_points(copies[1]);
    assert!(now.iter().zip(&points).all(|(a, b)| (a.x - b.x).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4), "its points stay: {now:?}");

    // The originals stay in their layer; one undo entry.
    let layer = sc.find_all("LayerInstance")[0];
    assert_eq!(sc.find_all("BUILDING_INSTANCE").iter().filter(|&&e| sc.is_descendant(e, layer)).count(), 1);
    d.history_mut().undo();
    assert_eq!(text(&d), original);
}

#[test]
fn duplicates_go_into_a_new_empty_working_layer() {
    // A new layer is written empty (`<LayerInstance .../>`): the copies' move opens it, as an insert does.
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let layer = d.add_layer(Some(graph), "New").unwrap();
    let before = text(&d);
    let (b, p) = (d.tile().tscene().find_all("BUILDING_INSTANCE")[0], d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    let world = |d: &TileDocument, e: usize| wce_tile::world_transform::world_transform(d.tile().tscene(), e).position;
    let (wb, wp) = (world(&d, b), world(&d, p));
    let copies = d.duplicate_all(&[b, p], Some(layer)).unwrap();

    let sc = d.tile().tscene();
    let layer = sc.find_all("LayerInstance").into_iter().find(|&l| sc.name(l) == "New").unwrap();
    assert_eq!(sc.children(layer), copies, "both copies are the new layer's, in order");
    assert_eq!(copies.iter().map(|&c| sc.type_of(c)).collect::<Vec<_>>(), ["BUILDING_INSTANCE", "AI_HINT_POLYGON_INSTANCE"]);
    let close = |a: wce_foundation::math::Double3, b: wce_foundation::math::Double3| (a - b).to_array().iter().all(|c| c.abs() < 1e-6);
    assert!(close(world(&d, copies[0]), wb) && close(world(&d, copies[1]), wp));
    d.history_mut().undo();
    assert_eq!(text(&d), before);
}

#[test]
fn several_groups_ungroup_at_once() {
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g1 = d.group_instances(&[b], graph, "one").unwrap();
    let p = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    let g2 = d.group_instances(&[p], graph, "two").unwrap();
    let g1 = d.tile().tscene().find_all("UserInstanceGroup").into_iter().find(|&g| d.tile().tscene().name(g) == "one").unwrap_or(g1);
    let freed = d.ungroup(&[g1, g2], graph).unwrap();
    let sc = d.tile().tscene();
    assert!(sc.find_all("UserInstanceGroup").is_empty());
    let mut types = freed.iter().map(|&f| sc.type_of(f).to_owned()).collect::<Vec<_>>();
    types.sort();
    assert_eq!(types, ["AI_HINT_POLYGON_INSTANCE", "BUILDING_INSTANCE"], "the freed indices point at the moved items");
}

#[test]
fn prefab_copies_are_placed_and_updated_together() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();

    // Only references are copies: a group just named after the prefab is not one.
    assert!(d.prefab_copies("rocks").is_empty());
    assert!(d.make_prefab_reference(g, "rocks"));
    let group_text = d.element_text(g);
    let children = d.children_text(g);
    assert!(group_text.starts_with(b"<UserInstanceGroup ") && children.starts_with(b"<BUILDING_INSTANCE "));

    // A second copy, placed elsewhere: same contents, its own place.
    let c = d.place_prefab("rocks", &group_text, graph, Float3::new(20.0, 0.0, 20.0)).unwrap();
    assert_eq!(d.prefab_copies("ROCKS").len(), 2);
    assert_eq!(d.children_text(c), children);
    let p = d.tile().world_position(c);
    assert!((p.x - 20.0).abs() < 1e-3 && (p.z - 20.0).abs() < 1e-3);

    // New contents for every copy, one entry; copies that already have them do not change.
    let new_children = String::from_utf8(children.clone()).unwrap().replace("key=\"house\"", "key=\"tower\"").into_bytes();
    let copies = d.prefab_copies("rocks");
    assert_eq!(d.set_groups_children(&copies, &new_children, "Update rocks").unwrap(), 2);
    assert!(d.prefab_copies("rocks").iter().all(|&g| d.children_text(g) == new_children));
    let copies = d.prefab_copies("rocks");
    assert_eq!(d.set_groups_children(&copies, &new_children, "Update rocks").unwrap(), 0);

    for _ in 0..5 {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

#[test]
fn every_kind_is_created_with_its_parts() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let at = Create::Point(Float3::new(10.0, 0.0, 10.0));
    let drawn = Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(20.0, 0.0, 0.0), Float3::new(20.0, 0.0, 20.0)]);
    let cases: [(&str, &Create, &str, &[&str]); 12] = [
        ("POINT_LIGHT_INSTANCE", &at, "", &[]),
        ("ProjectedDecalInstance", &at, "rigidmodels/decals/x.rigid_model_v2", &[]),
        ("VFXInstance", &at, "enviro_vfx_smoke", &[]),
        ("CivilianShelter", &at, "", &[]),
        ("CaptureLocationInstance", &at, "", &["CaptureLocationPolygonInstance"]),
        ("SiegeAINodeInstance", &at, "", &["SIEGE_AI_POLYGON_INSTANCE", "SIEGE_AI_POLYGON_INSTANCE"]),
        ("DeploymentZonePolygonInstanceGroup", &at, "", &["DEPLOYMENT_ZONE_POLYGON_INSTANCE"]),
        ("ZONE_POLYGON_INSTANCE", &drawn, "", &[]),
        ("LiteBuildingZone", &drawn, "", &[]),
        ("AISeparatorInstance", &drawn, "", &[]),
        ("SiegeAIEdgeInstance", &drawn, "", &["SIEGE_AI_POLYGON_INSTANCE", "SIEGE_AI_POLYGON_INSTANCE", "SIEGE_AI_POLYGON_INSTANCE"]),
        ("DEPLOYMENT_ZONE_POLYGON_INSTANCE", &drawn, "", &[]),
    ];

    for (kind, shape, key, parts) in cases {
        let e = d.create(kind, graph, shape, key).unwrap_or_else(|err| panic!("{kind}: {err}"));
        let sc = d.tile().tscene();
        let made = if kind == "DEPLOYMENT_ZONE_POLYGON_INSTANCE" { sc.children(e)[0] } else { e };
        assert_eq!(sc.type_of(made), kind, "a drawn deployment polygon outside a group comes in a new group");
        assert_eq!(sc.children(made).iter().map(|&c| sc.type_of(c)).collect::<Vec<_>>(), parts, "{kind}");
        if !key.is_empty() {
            let attr = if kind == "VFXInstance" { "vfx" } else { "key" };
            assert_eq!(sc.doc().get(made, attr).as_deref(), Some(key));
        }

        if kind == "DeploymentZonePolygonInstanceGroup" {
            assert_eq!(
                sc.doc().get(made, "deployment_category").as_deref(),
                Some("DAC_DEFAULT"),
                "a new zone is Default, not TEd's Ambush"
            );
        }

        if let Create::Point(p) = shape {
            let w = d.tile().world_position(made);
            assert!((w.x - p.x).abs() < 1e-3 && (w.z - p.z).abs() < 1e-3, "{kind} at {w:?}");
        }
    }

    // The file reads back, and every addition undoes.
    assert!(wce_tile::ted_scene::TedScene::parse(text(&d)).is_ok());
    for _ in 0..12 {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

#[test]
fn a_drawn_ai_hint_is_closed() {
    // The kit's default for an AI hint is open (polygon_closed 0); drawn as a closed shape it is one, and a no-go region (default 1)
    // is written as before.
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let square =
        Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(8.0, 0.0, 0.0), Float3::new(8.0, 0.0, 8.0), Float3::new(0.0, 0.0, 8.0)]);
    let hint = d.create("AI_HINT_POLYGON_INSTANCE", graph, &square, "").unwrap();
    assert_eq!(d.tile().tscene().get(hint, "polygon_closed").as_deref(), Some("1"));
    let nogo = d.create("NOGO_REGION_POLYGON_INSTANCE", graph, &square, "").unwrap();
    assert_eq!(d.tile().tscene().get(nogo, "polygon_closed").as_deref(), Some("1"));
}

#[test]
fn an_ai_hint_is_a_line_or_an_area_by_its_type() {
    // CA's tiles: fort approaches, deployment lines, ambush lines are open lines; the fort perimeter, forests, hills, bridge crossings and
    // assault areas closed. Drawn or retyped, a hint follows its type, and one undo takes a retype back whole.
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let closed = |d: &TileDocument, e: usize| d.tile().tscene().get(e, "polygon_closed");
    let typed = |t: &str| BTreeMap::from([("hint_type".to_owned(), t.to_owned())]);
    let line = Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(20.0, 0.0, 0.0)]);
    let ring =
        Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(8.0, 0.0, 0.0), Float3::new(8.0, 0.0, 8.0), Float3::new(0.0, 0.0, 8.0)]);

    let approach = d.create_with("AI_HINT_POLYGON_INSTANCE", graph, &line, "", &typed("AIH_FORT_APPROACH")).unwrap();
    assert_eq!(closed(&d, approach).as_deref(), Some("0"));
    let perimeter = d.create_with("AI_HINT_POLYGON_INSTANCE", graph, &ring, "", &typed("AIH_FORT_PERIMETER")).unwrap();
    assert_eq!(closed(&d, perimeter).as_deref(), Some("1"));

    let prop = *wce_tile::properties::schema("AI_HINT_POLYGON_INSTANCE").unwrap().iter().find(|p| p.attr == "hint_type").unwrap();
    assert!(d.set_property(perimeter, &prop, "AIH_DEFAULT_DEPLOYMENT_LINE", 0));
    assert_eq!(closed(&d, perimeter).as_deref(), Some("0"));
    d.history_mut().undo();
    assert_eq!(closed(&d, perimeter).as_deref(), Some("1"));
    assert_eq!(d.tile().tscene().get(perimeter, "hint_type").as_deref(), Some("AIH_FORT_PERIMETER"));

    assert!(d.set_property_each(&[approach], &prop, &["AIH_DEFENSIVE_HILL".to_owned()], 0));
    assert_eq!(closed(&d, approach).as_deref(), Some("1"));
}

#[test]
fn shapes_go_only_into_their_holders() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let at = Create::Point(Float3::new(10.0, 0.0, 10.0));
    let square =
        Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(8.0, 0.0, 0.0), Float3::new(8.0, 0.0, 8.0), Float3::new(0.0, 0.0, 8.0)]);
    let names = |d: &TileDocument, h: usize| {
        let sc = d.tile().tscene();
        sc.children(h).into_iter().map(|c| sc.name(c)).collect::<Vec<_>>()
    };

    // TEd's shapes, by name, in TEd's order.
    let node = d.create("SiegeAINodeInstance", graph, &at, "").unwrap();
    assert_eq!(names(&d, node), ["Bounding Box", "Boundary"]);
    let line = Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(30.0, 0.0, 0.0)]);
    let edge = d.create("SiegeAIEdgeInstance", graph, &line, "").unwrap();
    assert_eq!(names(&d, edge), ["Street", "Street boundary", "Street boundary"]);

    // A shape alone goes nowhere but into a holder.
    assert!(d.create("SIEGE_AI_POLYGON_INSTANCE", graph, &square, "").is_err());
    assert!(d.create("CaptureLocationPolygonInstance", graph, &square, "").is_err());

    // Drawn into a node: the role asked for replaces the one it has, in its place; a Bounding Box is a rectangle.
    let node = d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    let boundary = BTreeMap::from([("name".to_owned(), "Boundary".to_owned())]);
    let tri = Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(9.0, 0.0, 0.0), Float3::new(4.0, 0.0, 7.0)]);
    let _ = d.take_selection_hint();
    let b = d.create_with("SIEGE_AI_POLYGON_INSTANCE", node, &tri, "", &boundary).unwrap();
    assert_eq!(d.take_selection_hint(), Some(vec![item_of(node)]), "a drawn shape leaves its node selected");
    let node = d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    assert_eq!(names(&d, node), ["Bounding Box", "Boundary"]);
    assert_eq!(d.tile().tscene().children(node)[1], b);
    let bbox = BTreeMap::from([("name".to_owned(), "Bounding Box".to_owned())]);
    let bb = d.create_with("SIEGE_AI_POLYGON_INSTANCE", node, &tri, "", &bbox).unwrap();
    let node = d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    assert_eq!(names(&d, node), ["Bounding Box", "Boundary"]);
    assert_eq!(d.tile().tscene().polygon_points(bb).len(), 4, "the box around the drawn points");

    // A street edge has two boundaries at most.
    let edge = d.tile().tscene().find_all("SiegeAIEdgeInstance")[0];
    let side = BTreeMap::from([("name".to_owned(), "Street boundary".to_owned())]);
    assert!(d.create_with("SIEGE_AI_POLYGON_INSTANCE", edge, &line, "", &side).unwrap_err().contains("delete one first"));

    // Holders hold nothing else, and their shapes stay in them.
    let layer = d.add_layer(Some(graph), "L").unwrap();
    let node = d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    assert!(d.create("POINT_LIGHT_INSTANCE", node, &at, "").is_err());
    let shape = d.tile().tscene().children(node)[0];
    assert!(d.move_items(&[shape], layer, None).is_err());
    assert!(d.group_items(&[shape], "G").is_err());

    // A shape moves from a holder to another of its kind.
    let other = d.create("SiegeAINodeInstance", graph, &at, "").unwrap();
    let node = d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    let shape = d.tile().tscene().children(node)[0];
    d.move_items(&[shape], other, None).unwrap();
    let nodes = d.tile().tscene().find_all("SiegeAINodeInstance");
    assert_eq!((names(&d, nodes[0]).len(), names(&d, nodes[1]).len()), (1, 3));

    // A deployment polygon outside a zone (scripts): a new zone around it, the polygon with the values asked for it.
    let poly = BTreeMap::from([("deployment_polygon_type".to_owned(), "DZPT_SUBSTRACTIVE".to_owned())]);
    let g = d.create_with("DEPLOYMENT_ZONE_POLYGON_INSTANCE", graph, &square, "", &poly).unwrap();
    let sc = d.tile().tscene();
    assert_eq!(sc.type_of(g), "DeploymentZonePolygonInstanceGroup");
    assert_eq!(sc.doc().get(sc.children(g)[0], "deployment_polygon_type").as_deref(), Some("DZPT_SUBSTRACTIVE"));

    while d.history_mut().undo() {}
    assert_eq!(text(&d), original);
}

#[test]
fn a_bounding_box_is_a_rectangle_and_a_boundary_fits_the_ground() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (ex, ez) = (d.tile().extent_x() as f32, d.tile().extent_z() as f32);
    let (cx, cz) = (ex / 2.0, ez / 2.0);
    d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(cx, 0.0, cz)), "").unwrap();
    let find = |d: &TileDocument| d.tile().tscene().find_all("SiegeAINodeInstance")[0];
    let shape = |d: &TileDocument, name: &str| {
        let sc = d.tile().tscene();
        sc.children(find(d)).into_iter().find(|&c| sc.name(c) == name).unwrap()
    };

    // Its first side, then a point at its depth (turned 30 degrees): a true rectangle, 12 x 6.
    let (s, c) = (0.5f32, 0.866f32);
    let at = |u: f32, v: f32| Float3::new(cx + u * c - v * s, 0.0, cz + u * s + v * c);
    let bbox = BTreeMap::from([("name".to_owned(), "Bounding Box".to_owned())]);
    for pts in [vec![at(-6.0, -3.0), at(6.0, -3.0), at(5.0, 3.0)], vec![at(-6.0, -3.0), at(6.0, -3.0), at(7.0, 3.0), at(-4.0, 2.0)]] {
        d.create_with("SIEGE_AI_POLYGON_INSTANCE", find(&d), &Create::Line(pts), "", &bbox).unwrap();
        let p = d.tile().polygon_world_points(shape(&d, "Bounding Box"));
        assert_eq!(p.len(), 4);
        let len = |a: Float3, b: Float3| ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt();
        assert!((len(p[0], p[1]) - 12.0).abs() < 0.05 && (len(p[1], p[2]) - 6.0).abs() < 0.05, "{p:?}");
        let dot = (p[1].x - p[0].x) * (p[2].x - p[1].x) + (p[1].z - p[0].z) * (p[2].z - p[1].z);
        assert!(dot.abs() < 0.05, "square corners: {p:?}");
        assert!((len(p[2], p[3]) - 12.0).abs() < 0.05);
    }

    // A no-go region 4 m east of the box: the Boundary stops at its edge (not grown onto it, as onto a building's face; within the
    // raster's 2 units), and reaches further the other ways. A range of 30 m: the generator's (no range) goes round this short region.
    let nogo = [(cx + 10.0, cz - 30.0), (cx + 40.0, cz - 30.0), (cx + 40.0, cz + 30.0), (cx + 10.0, cz + 30.0)]
        .map(|(x, z)| Float3::new(x, 0.0, z));
    d.add_polygon(Some(graph), "NOGO_REGION_POLYGON_INSTANCE", "", &nogo).unwrap();
    let _ = d.take_selection_hint();
    let b = d.adjust_node_boundary(find(&d), Some(30.0)).unwrap();
    assert_eq!(d.take_selection_hint(), Some(vec![item_of(find(&d))]), "the node stays selected, not its new Boundary");
    let sc = d.tile().tscene();
    assert_eq!(
        sc.children(find(&d)).into_iter().map(|c| sc.name(c)).collect::<Vec<_>>(),
        ["Bounding Box", "Boundary"],
        "replaced in place"
    );
    assert_eq!(shape(&d, "Boundary"), b);
    let p = d.tile().polygon_world_points(b);
    let u = d.tile().unit() as f32;
    let east = p.iter().map(|q| q.x).fold(f32::MIN, f32::max);
    let west = p.iter().map(|q| q.x).fold(f32::MAX, f32::min);
    assert!(east <= cx + 10.0 + 2.0 / u, "stops at the no-go region's edge: {east} (centre {cx}, {u} units a metre)");
    assert!(west < cx - 10.0, "reaches out where the ground is free: {west}");

    // Another node 40 m west, its Boundary 24 m square (cx - 52 to cx - 28): even a wide range keeps out of it and does not go round it.
    d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(cx - 40.0, 0.0, cz)), "").unwrap();
    let b = d.adjust_node_boundary(find(&d), Some(60.0)).unwrap();
    let p = d.tile().polygon_world_points(b);
    let m = 2.0 / u;
    let inside = |q: &Float3| q.x > cx - 52.0 + m && q.x < cx - 28.0 - m && q.z > cz - 12.0 + m && q.z < cz + 12.0 - m;
    assert!(!p.iter().any(inside), "a point inside the other node's Boundary: {p:?}");
    let mid = Float3::new(cx - 40.0, 0.0, cz);
    // Where its outline crosses the line through both centres.
    let xs = (0..p.len())
        .filter_map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            ((a.z > cz) != (b.z > cz)).then(|| a.x + (cz - a.z) / (b.z - a.z) * (b.x - a.x))
        })
        .collect::<Vec<_>>();
    assert!(xs.iter().all(|&x| x >= cx - 28.0 - m), "level with it, it is east of it: {xs:?} ({mid:?})");
    let holds = |o: Float3| {
        let mut inside = false;
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if (a.z > o.z) != (b.z > o.z) && o.x < a.x + (o.z - a.z) / (b.z - a.z) * (b.x - a.x) {
                inside = !inside;
            }
        }

        inside
    };
    assert!(!holds(mid) && !holds(Float3::new(cx - 51.0, 0.0, cz)), "not round it: it holds none of it");
    assert!(xs.iter().any(|&x| x <= cx - 28.0 + 2.0 * m), "up to it (they touch): {xs:?}");

    // A range: no farther from the centre than it (or the Bounding Box's corners, 7.2 m here), the growth onto faces, and a point that
    // ends within 3.5 units of the no-go region laid on its edge.
    let b = d.adjust_node_boundary(find(&d), Some(8.0)).unwrap();
    let far = d.tile().polygon_world_points(b).iter().map(|q| (q.x - cx).hypot(q.z - cz)).fold(0.0, f32::max);
    assert!(far <= 8.0 + (5.0 + 3.5) / u && far > 6.0, "within the range: {far}");

    while d.history_mut().undo() {}
    assert_eq!(text(&d), original);
}

#[test]
fn a_street_fits_its_boundaries_between_its_nodes() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (cx, cz) = (d.tile().extent_x() as f32 / 2.0, d.tile().extent_z() as f32 / 2.0);
    let u = d.tile().unit() as f32;
    for x in [cx - 30.0, cx + 30.0] {
        d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(x, 0.0, cz)), "").unwrap();
    }

    // No-go strips 8 m to either side of the corridor between the nodes' Boundaries (12 m from their centres).
    for z in [cz + 8.0, cz - 8.0] {
        let far = if z > cz { z + 10.0 } else { z - 10.0 };
        let strip = [(cx - 18.0, z), (cx + 18.0, z), (cx + 18.0, far), (cx - 18.0, far)].map(|(x, z)| Float3::new(x, 0.0, z));
        d.add_polygon(Some(graph), "NOGO_REGION_POLYGON_INSTANCE", "", &strip).unwrap();
    }

    let line = Create::Line(vec![Float3::new(cx - 30.0, 0.0, cz), Float3::new(cx + 30.0, 0.0, cz)]);
    d.create("SiegeAIEdgeInstance", graph, &line, "").unwrap();
    let edge = d.tile().tscene().find_all("SiegeAIEdgeInstance")[0];
    assert!(d.street_nodes(edge).is_some(), "its ends are in the two nodes' rectangles");

    let _ = d.take_selection_hint();
    d.fit_street_sides(edge).unwrap();
    assert_eq!(d.take_selection_hint(), Some(vec![item_of(edge)]), "the edge stays selected");
    let sc = d.tile().tscene();
    let names = sc.children(edge).into_iter().map(|c| sc.name(c)).collect::<Vec<_>>();
    assert_eq!(names, ["Street", "Street boundary", "Street boundary"]);
    let sides = sc.children(edge)[1..].iter().map(|&c| d.tile().polygon_world_points(c)).collect::<Vec<_>>();
    for side in &sides {
        // Between the nodes' Boundaries, at the strips' faces; the ends inside the Boundaries.
        let mid = side.iter().filter(|p| (p.x - cx).abs() < 18.0).collect::<Vec<_>>();
        assert!(!mid.is_empty(), "{side:?}");
        assert!(mid.iter().all(|p| ((p.z - cz).abs() - 8.0).abs() < 2.5 / u + 0.5), "at the faces: {mid:?}");
        let (first, last) = (side[0], side[side.len() - 1]);
        assert!((first.x - (cx - 30.0)).abs() < 12.0 && (last.x - (cx + 30.0)).abs() < 12.0, "ends in the nodes: {first:?} {last:?}");

        // Each end joins the Boundary where the side reaches it (out at the side, not turned in to the line: no wedge left between).
        assert!((first.z - cz).abs() > 5.0 && (last.z - cz).abs() > 5.0, "sealed at the side: {first:?} {last:?}");
    }

    assert!((sides[0][sides[0].len() / 2].z - cz) * (sides[1][sides[1].len() / 2].z - cz) < 0.0, "one to each side");

    // An area connection has none.
    d.set_attribute(edge, "type", "SAET_AREA_CONNECTION");
    assert!(d.fit_street_sides(edge).is_err());

    while d.history_mut().undo() {}
    assert_eq!(text(&d), original);
}

#[test]
fn a_click_picks_a_holders_shapes() {
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (cx, cz) = (d.tile().extent_x() as f32 / 2.0, d.tile().extent_z() as f32 / 2.0);
    d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(cx, 0.0, cz)), "").unwrap();
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    let sc = d.tile().tscene();
    let node = sc.find_all("SiegeAINodeInstance")[0];
    let (bbox, boundary) = (sc.children(node)[0], sc.children(node)[1]);
    let at = |x: f32, z: f32| Float3::new(cx + x, 0.0, cz + z);

    // Near an outline: that shape (the Bounding Box is 20 m square, the Boundary 24 m); inside both, away from them: the smaller.
    assert_eq!(d.tile().pick_polygon(at(11.8, 0.0), 0.5), Some(boundary));
    assert_eq!(d.tile().pick_polygon(at(10.2, 3.0), 0.5), Some(bbox));
    assert_eq!(d.tile().pick_polygon(at(2.0, 3.0), 0.5), Some(bbox));
    assert_eq!(d.tile().pick_polygon(at(11.0, 0.0), 0.5), Some(boundary));
    assert_eq!(d.tile().pick_polygon(at(30.0, 0.0), 0.5), None);
}

#[test]
fn a_capture_boundary_takes_preset_shapes() {
    use wce_tile_editor::tile_document::{BoundaryKind, BoundaryShape};

    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (cx, cz) = (d.tile().extent_x() as f32 / 2.0, d.tile().extent_z() as f32 / 2.0);
    let loc = d.create("CaptureLocationInstance", graph, &Create::Point(Float3::new(cx, 0.0, cz)), "").unwrap();
    let b = d.capture_boundary(loc).unwrap();

    // TEd's 20 m circle reads back as one.
    let s = d.boundary_shape(b).unwrap();
    assert_eq!(s.kind, BoundaryKind::Circle);
    assert!((s.size - 20.0).abs() < 0.01 && (s.centre.x - cx).abs() < 0.01, "{s:?}");

    let near = |a: f32, b: f32, tol: f32| (a - b).abs() < tol;
    let cases = [
        (BoundaryKind::Semicircle, 15.0, 90.0, 21, Some("PS_SEMICIRCLE")),
        (BoundaryKind::Square, 10.0, 30.0, 4, Some("PS_RECTANGLE")),
        (BoundaryKind::Circle, 12.0, 0.0, 20, Some("PS_CIRCLE")),
    ];
    for (kind, size, turn, points, ted) in cases {
        let b = d.capture_boundary(loc).unwrap();
        let _ = d.take_selection_hint();
        let new = d.set_boundary_shape(b, BoundaryShape { kind, centre: Float3::new(cx, 0.0, cz), size, turn }, Some(loc)).unwrap();
        assert_eq!(d.take_selection_hint(), Some(vec![item_of(loc)]), "the capture location stays selected");
        assert_eq!(d.capture_boundary(loc), Some(new), "in the old one's place");
        let sc = d.tile().tscene();
        assert_eq!(sc.doc().get(new, "polygon_shape").as_deref(), ted);
        assert_eq!(sc.name(new), "Boundary", "its own attributes kept");
        assert_eq!(d.tile().polygon_world_points(new).len(), points);
        let back = d.boundary_shape(new).unwrap();
        assert_eq!(back.kind, kind);
        assert!(near(back.size, size, 0.01), "{back:?}");
        if kind.turns() {
            assert!(near(back.turn, turn, 0.05), "{back:?}");
        }
    }

    // A semicircle turned 90: its round side towards +x.
    let b = d.capture_boundary(loc).unwrap();
    let semi = d
        .set_boundary_shape(
            b,
            BoundaryShape { kind: BoundaryKind::Semicircle, centre: Float3::new(cx, 0.0, cz), size: 10.0, turn: 90.0 },
            None,
        )
        .unwrap();
    let pts = d.tile().polygon_world_points(semi);
    assert!(pts.iter().all(|p| p.x >= cx - 0.01) && near(pts[10].x, cx + 10.0, 0.01), "{pts:?}");

    // A polygon keeps its points, freely edited.
    let poly = d
        .set_boundary_shape(semi, BoundaryShape { kind: BoundaryKind::Polygon, centre: Float3::default(), size: 0.0, turn: 0.0 }, None)
        .unwrap();
    assert_eq!(d.tile().tscene().doc().get(poly, "polygon_shape").as_deref(), Some("PS_POLYGON"));
    assert_eq!(d.tile().polygon_world_points(poly).len(), 21);

    while d.history_mut().undo() {}
    assert_eq!(text(&d), original);
}

#[test]
fn a_new_capture_location_takes_its_boundary_preset() {
    use wce_tile_editor::tile_document::{BoundaryKind, Draft};

    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (cx, cz) = (d.tile().extent_x() as f32 / 2.0, d.tile().extent_z() as f32 / 2.0);
    let mut draft = Draft::new("CaptureLocationInstance", "");
    for (k, v) in [("wce_boundary_shape", "Semicircle"), ("wce_boundary_size", "10"), ("wce_boundary_turn", "90")] {
        draft.attrs.insert(k.to_owned(), v.to_owned());
    }

    let text = d.draft_text(&draft).unwrap();
    assert!(!String::from_utf8_lossy(&text).contains("wce_boundary"), "the preset is the draft's, not the element's");
    let loc = d.place_text("Add capture location", &text, graph, Float3::new(cx, 0.0, cz), None, true).unwrap();
    let b = d.capture_boundary(loc).unwrap();
    let s = d.boundary_shape(b).unwrap();
    assert_eq!(s.kind, BoundaryKind::Semicircle);
    assert!((s.size - 10.0).abs() < 0.01 && (s.turn - 90.0).abs() < 0.05, "{s:?}");

    // Without a preset: TEd's 20 m circle, as before.
    let plain = d.draft_text(&Draft::new("CaptureLocationInstance", "")).unwrap();
    let loc = d.place_text("Add capture location", &plain, graph, Float3::new(cx + 50.0, 0.0, cz), None, true).unwrap();
    let s = d.boundary_shape(d.capture_boundary(loc).unwrap()).unwrap();
    assert!(s.kind == BoundaryKind::Circle && (s.size - 20.0).abs() < 0.01, "{s:?}");
}

#[test]
fn a_spline_is_drawn_and_edited_with_its_handles() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let drawn = Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(0.0, 0.0, 30.0), Float3::new(30.0, 0.0, 30.0)]);
    let r = d.create("SplineRiverInstance", graph, &drawn, "").unwrap();
    let pts = |d: &TileDocument| wce_tile::splines::read(d.tile().tscene(), r);
    let first = pts(&d);
    assert_eq!(first.len(), 3);
    assert_eq!(first[0].position, Double3::ZERO, "TEd's layout: the instance at the first point");
    assert_eq!((first[0].control_in, first[2].control_out), (Double3::ZERO, Double3::ZERO), "unused handles are 0,0,0");

    // A moved point takes its handles along; a moved handle mirrors the other.
    d.spline_point(r, "move", 1, Float3::new(5.0, 0.0, 30.0), 1).unwrap();
    d.spline_point(r, "move", 1, Float3::new(10.0, 0.0, 30.0), 1).unwrap();
    let moved = pts(&d);
    let shift = moved[1].position - first[1].position;
    assert!((moved[1].control_in - (first[1].control_in + shift)).max_abs_diff(Double3::ZERO) < 1e-3, "{moved:?}");
    d.spline_point(r, "out", 1, Float3::new(20.0, 0.0, 40.0), 0).unwrap();
    let h = pts(&d)[1];
    assert!((wce_tile::splines::mirror(h.position, h.control_out) - h.control_in).max_abs_diff(Double3::ZERO) < 1e-3, "{h:?}");
    assert!(d.spline_point(r, "in", 0, Float3::new(1.0, 0.0, 1.0), 0).is_err(), "the first point's controlIn is not used");

    // Growing at both ends and removing the ends keep the unused handles at 0,0,0.
    d.spline_point(r, "insert", 2, Float3::new(60.0, 0.0, 30.0), 0).unwrap();
    d.spline_point(r, "prepend", 0, Float3::new(0.0, 0.0, -30.0), 0).unwrap();
    let grown = pts(&d);
    assert_eq!(grown.len(), 5);
    assert_eq!((grown[0].control_in, grown[4].control_out), (Double3::ZERO, Double3::ZERO));
    assert!(grown[3].control_out != Double3::ZERO && grown[1].control_in != Double3::ZERO, "the old ends have both handles now");
    d.spline_point(r, "remove", 4, Float3::default(), 0).unwrap();
    d.spline_point(r, "remove", 0, Float3::default(), 0).unwrap();
    let cut = pts(&d);
    assert_eq!((cut.len(), cut[0].control_in, cut[2].control_out), (3, Double3::ZERO, Double3::ZERO));

    // Values of points, then a road; everything undoes.
    assert!(d.set_spline_value(r, &[0, 1, 2], "width", "40", 0));
    assert_eq!(d.tile().tscene().doc().get(d.tile().tscene().polygon_points(r)[2], "width").as_deref(), Some("40"));
    d.create("SEGMENTED_SPLINE_INSTANCE", graph, &drawn, "").unwrap();
    assert!(wce_tile::ted_scene::TedScene::parse(text(&d)).is_ok());
    while d.history_mut().can_undo() {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

#[test]
fn an_item_tilted_to_its_surface_keeps_its_heading() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    d.rotate(b, 30.0);
    let heading = |d: &TileDocument| {
        let f = wce_tile::world_transform::world_transform(d.tile().tscene(), b).rotation * Double3::new(0.0, 0.0, 1.0);
        f.x.atan2(f.z)
    };

    let before = heading(&d);
    let n = Double3::new(0.3, 1.0, -0.2);
    assert!(d.tilt_to_surface(b, n, 0));
    let w = wce_tile::world_transform::world_transform(d.tile().tscene(), b).rotation;
    let up = w * Double3::new(0.0, 1.0, 0.0);
    let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
    assert!((up - n * (1.0 / len)).max_abs_diff(Double3::ZERO) < 1e-6, "up {up:?}");
    assert!((heading(&d) - before).abs() < 0.05, "the heading is kept: {} vs {before}", heading(&d));
    while d.history_mut().can_undo() {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

#[test]
fn import_from_the_kit_puts_the_walls_back_in_place_of_their_pieces() {
    use wce_tile_editor::tile_document::WALL_SPLINE;

    // The project: a wall in the Buildings layer.
    let (_dir, mut project) = open();
    let layer = project.tile().find_layer("Buildings");
    let pts = [Float3::new(10.0, 0.0, 10.0), Float3::new(40.0, 0.0, 10.0), Float3::new(60.0, 0.0, 30.0)];
    project.add_polygon(layer, WALL_SPLINE, "barbarian_fort_straight", &pts).unwrap();
    let walls = project.wall_texts();
    assert_eq!(walls.len(), 1);
    assert_eq!(walls[0].0, "Buildings");

    // The kit's copy, as Save for Assembly Kit wrote it: no wall, its pieces in their own layer.
    let pieces = r#"                <LayerInstance flags=" OIF_VISIBLE|OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="WCE procedural walls" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)">
                    <children>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(10,0,10)" name="Wall: wce_x_0_00" surface_mode="MSM_LANDSCAPE" orientation="euler(0,0,0)" key="wce_x_0_00"/>
                    </children>
                </LayerInstance>
            </children>
        </SCENE_GRAPH>"#;
    let kit_text = TED.replacen("            </children>\n        </SCENE_GRAPH>", pieces, 1);
    let kit = tempfile::tempdir().unwrap();
    std::fs::write(kit.path().join("tile.ted"), &kit_text).unwrap();
    let mut d = checked(TileProject::open(kit.path()).unwrap(), None);
    let before = text(&d);

    assert_eq!(d.restore_walls(&walls).unwrap(), 1);
    let after = String::from_utf8(text(&d)).unwrap();
    assert!(!after.contains("WCE procedural walls") && !after.contains("wce_x_0_00"), "{after}");
    let sc = d.tile().tscene();
    let restored = sc.find_all(WALL_SPLINE);
    assert_eq!(restored.len(), 1);
    assert_eq!(sc.layer_path(restored[0]), "Buildings");
    assert_eq!(sc.polygon_points(restored[0]).len(), 3);

    // One undo entry.
    d.history_mut().undo();
    assert_eq!(text(&d), before);
}

#[test]
fn a_road_pieces_guides_show_on_the_prefab_stage_only() {
    use wce_scene::render_scene::RenderScene;
    use wce_tile::road_pieces::{base_guides, group_text};

    // A base piece placed in a tile, and the same piece as the Prefab tool's stage holds it.
    let piece = String::from_utf8(group_text("road_base_straight", &base_guides("straight"))).unwrap();
    let staged = piece.replacen("<UserInstanceGroup ", "<UserInstanceGroup wce_stage_root=\"true\" ", 1);
    let inside = format!("{piece}{staged}")
        .lines()
        .map(|l| {
            format!(
                "                        {l}
"
            )
        })
        .collect::<String>();
    let ted = TED.replacen(
        "                    </children>
                </LayerInstance>",
        &format!(
            "{inside}                    </children>
                </LayerInstance>"
        ),
        1,
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("tile.ted"), &ted).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let check = |d: &TileDocument| {
        let t = d.tile();
        let guides = t.tscene().find_all(wce_tile::new_instances::ROAD_GUIDE);
        assert_eq!(guides.len(), 14);
        let (tile, stage) = guides.split_at(7);
        assert!(tile.iter().all(|&g| !t.shown(g)) && stage.iter().all(|&g| t.shown(g)), "in a tile hidden, on the stage shown");
        assert!(t.is_polygon(guides[0]));
    };

    check(&d);
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    d.publish(&mut scene, layer);
    check(&d);
}

#[test]
fn a_wall_is_drawn_as_the_create_panel_draws_it() {
    use wce_tile_editor::tile_document::WALL_SPLINE;

    let (_dir, mut d) = open();
    let layer = d.tile().find_layer("Buildings").unwrap();
    let pts = vec![Float3::new(10.0, 0.0, 10.0), Float3::new(40.0, 0.0, 10.0), Float3::new(60.0, 0.0, 30.0)];
    let attrs = std::collections::BTreeMap::from([("wall_base".to_owned(), "roman_fort_straight".to_owned())]);
    let wall = d.create_with(WALL_SPLINE, layer, &Create::Line(pts), "", &attrs).unwrap();

    let t = d.tile();
    assert!(t.is_wall(wall) && t.is_polygon(wall) && t.is_instance(wall));
    assert_eq!(t.tscene().polygon_points(wall).len(), 3);
    assert_eq!(t.tscene().layer_path(wall), "Buildings");
    let get = |a: &str| t.tscene().doc().get(wall, a).unwrap_or_default();
    assert_eq!(
        (get("wall_base").as_str(), get("polygon_closed").as_str(), get("wall_tolerance").as_str()),
        ("roman_fort_straight", "0", "0.5")
    );

    // A new wall is a kit wall (*Procedural* off: docs/plans/kit_walls.md), which has no procedural layout; with *Procedural* on it has one.
    assert!(!wce_walls::scene::is_procedural(t.tscene(), wall) && t.wall_layout(wall).is_none(), "a kit wall");
    let pts = vec![Float3::new(10.0, 0.0, 50.0), Float3::new(40.0, 0.0, 50.0), Float3::new(60.0, 0.0, 70.0)];
    let attrs = std::collections::BTreeMap::from([
        ("wall_base".to_owned(), "roman_fort_straight".to_owned()),
        (wce_tile::new_instances::WALL_PROCEDURAL.to_owned(), "true".to_owned()),
    ]);
    let procedural = d.create_with(WALL_SPLINE, layer, &Create::Line(pts), "", &attrs).unwrap();
    assert!(d.tile().wall_layout(procedural).is_some(), "the procedural wall has a layout");
}

#[test]
fn a_reference_is_an_element_the_tile_keeps_and_no_export_sees() {
    use wce_tile_editor::tile_document::{REF_HUMAN, REF_SHIP, REF_UNIT};

    let (_dir, mut d) = open();
    let layer = d.tile().find_layer("Buildings").unwrap();
    let attrs = std::collections::BTreeMap::from([("unit".to_owned(), "att_rom_sagittarii".to_owned())]);
    let human = d.create_with(REF_HUMAN, layer, &Create::Point(Float3::new(10.0, 0.0, 10.0)), "", &attrs).unwrap();
    let unit = d.create(REF_UNIT, layer, &Create::Point(Float3::new(30.0, 0.0, 10.0)), "").unwrap();
    let ship = d.create(REF_SHIP, layer, &Create::Point(Float3::new(60.0, 0.0, -40.0)), "").unwrap();
    let again = d.create(REF_HUMAN, layer, &Create::Point(Float3::new(20.0, 0.0, 10.0)), "").unwrap();

    // As many as wanted, and each an instance like any other.
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    let t = d.tile();
    assert_eq!(t.tscene().find_all(REF_HUMAN).len(), 2);
    assert!(t.is_instance(human) && t.is_instance(unit) && t.is_instance(ship) && t.is_instance(again) && !t.is_polygon(unit));
    assert_eq!(t.tscene().doc().get(human, "unit").as_deref(), Some("att_rom_sagittarii"));
    assert_eq!(t.tscene().doc().get(unit, "surface_mode").as_deref(), Some("MSM_LANDSCAPE"));

    // A click finds a soldier of it, well away from the element.
    let (origin, down) = (Float3::new(35.0, 8.0, 5.0), wce_foundation::math::normalize(Float3::new(5.0, -7.0, 5.0)));
    assert_eq!(t.pick_instance(origin, down, false), None);
    t.set_ref_spots(vec![(unit, Float3::new(40.0, 1.0, 10.0), 0.8)]);
    assert_eq!(t.pick_instance(origin, down, false), Some(unit));

    // Saved in the tile; TEd's text and what is built from it have none.
    let wce = t.tscene().save();
    assert!(String::from_utf8_lossy(&wce).contains(REF_UNIT));
    let (ted, report) = wce_tile::project_files::to_ted(wce).unwrap();
    assert!(!String::from_utf8_lossy(&ted).contains("WceRef"));
    assert!(report.dropped.iter().any(|d| d.contains(REF_UNIT)) && report.dropped.iter().any(|d| d.contains(REF_SHIP)), "{report:?}");

    d.history_mut().undo();
    assert_eq!(d.tile().tscene().find_all(REF_HUMAN).len(), 1);
}

#[test]
fn a_sight_point_shades_what_it_sees_and_no_export_sees_it() {
    use wce_tile::new_instances::{SIGHT_POINT, SIGHT_RANGE};

    let (_dir, mut d) = open();
    let layer = d.tile().find_layer("Buildings").unwrap();
    let point = d.create(SIGHT_POINT, layer, &Create::Point(Float3::new(20.0, 0.0, 20.0)), "").unwrap();
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());

    // Its defaults: a man on foot looking for men on foot, 500 m around; in the scene's units (the game's metres over the unit, 2).
    let points = d.tile().sight_points();
    assert_eq!(points.len(), 1);
    let (elem, o) = (points[0].elem, points[0].observer);
    let u = d.tile().unit() as f32;
    assert_eq!(u, 2.0);
    assert!(
        elem == point
            && (o.x - 20.0).abs() < 1e-3
            && (o.eye - 1.7 / u).abs() < 1e-6
            && (o.target - 1.8 / u).abs() < 1e-6
            && o.range == 500.0 / u
    );

    // Worked out off the editor's thread, then laid over the ground.
    let started = std::time::Instant::now();
    while d.tile().sight_view(point).is_none() {
        assert!(started.elapsed().as_secs() < 30, "the view was not worked out");
        d.update_sight(&mut scene);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    d.update_sight(&mut scene);
    let view = d.tile().sight_view(point).unwrap();
    assert!(view.counts.total() > 0, "{view:?}");
    let areas = d.tile().sight_areas_entity().expect("the view is drawn");
    assert!(
        matches!(scene.find(areas).map(|e| &e.payload), Some(wce_scene::render_scene::Payload::Overlay(o)) if !o.surface.is_empty()),
        "as filled areas"
    );

    // A change of the point is worked out again; hidden, the shading goes.
    assert!(d.set_attribute_all(&[point], SIGHT_RANGE, "50"));
    assert!(d.tile().sight_view(point).is_none(), "the view is of the old range");
    assert!(d.set_flag(point, "OIF_VISIBLE", false));
    d.update_sight(&mut scene);
    assert!(d.tile().sight_areas_entity().is_none() && scene.find(areas).is_none());

    // Saved in the tile; TEd's text has none.
    let (ted, _) = wce_tile::project_files::to_ted(d.tile().tscene().save()).unwrap();
    assert!(!String::from_utf8_lossy(&ted).contains(SIGHT_POINT));
}

#[test]
fn a_building_copied_from_an_earlier_layer_goes_into_a_later_one() {
    use wce_tile_editor::tile_document::Placement;

    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph();
    let later = d.add_layer(graph, "Later").unwrap();
    let template = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];

    // The copy goes in after its template, before the later layer: the layer's index moves under it.
    let added = d.add_building_in("tower", Some(template), Some(Float3::new(20.0, 0.0, 20.0)), Placement::Landscape, Some(later)).unwrap();
    let sc = d.tile().tscene();
    assert_eq!(sc.layer_path(added), "Later");
    assert_eq!(sc.doc().get(added, "key").as_deref(), Some("tower"));
    assert_eq!(sc.layer_path(template), "Buildings");
}

/// A prefab ground source with one prefab: `rocks`, a 2 high block of `n` x `n` samples `spacing` apart around its origin.
fn rocks_ground(normalize: bool, n: u32, spacing: f64) -> wce_tile::tile_project::PrefabGroundSource {
    let half = f64::from(n - 1) * spacing / 2.0;
    let mut t = wce_tile::prefab_terrain::PrefabTerrain::empty([-half, -half], spacing, n, n);
    t.heights.iter_mut().for_each(|h| *h = 2.0);
    t.coverage.iter_mut().for_each(|c| *c = 1.0);
    (t.normalize, t.feather) = (normalize, 0.0);
    let t = std::sync::Arc::new(t);
    let sig = t.signature();
    wce_tile::tile_project::PrefabGroundSource(std::sync::Arc::new(move |k: &str| (k == "rocks").then(|| (sig, t.clone()))))
}

/// The height map's value at a scene point.
fn ground_at(d: &TileDocument, x: f64, z: f64) -> f64 {
    let g = wce_tile::prefab_terrain::Grid::of(d.project()).unwrap();
    let (px, py) = (((x - g.origin[0]) / g.spacing[0]).round() as u32, ((z - g.origin[1]) / g.spacing[1]).round() as u32);
    d.project().height.as_ref().unwrap().metres(px, py)
}

fn prefab_owners(d: &TileDocument) -> Vec<String> {
    d.project()
        .layers
        .as_ref()
        .and_then(|l| l.height.as_ref())
        .map(|s| s.layers.iter().filter(|l| l.owner.starts_with("prefab:")).map(|l| l.owner.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn a_prefab_reference_brings_its_ground_and_takes_it_along() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();
    assert!(d.make_prefab_reference(g, "rocks"));
    d.set_prefab_ground(Some(rocks_ground(false, 5, 2.0)));
    let at = |d: &TileDocument| d.tile().world_position(g);
    let p = at(&d);
    let (x, z) = (f64::from(p.x) * d.project().unit_scale, f64::from(p.z) * d.project().unit_scale);
    let before = (ground_at(&d, x, z), ground_at(&d, x + 40.0, z + 40.0));

    d.refresh_terrain();
    assert!((ground_at(&d, x, z) - before.0 - 2.0).abs() < 0.01, "{} over {}", ground_at(&d, x, z), before.0);
    let owners = prefab_owners(&d);
    assert_eq!(owners.len(), 1, "{owners:?}");
    assert!(d.terrain_layers(wce_tile_editor::tile_document::layers::LayerType::Height).0.is_empty(), "not one of the user's layers");

    // Looked at again, nothing changes.
    d.refresh_terrain();
    assert_eq!(prefab_owners(&d), owners);

    // Moved, it takes its ground along.
    let local = d.tile().tscene().position(g).unwrap();
    assert!(d.set_local(g, Some(local + Double3::new(40.0, 0.0, 40.0)), None, 0));
    d.refresh_terrain();
    assert!((ground_at(&d, x, z) - before.0).abs() < 0.01 && (ground_at(&d, x + 40.0, z + 40.0) - before.1 - 2.0).abs() < 0.01);
    assert_ne!(prefab_owners(&d), owners);

    // Switched off, it brings none.
    assert!(d.set_attribute(g, wce_tile_editor::tile_document::prefab_ground::TERRAIN_ATTR, "off"));
    d.refresh_terrain();
    assert!(prefab_owners(&d).is_empty() && (ground_at(&d, x + 40.0, z + 40.0) - before.1).abs() < 0.01);

    while d.history_mut().can_undo() {
        d.history_mut().undo();
    }

    d.refresh_terrain();
    assert_eq!(text(&d), original);
    assert!(prefab_owners(&d).is_empty() && (ground_at(&d, x, z) - before.0).abs() < 0.01);
}

#[test]
fn a_normalized_prefab_is_level_wherever_it_stands() {
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();
    assert!(d.make_prefab_reference(g, "rocks"));
    d.set_prefab_ground(Some(rocks_ground(true, 7, 8.0)));
    let p = d.tile().world_position(g);
    let (x, z) = (f64::from(p.x) * d.project().unit_scale, f64::from(p.z) * d.project().unit_scale);
    let spots = [(-16.0, -16.0), (16.0, -16.0), (0.0, 0.0), (-16.0, 16.0), (16.0, 16.0)];
    let was = spots.map(|(dx, dz)| ground_at(&d, x + dx, z + dz));
    d.refresh_terrain();

    // The test tile slopes; under the prefab it is level, 2 over the plain under its origin.
    let now = spots.map(|(dx, dz)| ground_at(&d, x + dx, z + dz));
    let (lo, hi) = was.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    assert!(hi - lo > 1.0, "the ground slopes: {was:?}");
    assert!(now.iter().all(|v| (v - now[2]).abs() < 0.02), "level: {now:?}");
    assert!(now[2] - 2.0 > lo && now[2] - 2.0 < hi, "2 over the plain: {now:?} over {was:?}");
}

#[test]
fn an_unpacked_prefab_keeps_its_ground_as_a_layer_of_the_users() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();
    assert!(d.make_prefab_reference(g, "rocks"));
    d.set_prefab_ground(Some(rocks_ground(false, 5, 2.0)));
    let p = d.tile().world_position(g);
    let (x, z) = (f64::from(p.x) * d.project().unit_scale, f64::from(p.z) * d.project().unit_scale);
    let before = ground_at(&d, x, z);
    d.refresh_terrain();
    let raised = ground_at(&d, x, z);
    assert!((raised - before - 2.0).abs() < 0.01);

    assert!(d.unpack_prefab_copy(g, "my rocks"));
    d.refresh_terrain();
    let height = wce_tile_editor::tile_document::layers::LayerType::Height;
    assert!(prefab_owners(&d).is_empty());
    assert_eq!(d.terrain_layers(height).0.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["rocks ground"]);
    assert!((ground_at(&d, x, z) - raised).abs() < 0.01, "the ground stays");

    // Undone one step: unpacked, without it; then the reference with its own again.
    d.history_mut().undo();
    d.refresh_terrain();
    assert!(d.terrain_layers(height).0.is_empty() && (ground_at(&d, x, z) - before).abs() < 0.01);
    while d.history_mut().can_undo() {
        d.history_mut().undo();
        d.refresh_terrain();
        if !prefab_owners(&d).is_empty() {
            assert!((ground_at(&d, x, z) - raised).abs() < 0.01);
        }
    }

    assert_eq!(text(&d), original);
}

#[test]
fn a_references_ground_is_in_its_inspector() {
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();
    assert!(d.make_prefab_reference(g, "rocks"));
    d.set_prefab_ground(Some(rocks_ground(true, 5, 2.0)));
    let rows = inspect(&mut d, g, None);
    for f in ["ground_on", "text:ground_mode", "ground_opacity", "ground_feather"] {
        assert!(rows.iter().any(|r| r == f), "{f} in {rows:?}");
    }

    // Switched off from the Inspector: the attribute, which is not one of the other attributes.
    inspect(&mut d, g, Some(("ground_on", Edit::Bool(false))));
    assert_eq!(d.tile().tscene().doc().get(g, "wce_terrain").as_deref(), Some("off"));
    assert!(!inspect(&mut d, g, None).iter().any(|r| r == "text:attr_wce_terrain"));
}

#[test]
fn a_prefabs_layer_goes_onto_the_stage_and_back() {
    use wce_tile::prefab_stage::{StageSettings, make};
    use wce_tile::prefab_terrain::PrefabTerrain;

    let dir = tempfile::tempdir().unwrap();
    let group = b"<UserInstanceGroup flags=\" OIF_VISIBLE\" position=\"vector(0,0,0)\" name=\"rocks\" orientation=\"euler(0,0,0)\">\n    <children>\n        <BUILDING_INSTANCE position=\"vector(1,0,0)\" key=\"rock\" name=\"rock\"/>\n    </children>\n</UserInstanceGroup>\n";
    let s = StageSettings { cells: 1, density: 32, ..Default::default() };
    let mut d = checked(make(&dir.path().join("stage"), &s, group).unwrap(), None);

    // The stage's pixels are 8 apart: a 5 x 5 layer at that spacing, raised on its +x half, its footprint all of it.
    let mut t = PrefabTerrain::empty([-16.0, -16.0], 8.0, 5, 5);
    for z in 0..5 {
        for x in 0..5 {
            t.coverage[z * 5 + x] = 1.0;
            t.heights[z * 5 + x] = if x >= 3 { 1.5 } else { 0.0 };
        }
    }

    (t.normalize, t.feather) = (true, 6.0);
    d.begin_stage(Some(&t)).unwrap();
    assert!(!d.modified(), "a stage starts unmodified");
    let back = d.stage_terrain(true, 6.0).unwrap();
    assert_eq!((back.origin, back.spacing, back.width, back.height), (t.origin, t.spacing, t.width, t.height), "{back:?}");
    assert!(back.heights.iter().zip(&t.heights).all(|(a, b)| (a - b).abs() < 1e-3), "{:?}", back.heights);
    assert_eq!(back.coverage, t.coverage);

    // An empty stage holds none.
    let mut empty = checked(make(&dir.path().join("stage2"), &s, group).unwrap(), None);
    empty.begin_stage(None).unwrap();
    assert!(empty.stage_layer().is_some() && empty.stage_terrain(false, 4.0).is_none());
}

#[test]
fn on_a_stage_a_nested_prefabs_ground_goes_under_the_prefabs_own() {
    use wce_tile::prefab_stage::{StageSettings, make};

    let dir = tempfile::tempdir().unwrap();
    let group = b"<UserInstanceGroup flags=\" OIF_VISIBLE\" position=\"vector(0,0,0)\" name=\"camp\" orientation=\"euler(0,0,0)\">\n    <children>\n        <UserInstanceGroup flags=\" OIF_VISIBLE\" position=\"vector(0,0,0)\" name=\"rocks\" orientation=\"euler(0,0,0)\" wce_prefab=\"rocks\">\n            <children>\n                <BUILDING_INSTANCE position=\"vector(1,0,0)\" key=\"rock\" name=\"rock\"/>\n            </children>\n        </UserInstanceGroup>\n    </children>\n</UserInstanceGroup>\n";
    let s = StageSettings { cells: 1, density: 32, ..Default::default() };
    let mut d = checked(make(&dir.path().join("stage"), &s, group).unwrap(), None);
    d.begin_stage(None).unwrap();
    d.set_prefab_ground(Some(rocks_ground(false, 5, 8.0)));
    d.refresh_terrain();
    let names = d.project().layers.as_ref().unwrap().height.as_ref().unwrap().layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(names, ["Prefab rocks", wce_tile_editor::tile_document::stage::STAGE_LAYER], "{names:?}");

    // Looked at again, the order holds; what the stage saves is the prefab's own layer only.
    d.refresh_terrain();
    assert_eq!(prefab_owners(&d).len(), 1);
    assert!(d.stage_terrain(false, 4.0).is_none(), "the nested prefab's ground is not the prefab's own");
}

#[test]
fn a_references_ground_follows_its_opacity_while_it_is_dragged() {
    let (_dir, mut d) = open();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let g = d.group_instances(&[b], graph, "rocks").unwrap();
    assert!(d.make_prefab_reference(g, "rocks"));
    d.set_prefab_ground(Some(rocks_ground(false, 5, 2.0)));
    let p = d.tile().world_position(g);
    let (x, z) = (f64::from(p.x) * d.project().unit_scale, f64::from(p.z) * d.project().unit_scale);
    let before = ground_at(&d, x, z);
    d.refresh_terrain();

    // Being dragged (a draft, no edit yet): half the ground.
    let edited = text(&d);
    inspect(&mut d, g, Some(("ground_opacity", Edit::Float(0.5))));
    d.refresh_terrain();
    assert!((ground_at(&d, x, z) - before - 1.0).abs() < 0.01, "{}", ground_at(&d, x, z) - before);
    assert_eq!(text(&d), edited, "not an edit while dragged");
}

#[test]
fn on_a_stage_what_is_on_the_landscape_stands_on_the_ground_and_saves_as_it_was() {
    use wce_tile::prefab_stage::{StageSettings, make};

    let dir = tempfile::tempdir().unwrap();
    let group = b"<UserInstanceGroup flags=\" OIF_VISIBLE\" position=\"vector(0,0,0)\" name=\"path\" orientation=\"euler(0,0,0)\">\n    <children>\n        <BUILDING_INSTANCE position=\"vector(4,2.08,0)\" key=\"border\" name=\"border\" surface_mode=\"MSM_LANDSCAPE\"/>\n        <BUILDING_INSTANCE position=\"vector(-4,2,0)\" key=\"post\" name=\"post\" surface_mode=\"MSM_FREEFORM\"/>\n    </children>\n</UserInstanceGroup>\n";
    let s = StageSettings { cells: 1, density: 32, ..Default::default() };
    let mut d = checked(make(&dir.path().join("stage"), &s, group).unwrap(), None);
    let g = d.stage_group().unwrap();
    let file_children = d.children_text(g);
    d.begin_stage(None).unwrap();
    assert!(!d.modified());

    let find = |d: &TileDocument, name: &str| {
        d.tile().tscene().find_all("BUILDING_INSTANCE").into_iter().find(|&e| d.tile().tscene().name(e) == name).unwrap()
    };
    let world_y = |d: &TileDocument, e: usize| wce_tile::world_transform::world_transform(d.tile().tscene(), e).position.y;
    let (border, post) = (find(&d, "border"), find(&d, "post"));
    assert!((world_y(&d, border) - s.height).abs() < 1e-3, "on the ground: {}", world_y(&d, border));
    assert!((world_y(&d, post) - s.height - 2.0).abs() < 1e-9, "freeform keeps its height");

    // Saved untouched: the file's heights.
    assert_eq!(d.stage_children_text(g), file_children);

    // Moved: where it was moved to.
    let local = d.tile().tscene().position(border).unwrap();
    assert!(d.set_local(border, Some(local + Double3::new(1.0, 0.0, 0.0)), None, 0));
    let saved = String::from_utf8(d.stage_children_text(g)).unwrap();
    assert!(!saved.contains("vector(4,2.08,0)") && saved.contains("vector(-4,2,0)"), "{saved}");
}

#[test]
fn a_procedural_roads_points_have_handles_that_turn_it_and_go_with_them() {
    use wce_tile::splines::{read, written};

    let (_dir, mut d) = open();
    let original = text(&d);
    let road = d
        .add_polygon(
            None,
            wce_tile::new_instances::ROAD_SPLINE,
            "",
            &[Float3::new(10.0, 0.0, 10.0), Float3::new(30.0, 0.0, 10.0), Float3::new(50.0, 0.0, 20.0)],
        )
        .unwrap();
    let new = text(&d);
    assert!(d.has_handles(road) && !d.is_spline(road), "handles, not TEd's spline panel");

    // None written: the Catmull-Rom ones, a sixth of the way from the point before to the one after.
    assert!(written(d.tile().tscene(), road).iter().all(|h| h.iter().all(Option::is_none)));
    let h = d.tile().spline_world_handles(road);
    let out = h[1].1.unwrap();
    assert!((out.x - (30.0 + 40.0 / 6.0)).abs() < 1e-3 && (out.z - (10.0 + 10.0 / 6.0)).abs() < 1e-3, "{out:?}");

    // A handle dragged: written, the other mirrored.
    let mut texts = vec![new.clone()];
    d.spline_point(road, "out", 1, Float3::new(30.0, 0.0, 20.0), 1).unwrap();
    texts.push(text(&d));
    let w = written(d.tile().tscene(), road);
    assert!(w[1][0].is_some() && w[1][1].is_some() && w[0][1].is_none(), "{w:?}");
    let turned = d.tile().spline_world_handles(road)[1];
    assert!((turned.0.unwrap().z - 0.0).abs() < 1e-3, "mirrored: {turned:?}");

    // The point moved: its handles go with it; a point inserted before it gets none written.
    let before = read(d.tile().tscene(), road)[1];
    d.polygon_point(road, "move", 1, Float3::new(32.0, 0.0, 12.0), 2).unwrap();
    texts.push(text(&d));
    let after = read(d.tile().tscene(), road)[1];
    let moved = after.control_out - before.control_out;
    assert!((moved - (after.position - before.position)).x.abs() < 1e-6 && (moved - (after.position - before.position)).z.abs() < 1e-6);
    d.polygon_point(road, "insert", 0, Float3::new(20.0, 0.0, 9.0), 3).unwrap();
    let w = written(d.tile().tscene(), road);
    assert_eq!(w.len(), 4);
    assert!(w[1].iter().all(Option::is_none) && w[2].iter().all(Option::is_some), "{w:?}");

    // Each undone in turn: the road as it was before it (the handle's first writing, its own undo step), then nothing.
    let names = ["the handle", "the move", "the insert"];
    for k in (0..texts.len()).rev() {
        d.history_mut().undo();
        if k == 0 {
            d.history_mut().undo();
        }

        assert!(text(&d) == texts[k], "undoing {}: {}", names[k], String::from_utf8_lossy(&text(&d)));
    }

    d.history_mut().undo();
    assert!(text(&d) == original, "undoing the road");
}

#[test]
fn undoing_an_entry_attribute_the_entry_did_not_have_takes_it_away() {
    use wce_tile::new_tile::{DEFAULT_DENSITY, NewTile, create};
    let raw = tempfile::tempdir().unwrap();
    let t = NewTile { name: "undo_attr".to_owned(), cells_x: 1, cells_y: 1, height: 0.0, density: DEFAULT_DENSITY, seed: 7 };
    let dir = create(&t, raw.path(), &[]).unwrap();
    let mut d = checked(TileProject::open(&dir).unwrap(), None);
    let entry = |d: &TileDocument| d.project().entry.as_ref().unwrap().save();
    let original = entry(&d);

    // One the tile has not, then one its variation has not: set, undone, the entry's bytes as they were (no `attr=""` left).
    assert!(d.set_entry_attr(false, "wce_test_attr", "1", 1).unwrap());
    assert!(d.set_entry_attr(true, "wce_test_attr", "2", 2).unwrap());
    assert_ne!(entry(&d), original);
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(String::from_utf8_lossy(&entry(&d)), String::from_utf8_lossy(&original));
    d.history_mut().redo();
    assert!(String::from_utf8_lossy(&entry(&d)).contains("wce_test_attr"));
}

#[test]
fn a_property_whose_twin_the_file_lacks_is_one_undo_entry() {
    use wce_tile::properties::{Kind, Prop, Rule};
    // The polygon keeps `generated` but not its twin `is_generated`.
    let dir = tempfile::tempdir().unwrap();
    let ted = TED.replace(" is_generated=\"false\"", "");
    std::fs::write(dir.path().join("tile.ted"), &ted).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let before = text(&d);
    let p = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    let prop = Prop { attr: "generated", kind: Kind::Bool, rule: Rule::Normal, twin: Some("is_generated") };
    assert!(d.set_property(p, &prop, "true", 1));
    assert_eq!(d.history().size(), 1, "one entry for the pair");
    let doc = d.tile().tscene().doc();
    assert_eq!((doc.get(p, "generated").as_deref(), doc.get(p, "is_generated").as_deref()), (Some("true"), Some("true")));
    d.history_mut().undo();
    assert_eq!(String::from_utf8_lossy(&text(&d)), String::from_utf8_lossy(&before), "one undo: the file's text");
}

#[test]
fn an_element_number_past_the_scene_moves_nothing_and_does_not_panic() {
    let (_dir, mut d) = open();
    let past = d.tile().tscene().doc().elements().len() + 3;
    assert!(!d.set_local(past, Some(Double3::new(1.0, 2.0, 3.0)), None, 1));
    let w = wce_tile::world_transform::WorldTransform::default();
    assert!(!d.set_world_transform(past, &w, 1));
    assert!(!d.tilt_to_surface(past, Double3::new(0.0, 1.0, 0.0), 1));
    assert_eq!(d.history().size(), 0);
}

#[test]
fn a_drag_of_several_items_is_one_entry() {
    let (_dir, mut d) = open();
    let original = text(&d);
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let p = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE")[0];
    let items = [d.ref_of(b), d.ref_of(p)];
    let mut step = wce_foundation::math::Float4x4::IDENTITY;
    step.m[0][3] = 1.0;
    for _ in 0..3 {
        d.transform_items(&items, &step, 7);
    }

    assert_eq!(d.history().size(), 1, "one entry for both items and every step");
    assert_ne!(text(&d), original);
    d.history_mut().undo();
    assert_eq!(String::from_utf8_lossy(&text(&d)), String::from_utf8_lossy(&original));
    d.history_mut().redo();
    assert_ne!(text(&d), original);
}

/// A tile with a blend map and an entry whose texture groups are grass, mud, forest and rock (channels 0..3, 4..7, 8..11, 12..15).
fn open_with_texture_groups() -> (tempfile::TempDir, TileDocument) {
    let (dir, _) = open_with_blend();
    let mut p = TileProject::open(dir.path()).unwrap();
    let entry = "<TILE serialise_version='3' location='terrain\\tiles\\battle\\test\\1x1' tile_set='test' width='1' height='1'>\
                 <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/></TILE>";
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.as_bytes().to_vec()).unwrap());
    let mut d = checked(p, None);
    d.tile_mut().load_blend().unwrap();
    (dir, d)
}

#[test]
fn texture_rules_make_a_layer_that_hand_paint_goes_over() {
    use wce_tile::texture_rules::{Rule, RuleSet};
    use wce_tile_editor::tile_document::layers::{LayerType, PAINTED};

    let (_dir, mut d) = open_with_texture_groups();
    let weights = |d: &TileDocument| d.project().blend.as_ref().unwrap().weights().to_vec();
    let original = weights(&d);
    let size = d.history().size();

    // Rock everywhere (no conditions) over the tile's main ground, grass; the quarter its base has painted mud (x < 8) stays.
    let rock = Rule { name: "rock".to_owned(), group: "rock".to_owned(), ..Rule::default() };
    let set = RuleSet { preset: String::new(), rules: vec![rock] };
    d.set_texture_rules(Some(set.clone()));
    assert_eq!(d.history().size(), size + 1);
    d.finish_texture_rules();
    let rock_over_grass = |w: &[u16]| w.chunks(16).enumerate().all(|(i, p)| if i % 32 < 8 { p[5] == u16::MAX } else { p[12] == u16::MAX });
    assert!(rock_over_grass(&weights(&d)), "rock over the grass, the mud kept");
    assert!(d.terrain_layers(LayerType::Blend).0.is_empty(), "the rules' layer is not the user's");
    assert!(d.texture_rules_missing_groups().is_empty());

    // Paint with no working layer: it goes into a layer of the user's over the rules, and shows.
    let s = BrushSettings { opacity: 1.0, ..BrushSettings::default() };
    assert!(d.paint_whole_tile(BrushKind::Paint(9), &s).unwrap());
    let (rows, working) = d.terrain_layers(LayerType::Blend);
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), [PAINTED]);
    assert_eq!(working, Some(rows[0].id));
    assert!(weights(&d).chunks(16).all(|p| p[9] == u16::MAX), "the paint shows over the rules");

    // The rules change under the paint: it still shows.
    let mud = Rule { name: "mud".to_owned(), group: "mud".to_owned(), ..Rule::default() };
    d.set_texture_rules(Some(RuleSet { preset: String::new(), rules: vec![mud] }));
    d.finish_texture_rules();
    assert!(weights(&d).chunks(16).all(|p| p[9] == u16::MAX), "the paint still shows");

    // Back: the paint goes, then its layer, then the rules (rock again in between), then the rules' layer.
    d.history_mut().undo();
    d.finish_texture_rules();
    d.history_mut().undo();
    d.finish_texture_rules();
    assert!(rock_over_grass(&weights(&d)), "rock again");
    d.history_mut().undo();
    d.finish_texture_rules();
    assert!(d.terrain_layers(LayerType::Blend).0.is_empty());
    d.history_mut().undo();
    d.finish_texture_rules();
    assert_eq!(d.texture_rules(), None);
    assert_eq!(weights(&d), original);

    // A group the tile does not have lays nothing, and says so.
    let snow = Rule { name: "snow".to_owned(), group: "snow".to_owned(), ..Rule::default() };
    d.set_texture_rules(Some(RuleSet { preset: String::new(), rules: vec![snow] }));
    d.finish_texture_rules();
    assert_eq!(weights(&d), original);
    assert_eq!(d.texture_rules_missing_groups(), ["snow (snow)"]);
}

#[test]
fn texture_rules_remake_only_where_an_edit_changed_what_they_read() {
    use wce_tile::texture_rules::{Range, Rule, RuleSet};
    use wce_tile_editor::tile_document::texture_rules::Remade;

    let (_dir, mut d) = open_with_texture_groups();
    let weights = |d: &TileDocument| d.project().blend.as_ref().unwrap().weights().to_vec();
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    // Rock over the ground where the bump goes below (on the main ground, grass), a metre up: not there until the bump.
    let top = d.tile().terrain_height(ex * 0.6, ez * 0.6) + 1.0;
    let rock = Rule {
        name: "rock".to_owned(),
        group: "rock".to_owned(),
        height: Some(Range { lo: Some(top), hi: None, fade: 0.2 }),
        ..Rule::default()
    };
    let mud = Rule {
        name: "mud".to_owned(),
        group: "mud".to_owned(),
        hollow: Some(Range { lo: Some(0.05), hi: None, fade: 0.05 }),
        hollow_radius: 4.0,
        ..Rule::default()
    };
    let set = RuleSet { preset: String::new(), rules: vec![rock, mud] };
    d.set_texture_rules(Some(set.clone()));
    d.finish_texture_rules();
    assert_eq!(d.texture_rules_last_part(), Some(Remade::Whole));
    let first = weights(&d);

    // A bump: only around it is made again, and what it makes is what a whole remake makes.
    let s = BrushSettings { radius_m: 4.0, strength: 40.0, ..BrushSettings::default() };
    for _ in 0..10 {
        d.brush_step(BrushKind::Raise, ex * 0.6, ez * 0.6, s.clone(), 0.1);
    }
    d.end_stroke();
    assert!(d.tile().terrain_height(ex * 0.6, ez * 0.6) > top + 0.5, "the bump rose");
    d.finish_texture_rules();
    let Some(Remade::Part(r)) = d.texture_rules_last_part() else { panic!("a part: {:?}", d.texture_rules_last_part()) };
    let (w, h) = d.project().blend.as_ref().map(|b| (b.width(), b.height())).unwrap();
    assert!((r[2] - r[0]) < w && (r[3] - r[1]) < h, "a part of the map: {r:?} of {w} x {h}");
    let partial = weights(&d);
    assert_ne!(partial, first);

    let other = RuleSet { preset: String::new(), rules: vec![Rule { group: "forest".to_owned(), ..Rule::default() }] };
    d.set_texture_rules(Some(other));
    d.finish_texture_rules();
    d.set_texture_rules(Some(set));
    d.finish_texture_rules();
    assert_eq!(d.texture_rules_last_part(), Some(Remade::Whole));
    assert!(weights(&d) == partial, "the part made again is what the whole map made again has");

    // Nothing the rules read changed (a building of no rule's concern): nothing is made again.
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    assert!(d.set_local(b, Some(Double3::new(1.0, 2.0, 3.0)), None, 0));
    d.finish_texture_rules();
    assert!(matches!(d.texture_rules_last_part(), Some(Remade::Whole | Remade::Nothing)));
}

#[test]
fn texture_rules_are_saved_beside_the_tile() {
    use wce_tile::texture_rules::{RuleSet, default_rules};

    let (dir, mut d) = open_with_texture_groups();
    let set = RuleSet { preset: "Default".to_owned(), rules: default_rules() };
    d.set_texture_rules(Some(set.clone()));
    d.finish_texture_rules();
    let here = wce_editor_core::document::SaveTarget { path: std::path::PathBuf::new() };
    d.save(&here).unwrap();
    let file = dir.path().join(wce_tile::texture_rules::FILE);
    assert_eq!(wce_tile::texture_rules::parse(&std::fs::read(&file).unwrap()).unwrap(), set);
    assert_eq!(TileProject::open(dir.path()).unwrap().texture_rules, Some(set));

    d.set_texture_rules(None);
    d.save(&here).unwrap();
    assert!(!file.exists(), "taken away with the rules");
}

#[test]
fn texture_rules_lay_ground_types_under_the_users() {
    use wce_tile::texture_rules::{GroundRule, Rule, RuleSet};
    use wce_tile_editor::tile_document::layers::{LayerType, PAINTED};

    let (dir, _) = open_with_texture_groups();
    // A ground type map with nothing on it.
    let png = wce_formats::png_file::PngFile {
        width: 32,
        height: 32,
        bit_depth: 8,
        color_type: 2,
        pixels: vec![0; 32 * 32 * 3],
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.path().join("ground_type_map.png"), png.write().unwrap()).unwrap();
    let mut p = TileProject::open(dir.path()).unwrap();
    let entry = "<TILE serialise_version='3' location='terrain\\tiles\\battle\\test\\1x1' tile_set='test' width='1' height='1'>\
                 <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/></TILE>";
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.as_bytes().to_vec()).unwrap());
    let mut d = checked(p, None);
    d.tile_mut().load_blend().unwrap();
    let rgb = |d: &TileDocument, x, y| d.project().ground.as_ref().unwrap().rgb(x, y);

    let rock =
        Rule { name: "rock".to_owned(), group: "rock".to_owned(), ground: Some(GroundRule { kind: 5, threshold: 0.5 }), ..Rule::default() };
    d.set_texture_rules(Some(RuleSet { preset: String::new(), rules: vec![rock] }));
    d.finish_texture_rules();
    assert_eq!(rgb(&d, 10, 10), [170, 170, 170], "rock's ground type");
    assert!(d.terrain_layers(LayerType::Ground).0.is_empty());

    // The ground brush goes over them, in a layer of the user's.
    let s = BrushSettings { radius_m: 400.0, ..BrushSettings::default() };
    d.brush_step(BrushKind::Ground(2), 0.0, 0.0, s, 0.05);
    d.end_stroke();
    d.finish_texture_rules();
    assert_eq!(d.terrain_layers(LayerType::Ground).0.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), [PAINTED]);
    let mud = wce_tile::ground_types::GROUND_COLOURS[2];
    assert_eq!(rgb(&d, 0, 0), mud, "the stroke shows over the rules");

    // Without the rules, their ground types go; the stroke stays.
    d.set_texture_rules(None);
    d.finish_texture_rules();
    assert_eq!(rgb(&d, 0, 0), mud);
    let all = (0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| rgb(&d, x, y)).collect::<Vec<_>>();
    assert!(all.iter().all(|&c| c != [170, 170, 170]), "no rock left of the rules");
    assert!(all.iter().all(|&c| c == mud || c == [0, 0, 0]), "the stroke's mud, or nothing");
}

#[test]
fn a_biome_area_is_an_exclusion_polygon_whose_biome_the_tile_keeps() {
    use wce_editor_core::document::SaveTarget;
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR, builtin};

    let (dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let pine = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    let size = d.history().size();
    d.adopt_biome(&pine);
    d.adopt_biome(&pine);
    assert_eq!(d.history().size(), size + 1, "taken in once");

    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "42".to_owned())]);
    let square = Create::Line(vec![
        Float3::new(0.0, 0.0, 0.0),
        Float3::new(30.0, 0.0, 0.0),
        Float3::new(30.0, 0.0, 30.0),
        Float3::new(0.0, 0.0, 30.0),
    ]);
    let area = d.create_with(AREA_TYPE, layer, &square, "", &attrs).unwrap();
    let areas = d.tile().biome_areas();
    assert_eq!(areas.len(), 1);
    assert_eq!((areas[0].elem, areas[0].biome.as_str(), areas[0].seed), (area, "Pine forest", 42));
    assert_eq!(areas[0].points.len(), 4);
    assert!(areas[0].points.iter().any(|&(x, z)| (x - 30.0).abs() < 1e-3 && (z - 30.0).abs() < 1e-3), "{:?}", areas[0].points);
    assert_eq!(d.tile().biome_named("Pine forest"), Some(pine.clone()));

    // Saved beside the tile; the scene keeps the area with its attributes; TEd gets a plain exclusion polygon.
    d.save(&SaveTarget { path: std::path::PathBuf::new() }).unwrap();
    let file = dir.path().join(wce_tile::biomes::FILE);
    assert_eq!(wce_tile::biomes::parse(&std::fs::read(&file).unwrap()).unwrap(), vec![pine]);
    let (ted, _) = wce_tile::project_files::to_ted(d.tile().tscene().save()).unwrap();
    let ted = String::from_utf8(ted).unwrap();
    assert!(ted.contains("VegetationExclusionPolygonInstance") && !ted.contains("wce_biome"));

    // Back: the area goes, then the biome.
    d.history_mut().undo();
    assert!(d.tile().biome_areas().is_empty());
    d.history_mut().undo();
    assert!(d.tile_biomes().is_empty());
}

#[test]
fn a_biome_area_is_filled_and_exported_with_its_contents() {
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR, builtin};

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let pine = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    d.adopt_biome(&pine);
    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "5".to_owned())]);
    let square = Create::Line(vec![
        Float3::new(2.0, 0.0, 2.0),
        Float3::new(60.0, 0.0, 2.0),
        Float3::new(60.0, 0.0, 60.0),
        Float3::new(2.0, 0.0, 60.0),
    ]);
    let area = d.create_with(AREA_TYPE, layer, &square, "", &attrs).unwrap();
    d.finish_biomes();
    let (trees, rocks) = d.tile().biome_item_counts();
    assert!(trees > 20, "{trees} trees and undergrowth");
    assert!(rocks > 0, "{rocks} rocks");

    // The export: a layer of their own, the area a plain exclusion polygon.
    let text = String::from_utf8(d.text_for_export(false).unwrap()).unwrap();
    assert!(text.contains(wce_tile_editor::tile_document::biomes::EXPORT_LAYER), "the layer");
    assert!(text.matches("<VEGETATION_INSTANCE").count() >= trees);
    assert!(text.contains("key=\"gaul_rock_01\"") || text.contains("key=\"gaul_rock_02\""));

    // The same again: nothing is made anew; the area gone: nothing.
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (trees, rocks));
    assert!(d.remove(area));
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (0, 0));
}

/// A plain vegetation exclusion polygon inside a biome area is a clearing: its contents give way there; taken away, they come back.
#[test]
fn a_biome_areas_contents_keep_off_a_clearing_inside_it() {
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, Biome, SEED_ATTR, builtin};

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let pine = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    d.adopt_biome(&pine);
    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "5".to_owned())]);
    let square =
        |a: f32, b: f32| Create::Line(vec![Float3::new(a, 0.0, a), Float3::new(b, 0.0, a), Float3::new(b, 0.0, b), Float3::new(a, 0.0, b)]);
    d.create_with(AREA_TYPE, layer, &square(2.0, 60.0), "", &attrs).unwrap();
    d.finish_biomes();
    let (trees, rocks) = d.tile().biome_item_counts();
    assert!(trees > 20);

    let clearing = d.create_with(AREA_TYPE, layer, &square(12.0, 50.0), "", &BTreeMap::new()).unwrap();
    d.finish_biomes();
    let (open_trees, _) = d.tile().biome_item_counts();
    assert!((open_trees as f64) < trees as f64 * 0.7, "{trees} -> {open_trees}");
    assert!(d.tile().in_exclusion_zones(&[(20.0, 20.0)]) && !d.tile().in_exclusion_zones(&[(20.0, 20.0), (5.0, 5.0)]));

    // Not one that grows in them.
    d.adopt_biome(&Biome { exclude_zones: false, ..pine.clone() });
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (trees, rocks));
    d.adopt_biome(&pine);
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts().0, open_trees);
    assert!(d.remove(clearing));
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (trees, rocks));
}

/// A biome keeps out of the water and off the buildings as it says, and takes the room back when they go.
#[test]
fn a_biome_keeps_out_of_the_water_and_off_the_buildings() {
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, Biome, SEED_ATTR, builtin};

    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let root = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0) + 2.0, 128.0), Float3::new(200.0, y(&d, 200.0, 128.0) + 2.0, 128.0));
    d.create("SplineRiverInstance", root, &Create::Line(vec![a, b]), "").unwrap();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let pine = Biome { rock_density: 0.0, ..builtin().into_iter().find(|b| b.name == "Pine forest").unwrap() };
    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "5".to_owned())]);
    let corners = [(80.0, 90.0), (180.0, 90.0), (180.0, 166.0), (80.0, 166.0)];
    let square = Create::Line(corners.map(|(x, z)| Float3::new(x, 0.0, z)).to_vec());
    let count = |d: &mut TileDocument, water: bool, buildings: bool| {
        d.adopt_biome(&Biome { exclude_water: water, exclude_buildings: buildings, ..pine.clone() });
        d.tile_mut().finish_road_jobs();
        d.finish_biomes();
        d.tile().biome_item_counts().0
    };
    count(&mut d, false, true);
    d.create_with(AREA_TYPE, layer, &square, "", &attrs).unwrap();
    let all = count(&mut d, false, true);
    let wet = (0..100).flat_map(|i| (0..76).map(move |j| (80.5 + i as f32, 90.5 + j as f32)));
    let wet = wet.filter(|&(x, z)| d.tile().water_level(x, z).is_some_and(|l| l > y(&d, x, z) + 0.05)).count();
    let dry = count(&mut d, true, true);
    let (gone, share) = ((all - dry) as f64 / all as f64, wet as f64 / 7600.0);
    assert!(wet > 200 && (gone - share).abs() < 0.08, "{gone} of the plants for {share} of the ground");
    // Its number changed when the area came before it.
    let river = d.tile().tscene().find_all("SplineRiverInstance")[0];
    assert!(d.remove(river));
    assert_eq!(count(&mut d, true, true), all, "the river gone, all of it");
}

#[test]
fn an_edit_away_from_a_biome_area_leaves_its_contents() {
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR, builtin};

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let pine = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    d.adopt_biome(&pine);
    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "5".to_owned())]);
    let square = |x0: f32, x1: f32| {
        Create::Line(vec![Float3::new(x0, 0.0, 2.0), Float3::new(x1, 0.0, 2.0), Float3::new(x1, 0.0, 60.0), Float3::new(x0, 0.0, 60.0)])
    };
    d.create_with(AREA_TYPE, layer, &square(2.0, 60.0), "", &attrs).unwrap();
    d.finish_biomes();
    let first = d.tile().biome_parts_made();
    let counts = d.tile().biome_item_counts();
    assert_eq!(first.len(), 1);

    // Another area away from it: the first keeps what it had, the new one alone is made.
    let other = d.create_with(AREA_TYPE, layer, &square(200.0, 260.0), "", &attrs).unwrap();
    d.finish_biomes();
    let both = d.tile().biome_parts_made();
    assert_eq!(both.len(), 2);
    assert!(both.contains(&first[0]), "{first:?} kept in {both:?}");
    assert!(d.tile().biome_item_counts().0 > counts.0);

    // Taken away: the first is still as it was.
    assert!(d.remove(other));
    d.finish_biomes();
    assert_eq!(d.tile().biome_parts_made(), first);
    assert_eq!(d.tile().biome_item_counts(), counts);
}

#[test]
fn a_biome_lays_its_texture_inside_its_area_only() {
    use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR, builtin};

    let (_dir, mut d) = open_with_texture_groups();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    // The forest floor, laid at full weight with a narrow edge: forest is slot 2, variation 1 (channel 9).
    let mut pine = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    pine.edge = 1.0;
    pine.rules[0].strength = 1.0;
    d.adopt_biome(&pine);
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    let (x1, z1) = (ex * 0.5, ez * 0.5);
    let attrs = BTreeMap::from([(BIOME_ATTR.to_owned(), pine.name.clone()), (SEED_ATTR.to_owned(), "1".to_owned())]);
    let quarter =
        Create::Line(vec![Float3::new(0.0, 0.0, 0.0), Float3::new(x1, 0.0, 0.0), Float3::new(x1, 0.0, z1), Float3::new(0.0, 0.0, z1)]);
    d.create_with(AREA_TYPE, layer, &quarter, "", &attrs).unwrap();
    d.finish_texture_rules();

    // A blend pixel at a point of the tile (metres).
    let at = |d: &TileDocument, x: f32, z: f32| d.tile().blend_pixel_at(x, z).unwrap();
    assert_eq!(at(&d, x1 * 0.5, z1 * 0.5)[9], u16::MAX, "the forest floor inside");
    assert_eq!(at(&d, ex * 0.9, ez * 0.9)[9], 0, "nothing outside");
    assert!(d.texture_rules().is_none(), "no rules of the tile's own: the biome's alone");
}

/// The house, and any plant's model.
struct PlantFiles;

impl wce_vfs::files::Files for PlantFiles {
    fn exists(&self, path: &str) -> bool {
        path.starts_with("battleterrain/vegetation/trees/") || HouseFiles.exists(path)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        HouseFiles.read(path)
    }

    fn list(&self, prefix: &str, suffix: &str) -> Vec<String> {
        HouseFiles.list(prefix, suffix)
    }
}

/// The biome's brush, half of it falloff.
fn soft(radius: f32, erase: bool) -> wce_tile::biome_mask::Brush {
    wce_tile::biome_mask::Brush { radius, softness: 0.5, strength: 1.0, erase }
}

/// A stroke on a biome area leaves the plants it does not touch in the scene as they are, and the whole as a new publish would.
#[test]
fn a_biome_stroke_swaps_only_the_plants_that_differ() {
    use wce_scene::render_scene::{EntityId, RenderScene};

    let (dir, _) = open();
    let open_it = || checked(TileProject::open(dir.path()).unwrap(), Some(std::sync::Arc::new(PlantFiles)));
    let mut d = open_it();
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    let eye = Float3::new(0.0, 100.0, 0.0);
    d.publish(&mut scene, layer);
    let mut now = 0.0;
    let mut look = |d: &mut TileDocument, scene: &mut RenderScene| {
        let dirty = d.history_mut().take_dirty();
        d.republish(scene, layer, &dirty);
        d.update_view(scene, eye);
        d.finish_biomes();
        d.update_view(scene, eye);
        // Those that pop in: small now, at their size once grown.
        let small = |s: &RenderScene| s.entities().iter().filter(|e| e.locked && e.world.m[1][1].abs() < 0.2).count();
        let popping = small(scene);
        for _ in 0..60 {
            now += 1.0 / 60.0;
            d.tile_mut().update_pop_in(scene, now);
        }

        assert_eq!(small(scene), 0, "all grown");
        popping
    };

    let into = d.tile().tscene().find_all("LayerInstance")[0];
    let line = |x0: f32, x1: f32, z: f32| (0..=20).map(|k| (x0 + (x1 - x0) * k as f32 / 20.0, z)).collect::<Vec<_>>();
    let area = d.biome_stroke(None, into, "Pine forest", &line(10.0, 50.0, 20.0), &soft(8.0, false)).unwrap()[0];
    let plants = |s: &RenderScene, e: usize| {
        let of = s.entities().iter().filter(|x| x.source.item == item_of(e) && x.kind() == wce_scene::render_scene::Kind::MeshInstance);
        of.map(|x| x.id).collect::<std::collections::BTreeSet<EntityId>>()
    };
    assert!(look(&mut d, &mut scene) > 10, "the first ones pop in");
    let before = plants(&scene, area);
    assert!(before.len() > 10, "{}", before.len());

    let grown = d.biome_stroke(Some(area), into, "", &[(50.0, 30.0)], &soft(6.0, false)).unwrap()[0];
    let popping = look(&mut d, &mut scene);
    let after = plants(&scene, grown);
    let kept = after.intersection(&before).count();
    assert!(kept * 2 > before.len(), "{kept} of {} kept", before.len());
    assert!(popping > 0 && popping <= after.len() - kept, "{popping} popped in, {} new", after.len() - kept);

    // As it would be opened now.
    let pine = wce_tile::biomes::builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
    let shown = |d: &TileDocument| {
        std::fs::write(dir.path().join("tile.ted"), text(d)).unwrap();
        let mut d = open_it();
        d.adopt_biome(&pine);
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        d.update_view(&mut scene, eye);
        d.finish_biomes();
        d.update_view(&mut scene, eye);
        d.tile_mut().update_pop_in(&mut scene, 0.0);
        d.tile_mut().update_pop_in(&mut scene, 1.0);
        items_shown(&scene)
    };
    assert_eq!(items_shown(&scene), shown(&d));

    // Undone: as before the stroke, those that stayed still the same ones.
    d.history_mut().undo();
    look(&mut d, &mut scene);
    let back = plants(&scene, area);
    assert_eq!(back.len(), before.len());
    assert_eq!(back.intersection(&before).count(), kept);
    assert_eq!(items_shown(&scene), shown(&d));

    // The area gone: nothing of it stays.
    assert!(d.remove(area));
    look(&mut d, &mut scene);
    assert_eq!(items_shown(&scene), shown(&d));
    assert!(scene.entities().iter().all(|e| !before.contains(&e.id)));
}

/// A biome being painted shows its plants before the stroke ends; ended, they are the same ones; dropped, they go.
#[test]
fn a_biome_stroke_shows_as_it_is_painted_and_ends_as_what_it_showed() {
    use wce_scene::render_scene::{EntityId, RenderScene};
    use wce_tile::biome_mask::{MASK_ATTR, Spray, StrengthMask};
    use wce_tile::biomes::{BIOME_ATTR, SEED_ATTR};

    let (dir, _) = open();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), Some(std::sync::Arc::new(PlantFiles)));
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(d.id(), "tile");
    let eye = Float3::new(0.0, 100.0, 0.0);
    d.publish(&mut scene, layer);
    let original = text(&d);
    let look = |d: &mut TileDocument, scene: &mut RenderScene| {
        let dirty = d.history_mut().take_dirty();
        d.republish(scene, layer, &dirty);
        for _ in 0..2 {
            d.update_view(scene, eye);
            d.finish_biomes();
        }

        d.update_view(scene, eye);
        scene.entities().iter().filter(|e| e.locked).map(|e| e.id).collect::<std::collections::BTreeSet<EntityId>>()
    };
    let none = look(&mut d, &mut scene).len();

    let mut spray = Spray::new(&StrengthMask::default());
    spray.paint((20.0, 20.0), (60.0, 20.0), &soft(10.0, false), 4.0);
    d.show_biome_live(None, "Pine forest", 7, spray.mask());
    let first = look(&mut d, &mut scene);
    assert!(first.len() > none + 10, "{} shown", first.len());
    spray.paint((60.0, 20.0), (150.0, 60.0), &soft(10.0, false), 9.0);
    let mask = spray.mask().clone();
    d.show_biome_live(None, "Pine forest", 7, &mask);
    let painted = look(&mut d, &mut scene);
    assert!(painted.len() > first.len() + 10 && first.intersection(&painted).count() * 3 > first.len() * 2);
    assert_eq!(text(&d), original, "nothing of it is the tile's yet");

    // Dropped.
    d.end_biome_live();
    assert_eq!(look(&mut d, &mut scene).len(), none);

    // Painted again and ended: the plants shown are the area's, the very ones.
    d.show_biome_live(None, "Pine forest", 7, &mask);
    let shown = look(&mut d, &mut scene);
    assert_eq!(shown.len(), painted.len());
    let into = d.tile().tscene().find_all("LayerInstance")[0];
    let attrs = [(BIOME_ATTR, "Pine forest"), (SEED_ATTR, "7")].map(|(k, v)| (k.to_owned(), v.to_owned()));
    let area = d.paint_biome(None, into, &BTreeMap::from(attrs), &mask).unwrap()[0];
    d.end_biome_live();
    assert_eq!(look(&mut d, &mut scene), shown);
    let of_area = scene.entities().iter().filter(|e| e.locked && e.source.item == item_of(area)).count();
    assert!(of_area + none >= shown.len(), "a click on them selects the area");

    // Moved, the strength goes with the polygon.
    let counts = d.tile().biome_item_counts();
    let points = d.tile().biome_areas()[0].points.len();
    assert!(d.tile().biome_areas()[0].strength.is_some() && points >= 3);
    assert!(d.set_local(area, Some(wce_foundation::math::Double3::new(64.0, 0.0, 32.0)), None, 0));
    let moved = d.tile().biome_areas().remove(0);
    let at = |m: &StrengthMask, x: f32| m.at(x, 20.0);
    let s = moved.strength.expect("still painted");
    let by = (moved.points[0].0 - mask.pieces()[0].0[0].0, moved.points[0].1 - mask.pieces()[0].0[0].1);
    assert!((s.mask.at(40.0 + by.0, 20.0 + by.1) - at(&mask, 40.0)).abs() < 0.1);
    d.finish_biomes();
    assert!(d.tile().biome_item_counts().0 * 2 > counts.0);

    // Its strength is not the Assembly Kit's.
    let has = |t: &[u8]| t.windows(MASK_ATTR.len()).any(|w| w == MASK_ATTR.as_bytes());
    let wce = d.tile().tscene().save();
    assert!(has(&wce) && !has(&wce_tile::project_files::to_ted(wce).unwrap().0));
}

#[test]
fn a_biome_made_objects_is_the_tiles_and_one_undo_brings_it_back() {
    let (_dir, mut d) = open();
    let into = d.tile().tscene().find_all("LayerInstance")[0];
    let area = d.biome_stroke(None, into, "Pine forest", &[(20.0, 20.0), (60.0, 40.0)], &soft(14.0, false)).unwrap()[0];
    d.finish_biomes();
    let (plants, rocks) = d.tile().biome_item_counts();
    let before = text(&d);
    let trees = d.tile().tscene().find_all("VEGETATION_INSTANCE").len();
    let (layer, n) = d.biome_to_objects(area).unwrap();
    assert_eq!(n, plants + rocks);
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (0, 0), "nothing generated over them");
    let sc = d.tile().tscene();
    assert_eq!((sc.name(layer), sc.find_all("VEGETATION_INSTANCE").len()), ("Pine forest".to_owned(), trees + plants));
    assert_eq!(d.tile().biome_areas().len(), 1, "the area stays, for its textures");
    let elem = d.tile().biome_areas()[0].elem;
    assert!(d.biome_to_objects(elem).is_err());
    d.history_mut().undo();
    assert_eq!(text(&d), before);
    d.finish_biomes();
    assert_eq!(d.tile().biome_item_counts(), (plants, rocks));
}

#[test]
fn a_biome_brush_makes_grows_cuts_and_takes_away_areas() {
    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let original = text(&d);
    let size = d.history().size();
    let line = |x0: f32, x1: f32, z: f32| (0..=20).map(|k| (x0 + (x1 - x0) * k as f32 / 20.0, z)).collect::<Vec<_>>();

    // A new area along a stroke.
    let made = d.biome_stroke(None, layer, "Pine forest", &line(10.0, 50.0, 20.0), &soft(6.0, false)).unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(d.history().size(), size + 1, "one undo entry");
    let areas = d.tile().biome_areas();
    assert_eq!((areas.len(), areas[0].biome.as_str()), (1, "Pine forest"));
    let poly = areas[0].points.clone();
    assert!(wce_tile::biomes::inside(&poly, 30.0, 20.0) && !wce_tile::biomes::inside(&poly, 30.0, 40.0));

    // Grown across: it reaches the new place, and is still one area.
    let a = made[0];
    let grown = d.biome_stroke(Some(a), layer, "", &[(30.0, 28.0)], &soft(6.0, false)).unwrap();
    assert_eq!(grown.len(), 1);
    let poly = &d.tile().biome_areas()[0].points;
    assert!(wce_tile::biomes::inside(poly, 30.0, 32.0) && wce_tile::biomes::inside(poly, 12.0, 20.0));

    // Cut across at x = 20 (bottom to top): two areas of the same biome.
    // Up, down and up again: the brush thins it as it goes.
    let up = (0..=30).map(|k| (20.0, k as f32 * 2.0));
    let cut = up.clone().chain(up.clone().rev()).chain(up).collect::<Vec<_>>();
    let parts = d.biome_stroke(Some(a), layer, "", &cut, &wce_tile::biome_mask::Brush { softness: 0.0, ..soft(6.0, true) }).unwrap();
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert!(d.tile().biome_areas().iter().all(|x| x.biome == "Pine forest"));

    // All taken away from the first: it goes.
    let first = d.tile().biome_areas()[0].elem;
    assert!(d.biome_stroke(Some(first), layer, "", &[(30.0, 25.0); 5], &soft(100.0, true)).unwrap().is_empty());
    assert_eq!(d.tile().biome_areas().len(), 1);

    // Back to the start, one stroke at a time.
    for _ in 0..4 {
        d.history_mut().undo();
    }

    assert_eq!(text(&d), original);
}

#[test]
fn a_new_decal_starts_at_its_own_size() {
    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let unit = d.tile().unit();
    let at = Create::Point(Float3::new(10.0, 0.0, 10.0));
    let scale = |d: &TileDocument, e: usize| d.tile().tscene().get(e, "scale").unwrap();
    let num = |v: f64| wce_tile::ted_scene::format_number(v);

    // The kit's most common size of it (a puddle 5 m across, 10 m along), not the type's 12 x 3 m strip.
    let key = r"rigidmodels\decals\battle\global_terrain_puddle_02.rigid_model_v2";
    assert_eq!(wce_tile::decal_sizes::decal_size(key), Some([5.0, 10.0, 10.0]));
    let puddle = d.create("ProjectedDecalInstance", layer, &at, key).unwrap();
    assert_eq!(scale(&d, puddle), format!("vector({},{},{})", num(5.0 * unit), num(10.0 * unit), num(-10.0 * unit)));

    // One the kit does not place: a square.
    let other = d.create("ProjectedDecalInstance", layer, &at, r"rigidmodels\decals\battle\not_in_the_kit.rigid_model_v2").unwrap();
    assert_eq!(scale(&d, other), format!("vector({},{},{})", num(8.0 * unit), num(10.0 * unit), num(-8.0 * unit)));
}

#[test]
fn a_new_model_has_its_own_size_and_name() {
    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let at = Create::Point(Float3::new(10.0, 0.0, 10.0));
    let mut made = |key: &str| {
        let e = d.create("SIMPLE_MESH_INSTANCE", layer, &at, key).unwrap();
        let sc = d.tile().tscene();
        (sc.name(e).to_owned(), sc.get(e, "scale").unwrap())
    };
    let own = |name: &str| (name.to_owned(), "vector(1,1,1)".to_owned());
    assert_eq!(made("rigidmodels/props/cityprops/3k_cityprop_anvil.rigid_model_v2"), own("3k_cityprop_anvil"));
    assert_eq!(made(r"RigidModels\Props\2h_halberd_basic.wsmodel"), own("2h_halberd_basic"));

    // The kit's usual water plane.
    let water = ("water_plane".to_owned(), "vector(0.07,0.07,0.07)".to_owned());
    assert_eq!(made(r"RigidModels\Buildings\water_plane\water_plane.rigid_model_v2"), water);
}

#[test]
fn a_road_leaves_the_tile_by_the_middle_of_the_edge_its_link_says() {
    let (dir, _) = open();
    let mut p = TileProject::open(dir.path()).unwrap();
    // 2 x 2 cells: a road out of the left edge's lower row and the bottom edge's right column (rows count from +z: y = 1 is z 0..128,
    // y = 2 the row past z = 0); a road that must not be there, a river and a target say nothing.
    let link = |set: &str, x: i32, y: i32, test: &str| {
        format!(
            "<TILE_LINK serialise_version='1' link_set='{set}' x='{x}' y='{y}' base_x='0' base_y='0' is_entry='false' blend_size='64' \
             no_offline_blend='false' test='{test}'><blend_quad/></TILE_LINK>"
        )
    };
    let entry = format!(
        "<TILE serialise_version='3' location='terrain\\tiles\\battle\\test\\2x2' tile_set='test' width='2' height='2'>\
         <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/>\
         <TILE_LINK_TARGETS><TILE_LINK_TARGET serialise_version='1' tile_set='roads' x='1' y='0'/></TILE_LINK_TARGETS><TILE_LINKS>{}{}{}{}{}</TILE_LINKS></TILE>",
        link("roads", -1, 1, "TLT_EQUALS"),
        link("roads_stone", 1, 2, "TLT_EQUALS"),
        link("roads", 2, 0, "TLT_NOT_EQUALS"),
        link("river", 1, -1, "TLT_EQUALS"),
        link("roads", -1, 1, "TLT_EQUALS"),
    );
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.into_bytes()).unwrap());
    (p.info.cells_x, p.info.cells_y) = (2, 2);
    let d = checked(p, None);
    let points = d.tile().road_link_points().iter().map(|q| (q.x, q.z)).collect::<Vec<_>>();
    assert_eq!(points, [(0.0, 64.0), (192.0, 0.0)]);
}

#[test]
fn any_closed_polygon_is_painted_grown_and_cut_in_pieces() {
    use wce_tile_editor::tile_document::area_brush::NewArea;

    let (_dir, mut d) = open();
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    let kind = "NOGO_REGION_POLYGON_INSTANCE";
    let attrs = BTreeMap::from([("name".to_owned(), "Marsh".to_owned())]);
    let before = d.tile().tscene().find_all(kind).len();

    // A stroke on nothing: a new one, of the values asked for.
    let line = (0..8).map(|i| (10.0 + i as f32 * 3.0, 20.0)).collect::<Vec<_>>();
    let new = NewArea { kind, into: layer, key: "", attrs: &attrs };
    let made = d.area_stroke(None, Some(new), &line, 4.0, false).unwrap();
    assert_eq!(made.len(), 1);
    let area = made[0];
    assert_eq!(d.tile().tscene().find_all(kind).len(), before + 1);
    assert_eq!(d.tile().tscene().get(area, "name").as_deref(), Some("Marsh"));
    assert!(d.tile().paintable(area));
    let size = |d: &TileDocument, e: usize| {
        let p = d.tile().polygon_world_points(e);
        let (x0, x1) = p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q.x), hi.max(q.x)));
        x1 - x0
    };
    let wide = size(&d, area);
    assert!(wide > 25.0 && wide < 35.0, "{wide}");

    // Grown along x, then cut across its middle: two pieces, the second a copy of it.
    let more = (0..6).map(|i| (34.0 + i as f32 * 3.0, 20.0)).collect::<Vec<_>>();
    assert_eq!(d.area_stroke(Some(area), None, &more, 4.0, false).unwrap(), [area]);
    assert!(size(&d, area) > wide + 10.0);
    let history = d.history().size();
    let cut = (0..6).map(|i| (27.0, 10.0 + i as f32 * 4.0)).collect::<Vec<_>>();
    let pieces = d.area_stroke(Some(area), None, &cut, 3.0, true).unwrap();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    assert_eq!(d.history().size(), history + 1, "one undo entry");
    assert_eq!(d.tile().tscene().find_all(kind).len(), before + 2);
    assert!(pieces.iter().all(|&p| d.tile().tscene().get(p, "name").as_deref() == Some("Marsh")));

    // Undone: one again.
    d.history_mut().undo();
    assert_eq!(d.tile().tscene().find_all(kind).len(), before + 1);

    // Taking away from nothing: refused.
    assert!(d.area_stroke(None, None, &cut, 3.0, true).is_err());
}

/// `open`'s tile as 2 x 2 cells with a deep river link out of the west edge's upper row (target (0, 0), the rule past it at (-1, 0)) and
/// a shallow one out of the bottom edge's right column (target (1, 1), the rule at (1, 2)).
fn open_with_river_links() -> (tempfile::TempDir, TileDocument) {
    open_with_river_links_and(false)
}

/// [`open_with_river_links`], with a blend map and a ground type map if `maps` (blank: a road lays its terrain on them).
fn open_with_river_links_and(maps: bool) -> (tempfile::TempDir, TileDocument) {
    let (dir, _) = open();
    if maps {
        let (w, h) = (64u32, 64u32);
        let mut bytes = wce_formats::image_containers::TiffFile::ted_header(w, h);
        for _ in 0..w * h {
            let mut px = [0u16; 16];
            px[0] = u16::MAX;
            bytes.extend(px.iter().flat_map(|v| v.to_le_bytes()));
        }

        std::fs::write(dir.path().join("blend_map.tif"), bytes).unwrap();
        let png = wce_formats::png_file::PngFile {
            width: w,
            height: h,
            bit_depth: 8,
            color_type: 2,
            pixels: vec![0; (w * h * 3) as usize],
            pixels_edited: true,
            ..Default::default()
        };
        std::fs::write(dir.path().join("ground_type_map.png"), png.write().unwrap()).unwrap();
    }

    let mut p = TileProject::open(dir.path()).unwrap();
    let link = |set: &str, x: i32, y: i32| {
        format!(
            "<TILE_LINK serialise_version='1' link_set='{set}' x='{x}' y='{y}' base_x='1' base_y='0' is_entry='false' blend_size='64' \
             no_offline_blend='false' test='TLT_EQUALS'><blend_quad/></TILE_LINK>"
        )
    };
    let entry = format!(
        "<TILE serialise_version='3' location='terrain\\tiles\\battle\\test\\2x2' tile_set='test' width='2' height='2'>\
         <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/>\
         <TILE_LINK_TARGETS><TILE_LINK_TARGET serialise_version='1' tile_set='river' x='0' y='0'/>\
         <TILE_LINK_TARGET serialise_version='1' tile_set='river_shallow' x='1' y='1'/></TILE_LINK_TARGETS><TILE_LINKS>{}{}</TILE_LINKS></TILE>",
        link("river", -1, 0),
        link("river_shallow", 1, 2),
    );
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.into_bytes()).unwrap());
    (p.info.cells_x, p.info.cells_y) = (2, 2);
    p.info.found = true;
    (dir, checked(p, None))
}

#[test]
fn a_river_snaps_to_its_links_whole_and_the_ground_there_takes_the_connection() {
    let (_dir, mut d) = open_with_river_links();
    let links = d.tile().river_link_points();
    let summary = links
        .iter()
        .map(|l| (l.cell, l.connection.name, (l.on_edge.x, l.on_edge.z), (l.snapped.x, l.snapped.z), l.inward))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [((0, 0), "river", (0.0, 192.0), (-6.0, 192.0), [1.0, 0.0]), ((1, 1), "river_shallow", (192.0, 0.0), (192.0, -6.0), [0.0, 1.0])]
    );

    // Drawn from one link to the other, with a point between.
    let graph = d.tile().tscene().scene_graph().unwrap();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let line =
        vec![Float3::new(-6.0, y(&d, 0.0, 192.0), 192.0), Float3::new(100.0, 0.0, 120.0), Float3::new(192.0, y(&d, 192.0, 0.0), -6.0)];
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    // The joins alone (its own bed is another test's).
    d.set_attribute(r, "wce_bed", "0");
    let away = (y(&d, 160.0, 160.0), y(&d, 10.0, 40.0));
    assert_eq!(d.snap_river_to_links(r).unwrap(), 2);
    let world = d.tile().polygon_world_points(r);
    let (first, last) = (world[0], world[2]);
    // The connections' water is the game's (-6.2, 0.42 in its units): the editor's metres are half.
    assert!((first.x + 6.0).abs() < 1e-3 && (first.z - 192.0).abs() < 1e-3 && (first.y + 3.1).abs() < 1e-3, "{first:?}");
    assert!((last.x - 192.0).abs() < 1e-3 && (last.z + 6.0).abs() < 1e-3 && (last.y - 0.21).abs() < 1e-3, "{last:?}");
    let sc = d.tile().tscene();
    let points = sc.polygon_points(r);
    let attr = |p: usize, n: &str| sc.get(p, n).unwrap_or_default();
    assert_eq!((attr(points[0], "wce_link"), attr(points[2], "wce_link")), ("0,0".to_owned(), "1,1".to_owned()));
    // The file's width 45 (the kit's), the point's 90 (today's TEd writes half of it).
    assert_eq!((attr(points[0], "width"), attr(points[2], "width")), ("90".to_owned(), "90".to_owned()));
    assert_eq!(sc.get(r, "wce_river_id").as_deref(), Some("1"));

    // What the game reads: the river's file has the kit's connection (water -6.2 and width 45 at the deep link, 0.42 at the shallow one).
    let factors = wce_tile::river_files::Factors::of(sc, r, None);
    let file = String::from_utf8(wce_tile::river_files::river_file(sc, r, factors, false)).unwrap();
    let pts = wce_tile_editor::tile_document::river_links::file_points(&file);
    let (f0, f1) = (pts[0], pts[pts.len() - 1]);
    assert!((f0[1] + 6.2).abs() < 1e-3 && (f0[3] - 45.0).abs() < 1e-3, "{f0:?}");
    assert!((f1[1] - 0.42).abs() < 1e-3 && (f0[0] + 6.0).abs() < 1e-3, "{f1:?}");

    // The first end's handle goes square into the tile.
    let s = wce_tile::splines::read(sc, r);
    let out = s[0].control_out - s[0].position;
    assert!(out.x > 1.0 && out.z.abs() < 1e-6 && out.y.abs() < 1e-6, "{out:?}");

    // Snapping again changes nothing (no undo entry); the ground at both links becomes the connection's, away from them it stays.
    let entries = d.history().position();
    assert_eq!(d.snap_river_to_links(r).unwrap(), 0);
    assert_eq!(d.history().position(), entries);
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 4.0, 192.0) + 5.95).abs() < 0.1, "deep bed: {}", y(&d, 4.0, 192.0));
    assert!((y(&d, 8.0, 192.0 + 40.0) + 0.6).abs() < 0.15, "deep bank: {}", y(&d, 8.0, 192.0 + 40.0));
    assert!((y(&d, 192.0, 4.0) + 0.5).abs() < 0.1, "shallow bed: {}", y(&d, 192.0, 4.0));
    assert_eq!((y(&d, 160.0, 160.0), y(&d, 10.0, 40.0)), away, "away from the links");

    // Undone, the river is as drawn and its layer goes.
    d.history_mut().undo();
    d.tile_mut().finish_road_jobs();
    let sc = d.tile().tscene();
    assert_eq!(sc.get(sc.polygon_points(r)[0], "wce_link"), None);
    assert!((y(&d, 4.0, 192.0) + 5.95).abs() > 1.0, "the ground back: {}", y(&d, 4.0, 192.0));
    d.history_mut().redo();

    // An end dragged off its link loses the mark (and its join).
    d.polygon_point(r, "move", 0, Float3::new(40.0, 0.0, 150.0), 7).unwrap();
    d.snap_river_to_links(r).unwrap();
    let sc = d.tile().tscene();
    assert_eq!(sc.get(sc.polygon_points(r)[0], "wce_link").as_deref(), Some(""));
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 4.0, 192.0) + 5.95).abs() > 1.0, "the west join gone: {}", y(&d, 4.0, 192.0));
    assert!((y(&d, 192.0, 4.0) + 0.5).abs() < 0.1, "the shallow join stays: {}", y(&d, 192.0, 4.0));
}

#[test]
fn river_link_problems_come_with_their_fixes_and_the_seams_are_checked_against_the_neighbours() {
    use wce_tile_editor::tile_document::river_links::{NeighbourEnd, RiverFix};

    let (_dir, mut d) = open_with_river_links();
    // No river yet: both targets want one, drawn from their links.
    let p = d.river_link_problems();
    assert_eq!(p.len(), 2);
    assert!(matches!(p[0].fix, Some(RiverFix::DrawFrom { at }) if (at.x + 6.0).abs() < 1e-3 && (at.z - 192.0).abs() < 1e-3));

    // A river from the west link out of the east edge's upper row (no link there): the fix adds one.
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line = vec![Float3::new(-6.0, 0.0, 192.0), Float3::new(262.0, -6.2, 192.0)];
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.snap_river_to_links(r).unwrap();
    let p = d.river_link_problems();
    let fix = p.iter().find_map(|p| p.fix.clone().filter(|f| matches!(f, RiverFix::AddLink { .. }))).expect("an add-link fix");
    assert_eq!(fix, RiverFix::AddLink { cell: (1, 0), past: (2, 0), set: "river" });
    let RiverFix::AddLink { cell, past, set } = fix else { unreachable!() };
    d.add_river_link(cell, past, set).unwrap();
    assert!(d.river_link_problems().iter().all(|p| !matches!(p.fix, Some(RiverFix::AddLink { .. }))));
    assert!(d.tile().river_link_points().iter().any(|l| l.cell == (1, 0) && l.inward == [-1.0, 0.0]));

    // The seams: a neighbour's river 20 m along the edge, 2 m higher and 15 m narrower than the west end.
    let n = NeighbourEnd { at: Float3::new(6.0, -4.2, 212.0), width: 30.0 };
    let point_width = |d: &TileDocument| {
        let sc = d.tile().tscene();
        sc.get(sc.polygon_points(r)[0], "width").unwrap_or_default()
    };
    let seams = d.river_seam_problems(&[n]);
    let west = seams.iter().find(|p| p.message.contains("(0, 0)")).expect("the west seam");
    let Some(RiverFix::MatchNeighbour { river, point, at, width }) = west.fix.clone() else { panic!("{west:?}") };
    assert_eq!((river, point, width), (r, 0, 30.0));
    d.match_river_end(river, point, at, width).unwrap();
    let first = d.tile().polygon_world_points(r)[0];
    assert!((first.x + 6.0).abs() < 1e-3 && (first.z - 212.0).abs() < 1e-3 && (first.y + 4.2).abs() < 1e-3, "{first:?}");
    assert_eq!(point_width(&d), "60", "the file's 30");
    let seams = d.river_seam_problems(&[n]);
    assert!(seams.iter().all(|p| !p.message.contains("(0, 0)")), "{seams:?}");
    assert!(seams.iter().any(|p| p.message.contains("(1, 0)") && p.message.contains("no river")), "the east link has no neighbour");
}

#[test]
fn a_drawn_river_cuts_its_bed_under_its_water_and_the_kits_do_not() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    // Across the middle, away from the links.
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    let ground = y(&d, 130.0, 128.0);
    let far = y(&d, 130.0, 240.0);
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    let sc = d.tile().tscene();
    assert_eq!((sc.get(r, "wce_bed").as_deref(), sc.get(r, "wce_river_id").is_some()), (Some("1"), true));
    let water = d.tile().polygon_world_points(r)[0].y;
    assert!((water - (a.y - 2.0)).abs() < 1e-3, "drawn 2 m under the ground: {water} against {}", a.y);

    d.tile_mut().finish_road_jobs();
    let bed = y(&d, 130.0, 128.0);
    let width = 45.0f64; // the template's 90, its file's 45
    // The default depth is the game's units: the editor's metres are half.
    let depth = wce_tile::river_bed::BedSettings::default_depth(width) as f32 / 2.0;
    let water_mid = (a.y + b.y) * 0.5 - 2.0;
    assert!(
        bed < ground - 2.0 && (bed - (water_mid - depth)).abs() < 0.6,
        "the bed: {bed}, ground {ground}, water {water_mid}, depth {depth}"
    );
    assert_eq!(y(&d, 130.0, 240.0), far, "far from it");

    // Off: the ground comes back (the layer goes, nothing joins).
    d.set_attribute(r, "wce_bed", "0");
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 130.0, 128.0) - ground).abs() < 1e-3);
    d.history_mut().undo();
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 130.0, 128.0) - bed).abs() < 1e-3, "undo cuts it again");
}

#[test]
fn a_rivers_bed_is_painted_with_its_texture_where_it_was_cut() {
    let (_dir, mut d) = open_with_blend();
    d.tile_mut().load_blend().unwrap();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(ex * 0.3, 0.0, ez * 0.5), Float3::new(ex * 0.8, 0.0, ez * 0.5));
    let line = vec![Float3::new(a.x, y(&d, a.x, a.z), a.z), Float3::new(b.x, y(&d, b.x, b.z), b.z)];
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.set_attribute(r, "wce_bed_texture", "6");
    d.tile_mut().finish_road_jobs();

    // The blend map's pixel under the river's middle, and one far from it.
    let bf = d.project().blend.as_ref().unwrap();
    let (bw, bh) = (bf.width(), bf.height());
    let border = d.project().border_m() as f32;
    let px = |x: f32, z: f32| {
        let (u, v) = ((x + border) / (ex + 2.0 * border) * bw as f32, (z + border) / (ez + 2.0 * border) * bh as f32);
        bf.pixel(u as u32, v as u32).to_vec()
    };
    let mid = px((a.x + b.x) * 0.5, a.z);
    assert!(mid[6] > 60000, "the bed's texture under the river: {mid:?}");
    let far = px((a.x + b.x) * 0.5, ez * 0.05);
    assert_eq!(far[6], 0, "far from it: {far:?}");

    // None: the bed keeps the ground's textures.
    d.set_attribute(r, "wce_bed_texture", "none");
    d.tile_mut().finish_road_jobs();
    let bf = d.project().blend.as_ref().unwrap();
    let (u, v) = (((a.x + b.x) * 0.5 + border) / (ex + 2.0 * border) * bw as f32, (a.z + border) / (ez + 2.0 * border) * bh as f32);
    assert_eq!(bf.pixel(u as u32, v as u32)[6], 0);
}

#[test]
fn only_a_three_kingdoms_battle_river_warns_about_a_vertical_segment() {
    let scene = TED.replace(
        "<AI_HINT_POLYGON_INSTANCE",
        r#"<SplineRiverInstance name="Waterfall" position="vector(20,0,20)" orientation="euler(0,0,0)">
                <points>
                    <point position="0,0,0" width="10"/>
                    <point position="20,0,0" controlIn="16,0,0" controlOut="20,0,0" width="10"/>
                    <point position="20,0,0" controlIn="20,0,0" controlOut="24,0,0" width="12"/>
                    <point position="40,0,0" width="12"/>
                </points>
            </SplineRiverInstance>
            <AI_HINT_POLYGON_INSTANCE"#,
    );
    let warnings = |d: &TileDocument| {
        d.river_water_problems().into_iter().filter(|p| p.message.contains("vertical river segment")).collect::<Vec<_>>()
    };
    for (kind, tk) in [("battle", true), ("battle", false), ("campaign", true)] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("terrain/tiles").join(kind).join("river/aa");
        std::fs::create_dir_all(&dir).unwrap();
        if tk {
            std::fs::create_dir(dir.join(wce_tile::project_files::TK_OBJECTS_DIR)).unwrap();
        }
        std::fs::write(dir.join("tile.ted"), &scene).unwrap();
        let mut d = checked(TileProject::open(&dir).unwrap(), None);
        let r = d.tile().tscene().find_all("SplineRiverInstance")[0];
        assert!(warnings(&d).is_empty(), "same height with different widths");
        d.set_river_heights(r, &[(2, 3.0)], "Raise point", 1).unwrap();
        let problems = warnings(&d);
        if !tk || kind == "campaign" {
            assert!(problems.is_empty(), "{problems:?}");
            continue;
        }

        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].elem, Some(r));
        assert!(problems[0].message.contains("points 1 and 2") && problems[0].fix.is_none());
        d.history_mut().undo();
        assert!(warnings(&d).is_empty());
        d.history_mut().redo();
        assert_eq!(warnings(&d).len(), 1);
        assert!(d.set_point_attribute(r, 2, "controlIn", "20,6,4"));
        assert!(warnings(&d).is_empty(), "the handle takes the curve away from the shared X and Z");
    }
}

#[test]
fn a_rivers_water_is_checked_against_the_ground() {
    use wce_tile_editor::tile_document::river_links::RiverFix;

    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    // Drawn on the ground, no bed: buried where the ground rises over its water (2 m under where it was drawn), the fix cuts its bed.
    let (a, b) = (Float3::new(40.0, y(&d, 40.0, 100.0), 100.0), Float3::new(220.0, y(&d, 220.0, 100.0), 100.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.set_attribute(r, "wce_bed", "0");
    d.tile_mut().finish_road_jobs();
    let p = d.river_water_problems();
    let buried = p.iter().find(|p| p.message.contains("vanishes")).unwrap_or_else(|| panic!("{p:?}"));
    assert_eq!(buried.fix, Some(RiverFix::CutBed { river: r }));
    d.cut_river_bed(r);
    d.tile_mut().finish_road_jobs();
    assert!(d.river_water_problems().iter().all(|p| !p.message.contains("vanishes")), "{:?}", d.river_water_problems());

    // Lifted 30 m into the air: its water floats over the ground.
    let pts = d.tile().tscene().polygon_points(r).len();
    for i in 0..pts {
        let at = d.tile().polygon_world_points(r)[i];
        d.polygon_point(r, "move", i, Float3::new(at.x, at.y + 30.0, at.z), 100 + i as u64).unwrap();
    }

    let at = d.tile().polygon_world_points(r)[0];
    assert!(at.y > y(&d, at.x, at.z) + 20.0, "lifted: {at:?}");
    d.tile_mut().finish_road_jobs();
    assert!(d.river_water_problems().iter().any(|p| p.message.contains("floats")), "{:?}", d.river_water_problems());
}

#[test]
fn a_rivers_profile_is_edited_made_downhill_and_ramped() {
    let (_dir, mut d) = open_with_river_links();
    let graph = d.tile().tscene().scene_graph().unwrap();
    // From the west link to the shallow one at the bottom, with two points between.
    let line =
        vec![Float3::new(-6.0, 0.0, 192.0), Float3::new(80.0, 0.0, 150.0), Float3::new(150.0, 0.0, 80.0), Float3::new(192.0, 0.0, -6.0)];
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.snap_river_to_links(r).unwrap();
    let p = d.river_profile(r).unwrap();
    assert_eq!(p.points.len(), 4);
    assert!(p.points[0].locked && p.points[3].locked && !p.points[1].locked);
    assert!(p.length > 250.0 && p.points.windows(2).all(|w| w[0].along < w[1].along), "{p:?}");
    assert!((p.points[0].water + 3.1).abs() < 1e-3 && (p.points[3].water - 0.21).abs() < 1e-3);

    // A point lifted: one entry for a gesture's steps.
    let before = d.history().position();
    d.set_river_heights(r, &[(1, 3.0)], "Move river point height", 77).unwrap();
    d.set_river_heights(r, &[(1, 5.0)], "Move river point height", 77).unwrap();
    assert_eq!(d.history().position(), before + 1);
    assert!((d.river_profile(r).unwrap().points[1].water - 5.0).abs() < 1e-3);

    // Downhill from the higher end (the shallow link) to the lower (the deep one): the points between them, in order.
    assert!(d.make_river_downhill(r).unwrap() >= 1);
    let w = d.river_profile(r).unwrap().points.iter().map(|q| q.water).collect::<Vec<_>>();
    assert!(w.windows(2).all(|p| p[1] >= p[0] - 1e-6), "rising towards the higher end: {w:?}");
    assert!((w[0] + 3.1).abs() < 1e-3 && (w[3] - 0.21).abs() < 1e-3, "the links keep theirs: {w:?}");

    // Widths ramped from 45 to 20 (the file's), the points' twice that.
    d.ramp_river(r, "width", 0, 3, 45.0, 20.0).unwrap();
    let sc = d.tile().tscene();
    let widths = sc.polygon_points(r).iter().map(|&p| sc.get(p, "width").unwrap().parse::<f64>().unwrap()).collect::<Vec<_>>();
    assert_eq!((widths[0], widths[3]), (90.0, 40.0));
    assert!(widths[1] < 90.0 && widths[1] > widths[2] && widths[2] > 40.0, "{widths:?}");
}

#[test]
fn rivers_split_join_and_take_a_tributary() {
    let (_dir, mut d) = open_with_river_links();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line =
        vec![Float3::new(20.0, 0.0, 128.0), Float3::new(80.0, 1.0, 128.0), Float3::new(140.0, 2.0, 128.0), Float3::new(200.0, 3.0, 128.0)];
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    let world = |d: &TileDocument, e: usize| d.tile().polygon_world_points(e);
    let before = world(&d, r);
    let rivers = |d: &TileDocument| d.tile().tscene().find_all("SplineRiverInstance").len();

    // Split at point 2: points 0..=2 and 2..=3, the same places.
    let entries = d.history().position();
    let copy = d.split_river(r, 2).unwrap();
    assert_eq!(d.history().position(), entries + 1);
    assert_eq!(rivers(&d), 2);
    let sc = d.tile().tscene();
    let copy = sc.find_all("SplineRiverInstance").into_iter().find(|&e| e != r).unwrap_or(copy);
    let (a, b) = (world(&d, r), world(&d, copy));
    assert_eq!((a.len(), b.len()), (3, 2));
    assert!(
        wce_foundation::math::length(a[2] - before[2]) < 1e-3
            && wce_foundation::math::length(b[0] - before[2]) < 1e-3
            && wce_foundation::math::length(b[1] - before[3]) < 1e-3,
        "{a:?} {b:?}"
    );
    assert_ne!(sc.get(copy, "wce_river_id"), sc.get(r, "wce_river_id"));

    // Joined back: the same four points (the shared one once).
    d.join_rivers(r, copy).unwrap();
    assert_eq!(rivers(&d), 1);
    let r = d.tile().tscene().find_all("SplineRiverInstance")[0];
    let joined = world(&d, r);
    assert_eq!(joined.len(), 4);
    for (p, q) in joined.iter().zip(&before) {
        assert!(wce_foundation::math::length(*p - *q) < 1e-3, "{joined:?} against {before:?}");
    }

    // Split again and joined the other way round (the later river first): turned round, the same places backwards.
    d.split_river(r, 2).unwrap();
    let sc = d.tile().tscene();
    let all = sc.find_all("SplineRiverInstance");
    d.join_rivers(all[1], all[0]).unwrap();
    assert_eq!(rivers(&d), 1);
    let r2 = d.tile().tscene().find_all("SplineRiverInstance")[0];
    let back = world(&d, r2);
    assert_eq!(back.len(), 4);
    for (p, q) in back.iter().zip(before.iter().rev()) {
        assert!(wce_foundation::math::length(*p - *q) < 1e-3, "{back:?} against {before:?} backwards");
    }

    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(world(&d, r), joined, "undone twice: as joined the first time");

    // A tributary: an end on the river's middle line goes to its water.
    let on = d.river_join_point(Float3::new(110.0, 0.0, 135.0), None).expect("within the river");
    assert!((on.z - 128.0).abs() < 1e-3 && (on.x - 110.0).abs() < 1e-3, "{on:?}");
    let graph = d.tile().tscene().scene_graph().unwrap();
    let t = d
        .create("SplineRiverInstance", graph, &Create::Line(vec![Float3::new(110.0, 5.0, 230.0), Float3::new(on.x, 5.0, on.z)]), "")
        .unwrap();
    assert!(d.settle_river_on_rivers(t).unwrap());
    let end = *world(&d, t).last().unwrap();
    assert!((end.y - on.y).abs() < 1e-3, "at the main river's water: {end:?} against {on:?}");
}

#[test]
fn a_ford_raises_a_rivers_bed_to_a_wading_depth() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    // Level water (the test tile's ground is a steep ramp).
    let level = y(&d, 130.0, 128.0);
    let (a, b) = (Float3::new(30.0, level, 128.0), Float3::new(230.0, level, 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.set_attribute(r, "width", "90");
    d.tile_mut().finish_road_jobs();
    let deep = y(&d, 130.0, 128.0);
    let water = d.river_profile(r).unwrap();
    let mid = water.samples.iter().min_by(|p, q| (p.x - 130.0).abs().total_cmp(&(q.x - 130.0).abs())).unwrap().water as f32;

    // A ford in the middle: the bed there a quarter metre under the water (the kit's), the river's own bed away from it.
    d.add_river_ford(r, 100.0, 40.0);
    d.tile_mut().finish_road_jobs();
    let ford = y(&d, 130.0, 128.0);
    assert!((ford - (mid - 0.25)).abs() < 0.15, "the ford's bed: {ford} under water {mid}");
    assert!(ford > deep + 1.0, "raised from the river's bed {deep}");
    assert!((y(&d, 45.0, 128.0) - y(&d, 45.0, 128.0)).abs() < 1e-6);

    // On a river that cuts no bed: the ford alone (the ground away from it as it was).
    d.set_attribute(r, "wce_bed", "0");
    d.tile_mut().finish_road_jobs();
    let away = y(&d, 45.0, 128.0);
    let (_d2, d2) = open_with_river_links();
    assert!((away - d2.tile().terrain_height(45.0, 128.0)).abs() < 1e-3, "away from the ford: {away}");
    assert!((y(&d, 130.0, 128.0) - (mid - 0.25)).abs() < 0.3, "the ford still: {}", y(&d, 130.0, 128.0));
}

#[test]
fn a_lake_is_a_water_plane_over_its_outline_with_a_basin() {
    use wce_tile_editor::tile_document::lakes::{WATER_PLANE_X, WATER_PLANE_Z};

    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let outline = [(60.0, 60.0), (160.0, 60.0), (160.0, 140.0), (60.0, 140.0)].map(|(x, z)| Float3::new(x, y(&d, x, z), z));
    let level = d.lake_level(&outline).unwrap();
    let low = outline.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    assert!(level < low && level > low - 1.0, "under the outline's lowest ground: {level} against {low}");

    let lake = d.create_lake(graph, &outline, None).unwrap();
    let sc = d.tile().tscene();
    assert_eq!(sc.get(lake, "surface_mode").as_deref(), Some("MSM_FREEFORM"));
    assert!((d.lake_water(lake) - level).abs() < 1e-3);
    // The plane's model, scaled and placed, covers the outline and 8 m round it (scene units are twice the metres).
    let scale = wce_tile::ted_scene::parse_vec3(&sc.get(lake, "scale").unwrap(), "vector").unwrap();
    let at = d.tile().world_position(lake);
    let (x0, x1) = (at.x as f64 + WATER_PLANE_X[0] * scale.x / 2.0, at.x as f64 + WATER_PLANE_X[1] * scale.x / 2.0);
    let (z0, z1) = (at.z as f64 + WATER_PLANE_Z[0] * scale.z / 2.0, at.z as f64 + WATER_PLANE_Z[1] * scale.z / 2.0);
    assert!(
        (x0 - 52.0).abs() < 1e-3 && (x1 - 168.0).abs() < 1e-3 && (z0 - 52.0).abs() < 1e-3 && (z1 - 148.0).abs() < 1e-3,
        "{x0} {x1} {z0} {z1}"
    );

    // The water moves; a basin is dug inside the outline only, its middle at the depth.
    let g = d.next_gesture();
    d.set_lake_water(lake, level - 0.5, g).unwrap();
    assert!((d.lake_water(lake) - (level - 0.5)).abs() < 1e-3);
    let (mid, out) = (y(&d, 110.0, 100.0), y(&d, 200.0, 100.0));
    d.set_attribute(lake, "wce_lake_basin", "3");
    d.tile_mut().finish_road_jobs();
    let dug = y(&d, 110.0, 100.0);
    assert!((dug - (level - 0.5 - 3.0)).abs() < 0.2 || dug < mid, "dug: {dug} (was {mid})");
    assert!((dug - (level - 3.5)).abs() < 0.2, "at the depth under the water: {dug}");
    assert_eq!(y(&d, 200.0, 100.0), out, "outside it");

    // Raised over its shore, it spills past its outline (on the test tile's slope) and the fix lowers it back.
    let g = d.next_gesture();
    d.set_lake_water(lake, low + 5.0, g).unwrap();
    let p = d.river_water_problems();
    let spill = p.iter().find(|p| p.elem == Some(lake)).unwrap_or_else(|| panic!("{p:?}"));
    assert!(matches!(spill.fix, Some(wce_tile_editor::tile_document::river_links::RiverFix::LakeLevel { .. })));
}

/// A lake's ground types go only where its water covers the ground: deep over its dug basin, shallow at its edge, none on the dry ground
/// its plane spans past the outline nor anywhere off its plane.
#[test]
fn a_lakes_water_ground_types_lie_only_where_the_ground_is_under_its_water() {
    let (_dir, mut d) = open_with_river_links_and(true);
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let outline = [(60.0, 60.0), (160.0, 60.0), (160.0, 140.0), (60.0, 140.0)].map(|(x, z)| Float3::new(x, y(&d, x, z), z));
    let lake = d.create_lake(graph, &outline, None).unwrap();
    d.set_attribute(lake, "wce_lake_basin", "3");
    d.tile_mut().finish_road_jobs();
    let water = d.lake_water(lake);
    let colour = |name: &str| wce_tile::ground_types::GROUND_TYPES.iter().find(|t| t.0 == name).unwrap().1;
    let (deep, shallow) = (colour("deep water"), colour("shallow water"));
    let p = d.project();
    let g = p.ground.as_ref().unwrap();
    let border = p.border_m();
    let (ppx, ppz) = (f64::from(g.width()) / (p.extent_x() + 2.0 * border), f64::from(g.height()) / (p.extent_z() + 2.0 * border));
    let (hx, hz) = ((0.5 / ppx) as f32, (0.5 / ppz) as f32);
    let mut counts = (0, 0);
    for py in 0..g.height() {
        for px in 0..g.width() {
            let (x, z) = (((f64::from(px) + 0.5) / ppx - border) as f32, ((f64::from(py) + 0.5) / ppz - border) as f32);
            let c = g.rgb(px, py);
            if c != deep && c != shallow {
                continue;
            }

            let lowest = [(0.0, 0.0), (-hx, -hz), (hx, -hz), (-hx, hz), (hx, hz)]
                .iter()
                .map(|(ox, oz)| y(&d, x + ox, z + oz))
                .fold(f32::INFINITY, f32::min);
            assert!(water > lowest - 0.05, "{c:?} at ({x}, {z}): all the ground ({lowest} up) over the water {water}");
            assert!((52.0 - hx..=168.0 + hx).contains(&x) && (52.0 - hz..=148.0 + hz).contains(&z), "{c:?} off the plane at ({x}, {z})");
            if c == deep {
                counts.0 += 1;
            } else {
                counts.1 += 1;
            }
        }
    }

    assert!(counts.0 > 0, "deep over its basin: {counts:?}");
    let mid = g.rgb(((110.0 + border) * ppx) as u32, ((100.0 + border) * ppz) as u32);
    assert_eq!(mid, deep, "its middle, 3 m under");
}

/// A lake painted with the area brush: a water plane over the stroke's outline; a second stroke grows it (the plane follows), its water
/// where it was; a stroke taking away cuts it.
#[test]
fn a_lake_is_painted_with_the_area_brush() {
    use std::collections::BTreeMap;
    use wce_tile_editor::tile_document::LAKE;
    use wce_tile_editor::tile_document::area_brush::NewArea;
    use wce_tile_editor::tile_document::lakes::OUTLINE_ATTR;

    let (_dir, mut d) = open_with_river_links();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let attrs = BTreeMap::new();
    let new = NewArea { kind: LAKE, into: graph, key: "", attrs: &attrs };
    let lake = d.area_stroke(None, Some(new), &[(100.0, 100.0), (120.0, 100.0)], 15.0, false).unwrap()[0];
    let t = d.tile();
    assert!(t.is_lake(lake) && t.paintable(lake), "a water plane with an outline");
    let width = |d: &TileDocument| {
        let o = d.tile().area_outline(lake);
        o.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max) - o.iter().map(|p| p.0).fold(f32::INFINITY, f32::min)
    };
    let (w0, water, at) = (width(&d), d.lake_water(lake), d.tile().world_position(lake));
    assert!((w0 - 50.0).abs() < 4.0, "the stroke's width: {w0}");

    // Overlapping it (a stroke that only touches its edge may leave a sliver between them).
    let grown = d.area_stroke(Some(lake), None, &[(130.0, 100.0), (150.0, 100.0), (170.0, 100.0)], 15.0, false).unwrap();
    assert_eq!(grown, vec![lake]);
    assert!(width(&d) > w0 + 40.0, "grown: {}", width(&d));
    assert!(
        (d.lake_water(lake) - water).abs() < 1e-4,
        "its water stays: {} against {water}, at {:?} against {at:?}",
        d.lake_water(lake),
        d.tile().world_position(lake)
    );
    assert!(d.tile().world_position(lake).x != at.x, "its plane follows its outline");
    assert!(d.tile().tscene().get(lake, OUTLINE_ATTR).is_some());

    // Cut through its middle: two lakes, each with its own id.
    let pieces = d
        .area_stroke(
            Some(lake),
            None,
            &[(135.0, 70.0), (135.0, 80.0), (135.0, 90.0), (135.0, 100.0), (135.0, 110.0), (135.0, 120.0), (135.0, 130.0)],
            12.0,
            true,
        )
        .unwrap();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let id = |e: usize| d.tile().tscene().get(e, "wce_river_id");
    assert_ne!(id(pieces[0]), id(pieces[1]));
}

/// A river's terrain patch: on for a river the editor draws, off for one without the mark (the kit's, a river used for its water alone),
/// whose ground stays as it is even with a bed and joined to a link; the Inspector's toggle turns it on and off.
#[test]
fn a_rivers_terrain_patch_is_on_for_the_editors_rivers_only() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    let ground = y(&d, 130.0, 128.0);
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    assert_eq!(d.tile().tscene().get(r, "wce_river_patch").as_deref(), Some("1"), "on for a drawn river");
    d.tile_mut().finish_road_jobs();
    let bed = y(&d, 130.0, 128.0);
    assert!(bed < ground - 2.0, "cut: {bed} against {ground}");

    // Off: its water alone, the ground as it was.
    d.set_attribute(r, "wce_river_patch", "0");
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 130.0, 128.0) - ground).abs() < 1e-3, "off: the ground back");

    // A river without the mark (as the kit's): off, whatever its bed says.
    d.set_attribute(r, "wce_river_patch", "");
    d.set_attribute(r, "wce_bed", "");
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 130.0, 128.0) - ground).abs() < 1e-3, "unmarked: left as it is");

    // Turned on again: cut again.
    d.set_attribute(r, "wce_river_patch", "1");
    d.set_attribute(r, "wce_bed", "1");
    d.tile_mut().finish_road_jobs();
    assert!((y(&d, 130.0, 128.0) - bed).abs() < 1e-3);
}

/// A river is picked by a click on its water, as a polygon by a click inside it.
#[test]
fn a_river_is_picked_by_a_click_on_its_water() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    let t = d.tile();
    // 45 m wide: 15 m off its middle line is on its water, 30 m off is past it.
    assert_eq!(t.pick_polygon(Float3::new(130.0, 0.0, 143.0), 1.0), Some(r));
    assert_eq!(t.pick_polygon(Float3::new(130.0, 0.0, 158.0), 1.0), None);
}

/// A river the editor draws has a shore: reeds and stones by its water, thicker when asked, none when turned off.
#[test]
fn a_drawn_river_has_reeds_and_stones_along_its_shore() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    assert_eq!(d.tile().tscene().get(r, "wce_shores").as_deref(), Some("1"), "on for a drawn river");
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let (reeds, stones) = d.tile().shore_counts();
    assert!(reeds > 0 && stones > 0, "{reeds} reeds, {stones} stones");

    d.set_attribute(r, "wce_shore_reeds", "thick");
    d.finish_shores();
    assert!(d.tile().shore_counts().0 > reeds, "thicker: {:?}", d.tile().shore_counts());

    // In the game: BOB keeps a placed plant only inside a vegetation exclusion polygon, so an export puts the reeds in some.
    let text = d.text_for_export(false).unwrap();
    let scene = wce_tile::ted_scene::TedScene::parse_any(text).unwrap();
    let reeds_in = scene.find_all("VEGETATION_INSTANCE").len();
    assert!(reeds_in >= d.tile().shore_counts().0, "{reeds_in} plants exported");
    let left_out = wce_tile::vegetation::trees_outside_exclusions(&scene);
    assert!(left_out.is_empty(), "{} of {reeds_in} reeds left out of the game", left_out.len());
    let polys = scene.find_all("VegetationExclusionPolygonInstance").len();
    assert!(polys > 0 && polys < reeds_in, "{polys} polygons for {reeds_in} reeds");

    d.set_attribute(r, "wce_shores", "0");
    d.finish_shores();
    assert_eq!(d.tile().shore_counts(), (0, 0), "off");
}

/// The files of a game whose pieces for what the editor lays by itself are not known (`GameFeatures::piece_tables`).
struct NoPieces;

impl wce_vfs::files::Files for NoPieces {
    fn read(&self, _: &str) -> Result<Vec<u8>, String> {
        Err("no such file".to_owned())
    }

    fn exists(&self, _: &str) -> bool {
        false
    }

    fn list(&self, _: &str, _: &str) -> Vec<String> {
        vec![]
    }

    fn game(&self) -> Option<&wce_foundation::game::GameProfile> {
        Some(&wce_foundation::game::GameProfile::THREE_KINGDOMS)
    }
}

/// A river drawn in such a game has no shore, also where its attribute says so (a tile of another game's), and its export adds nothing of
/// another game's; a lake can't be made.
#[test]
fn no_pieces_of_another_game_are_laid_in_one_whose_own_are_not_known() {
    let with_river = |files: Option<std::sync::Arc<dyn wce_vfs::files::Files>>| {
        let (dir, _) = open();
        let mut d = checked(TileProject::open(dir.path()).unwrap(), files);
        let graph = d.tile().tscene().scene_graph().unwrap();
        let line = [(20.0, 60.0), (100.0, 60.0)].map(|(x, z)| Float3::new(x, d.tile().terrain_height(x, z), z));
        let river = d.create("SplineRiverInstance", graph, &Create::Line(line.to_vec()), "").unwrap();
        d.tile_mut().finish_road_jobs();
        d.finish_shores();
        (dir, d, river)
    };
    let (_dir, d, _) = with_river(None);
    assert_ne!(d.tile().shore_counts(), (0, 0), "a game whose pieces are known");

    let (_dir, mut d, river) = with_river(Some(std::sync::Arc::new(NoPieces)));
    assert_eq!(d.tile().tscene().get(river, "wce_shores").as_deref(), Some("0"));
    d.set_attribute(river, "wce_shores", "1");
    d.finish_shores();
    assert_eq!(d.tile().shore_counts(), (0, 0));

    let exported = wce_tile::ted_scene::TedScene::parse_any(d.text_for_export(false).unwrap()).unwrap();
    for kind in ["BUILDING_INSTANCE", "VEGETATION_INSTANCE", "ProjectedDecalInstance", "SIMPLE_MESH_INSTANCE", "VFXInstance"] {
        assert_eq!(exported.find_all(kind).len(), d.tile().tscene().find_all(kind).len(), "{kind}");
    }

    let graph = d.tile().tscene().scene_graph().unwrap();
    let outline = [(20.0, 20.0), (60.0, 20.0), (60.0, 50.0)].map(|(x, z)| Float3::new(x, 0.0, z));
    assert!(d.create_lake(graph, &outline, None).is_err());
}

/// Each water's shore is made from its own inputs (docs/plans/shore_biomes.md, step 4): a river drawn elsewhere, and an edit of it,
/// leave the first river's shore as it was (not made again).
#[test]
fn an_edit_away_from_a_river_leaves_its_shore() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 180.0), 180.0), Float3::new(200.0, y(&d, 200.0, 180.0), 180.0));
    d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let first = d.tile().shore_parts_made();
    assert_eq!(first.len(), 1, "{first:?}");

    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 40.0), 40.0), Float3::new(200.0, y(&d, 200.0, 40.0), 40.0));
    let r2 = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let both = d.tile().shore_parts_made();
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.contains(&first[0]), "the first river's shore kept: {first:?} in {both:?}");

    d.set_attribute(r2, "wce_shore_reeds", "thick");
    d.finish_shores();
    let after = d.tile().shore_parts_made();
    assert!(after.contains(&first[0]), "kept: {first:?} in {after:?}");
    assert!(!after.contains(&both.iter().copied().find(|p| *p != first[0]).unwrap()), "the edited one made again");
}

/// A river takes a shore biome of the tile's (docs/plans/shore_biomes.md, step 5): its layers' keys are what its shore lays, and the
/// tile keeps the biome while a water uses it.
#[test]
fn a_river_lays_the_shore_biome_it_is_given() {
    use wce_tile_editor::tile_document::shores::SHORE_BIOME_ATTR;
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert_eq!(d.tile().shore_biome_of(r).name, wce_tile::shores::RIVER_SHORE, "its kind's by default");
    let reeds = |d: &TileDocument| {
        d.tile().shore_items_in([0.0, 0.0, 256.0, 256.0]).into_iter().filter(|s| s.starts_with("VEGETATION_INSTANCE")).collect::<Vec<_>>()
    };
    assert!(!reeds(&d).iter().any(|s| s.contains("my.reed")));

    let mut shore = wce_tile::shores::shore_presets().remove(0);
    shore.name = "My shore".to_owned();
    for l in shore.layers.iter_mut().filter(|l| l.name == "reeds") {
        l.keys.keys = vec!["my.reed".to_owned()];
    }

    d.adopt_biome(&shore);
    d.set_attribute(r, SHORE_BIOME_ATTR, "My shore");
    d.finish_shores();
    assert_eq!(d.tile().shore_biome_of(r).name, "My shore");
    let now = reeds(&d);
    assert!(now.iter().any(|s| s.contains("my.reed")), "its reeds: {:?}", &now[..now.len().min(5)]);
    assert!(d.tile().shore_biome_names().contains(&"My shore".to_owned()));

    d.drop_unused_biomes();
    assert!(d.tile_biomes().iter().any(|b| b.name == "My shore"), "kept: a water uses it");
}

/// A river's shore buildings lay their layers' sizes (the built-in River shore's: not 1) with the non-vanilla features (twdll's
/// building scale), and at the model's size without (docs/plans/building_scale.md).
#[test]
fn a_shores_buildings_take_their_layers_sizes_with_the_non_vanilla_features() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(60.0, y(&d, 60.0, 128.0), 128.0), Float3::new(200.0, y(&d, 200.0, 128.0), 128.0));
    d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let buildings = |d: &TileDocument| {
        d.tile().shore_items_in([0.0, 0.0, 256.0, 256.0]).into_iter().filter(|s| s.starts_with("BUILDING_INSTANCE")).collect::<Vec<_>>()
    };
    let off = buildings(&d);
    assert!(!off.is_empty() && off.iter().all(|s| !s.contains("scale")), "at the model's size: {:?}", &off[..off.len().min(3)]);

    d.set_non_vanilla_features(true);
    d.finish_shores();
    let on = buildings(&d);
    assert_eq!(on.len(), off.len(), "the same stones");
    assert!(on.iter().any(|s| s.contains(", scale ")), "at their sizes: {:?}", &on[..on.len().min(3)]);
}

/// The lake cliff brush (docs/plans/shore_biomes.md, step 6): a stroke along a side makes it a cliff bank, the lake's cliffs painted
/// from then on; Ctrl (erase) takes part of it off; one undo entry each.
#[test]
fn a_lakes_cliff_brush_paints_and_takes_off_its_banks() {
    use wce_tile_editor::tile_document::lakes::{CLIFFS_ATTR, GROUND_ATTR, MARKS_ATTR};
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let outline = [(60.0, 60.0), (160.0, 60.0), (160.0, 140.0), (60.0, 140.0)].map(|(x, z)| Float3::new(x, y(&d, x, z), z));
    let lake = d.create_lake(graph, &outline, None).unwrap();
    d.set_attribute(lake, GROUND_ATTR, "1");
    assert!(d.tile().lake_cliffs_on(lake).is_empty());
    let len = |d: &TileDocument| d.tile().lake_cliffs_on(lake).iter().map(|c| c.to - c.from).sum::<f64>();

    // Along the side at z 60, from x 70 to 150.
    let dabs = (0..=16).map(|k| (70.0 + 5.0 * k as f32, 60.0)).collect::<Vec<_>>();
    d.lake_cliff_stroke(lake, &dabs, 4.0, false).unwrap();
    assert_eq!(d.tile().tscene().get(lake, CLIFFS_ATTR).as_deref(), Some("painted"));
    let painted = len(&d);
    assert!((80.0..=100.0).contains(&painted), "the side's length (80 m and the brush's reach): {painted}");
    let places = d.tile().lake_cliff_places(lake);
    assert!(places.iter().all(|p| (p[1] - 60.0).abs() < 1.0), "on that side only");

    // Taken off over its middle: two stretches, shorter.
    d.lake_cliff_stroke(lake, &[(100.0, 60.0), (110.0, 60.0)], 6.0, true).unwrap();
    let cliffs = d.tile().lake_cliffs_on(lake);
    assert_eq!(cliffs.len(), 2, "{cliffs:?}");
    assert!(len(&d) < painted - 15.0);

    // One undo entry each.
    d.history_mut().undo();
    assert!((len(&d) - painted).abs() < 1e-6);
    d.history_mut().undo();
    assert!(d.tile().tscene().get(lake, MARKS_ATTR).is_none_or(|m| m.is_empty()));
}

/// A road bridging a river with a shore: the river's reeds, stones and rocks are taken away under the bridge's deck (they would poke
/// through it), and stay up and down the river; its decals stay under it.
#[test]
fn a_road_bridge_over_a_river_clears_the_shore_under_its_deck() {
    let (_dir, mut d) = open_with_river_links_and(true);
    d.set_road_prefabs(std::sync::Arc::new(wce_tile::prefabs::PrefabLibrary::default()));
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let solid = |d: &TileDocument, b: [f32; 4]| {
        d.tile().shore_items_in(b).into_iter().filter(|s| !s.starts_with("ProjectedDecalInstance")).collect::<Vec<_>>()
    };
    // Across the river at x 130: its banks are about 20 m either side of its middle line (z 128).
    let near = [118.0, 90.0, 142.0, 166.0];
    assert!(!solid(&d, near).is_empty(), "the river has a shore where the road will cross");
    let away = [40.0, 90.0, 80.0, 166.0];
    let away_before = solid(&d, away);
    assert!(!away_before.is_empty());

    let road = d
        .add_polygon(
            None,
            wce_tile::new_instances::ROAD_SPLINE,
            "",
            &[Float3::new(130.0, 0.0, 40.0), Float3::new(130.0, 0.0, 128.0), Float3::new(130.0, 0.0, 216.0)],
        )
        .unwrap();
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let bridges = d.tile().road_bridge_lines();
    assert!(!bridges.is_empty(), "the road bridges the river: {}", d.tile().road_items_report());
    let half = bridges.iter().map(|b| b.1).fold(0.0f64, f64::max) as f32;
    let under = [130.0 - half - 1.0, 90.0, 130.0 + half + 1.0, 166.0];
    assert!(solid(&d, under).is_empty(), "nothing solid under the deck: {:?}", solid(&d, under));
    assert_eq!(solid(&d, away), away_before, "up the river, as it was");

    // The road gone: the shore under it back.
    assert!(d.remove(road));
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert!(!solid(&d, under).is_empty(), "back without the bridge");
}

/// A river's ground types go only where its water covers the ground: deep or shallow by the depth there, nothing on the dry banks under
/// the edges of its (wider) ribbon.
#[test]
fn a_rivers_water_ground_types_lie_only_where_the_ground_is_under_its_water() {
    let (_dir, mut d) = open_with_river_links_and(true);
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    let colour = |name: &str| wce_tile::ground_types::GROUND_TYPES.iter().find(|t| t.0 == name).unwrap().1;
    let (deep, shallow) = (colour("deep water"), colour("shallow water"));
    let p = d.project();
    let g = p.ground.as_ref().unwrap();
    let border = p.border_m();
    let (ppx, ppz) = (f64::from(g.width()) / (p.extent_x() + 2.0 * border), f64::from(g.height()) / (p.extent_z() + 2.0 * border));
    let (mut wet, mut dry_under_ribbon) = ((0, 0), 0);
    for py in 0..g.height() {
        for px in 0..g.width() {
            let (x, z) = (((f64::from(px) + 0.5) / ppx - border) as f32, ((f64::from(py) + 0.5) / ppz - border) as f32);
            if !(30.0..230.0).contains(&x) {
                continue;
            }

            let c = g.rgb(px, py);
            let water = d.tile().water_level(x, z);
            let ground = d.tile().terrain_height(x, z);
            // A pixel is some 4 m across, on a bank of 30 degrees: some of it under the water is enough.
            let (hx, hz) = ((0.5 / ppx) as f32, (0.5 / ppz) as f32);
            let lowest = [(0.0, 0.0), (-hx, -hz), (hx, -hz), (-hx, hz), (hx, hz)]
                .iter()
                .map(|(ox, oz)| d.tile().terrain_height(x + ox, z + oz))
                .fold(f32::INFINITY, f32::min);
            if c == deep || c == shallow {
                let w = water.unwrap_or(f32::NEG_INFINITY);
                assert!(w > lowest - 0.05, "{c:?} at ({x}, {z}): all the ground ({lowest} up) over the water {w}");
                if c == deep {
                    wet.0 += 1;
                } else {
                    wet.1 += 1;
                }
            } else if (z - 128.0).abs() < 22.0 && water.is_some_and(|w| w < ground) {
                dry_under_ribbon += 1;
            }
        }
    }

    assert!(wet.0 > 0 && wet.1 > 0, "deep in its middle, shallow at its edges: {wet:?}");
    assert!(dry_under_ribbon > 0, "dry banks under its ribbon, left as they were");
}

/// A river's width by point: its handles on the edges of its water, a drag of one setting it (one undo entry), and its widths randomized
/// within a deviation by a seed (one undo entry), from the widths they had (no piling up), a point joined to a link keeping its own.
#[test]
fn a_rivers_widths_are_dragged_by_point_and_randomized_by_a_seed() {
    use wce_tile_editor::tile_document::river_widths::{WIDTH_BASE_ATTR, randomized};

    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line = [60.0, 100.0, 140.0, 180.0, 220.0].map(|x| Float3::new(x, y(&d, x, 128.0), 128.0)).to_vec();
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    let width = |d: &TileDocument, i: usize| {
        let p = d.tile().tscene().polygon_points(r)[i];
        d.tile().tscene().get(p, "width").unwrap().parse::<f64>().unwrap()
    };
    let attr = |d: &TileDocument, i: usize, a: &str| d.tile().tscene().get(d.tile().tscene().polygon_points(r)[i], a);

    // A handle on either edge of its water, across it (the river runs along x).
    let h = d.tile().river_width_handles(r);
    assert_eq!(h.len(), 5);
    let drawn = |d: &TileDocument, i: usize| {
        let (_, a, b) = d.tile().river_width_handles(r)[i];
        f64::from((a.x - b.x).hypot(a.z - b.z))
    };
    let (q, a, b) = h[2];
    assert!((a.x - q.x).abs() < 1e-3 && (b.x - q.x).abs() < 1e-3 && (a.z - b.z).abs() > 1.0, "across: {h:?}");
    let scale = drawn(&d, 2) / width(&d, 2);

    // A drag: its steps one undo entry; the width as drawn where the mouse was.
    let before = d.history().position();
    let g = d.next_gesture();
    assert!(d.set_river_point_width(r, 2, 30.0, g));
    assert!(d.set_river_point_width(r, 2, 60.0, g));
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    assert!((drawn(&d, 2) - 60.0).abs() < 1e-2, "{}", drawn(&d, 2));
    let g = d.next_gesture();
    assert!(d.set_river_point_width(r, 2, 0.5, g) && (drawn(&d, 2) - 2.0).abs() < 1e-2, "no narrower than 2 m");
    d.history_mut().undo();
    assert!((drawn(&d, 2) - 60.0).abs() < 1e-2);

    // Randomized: within the deviation, the first point (joined to a link) left be, one undo entry.
    d.set_point_attribute(r, 0, "wce_link", "0,1");
    let widths = (0..5).map(|i| width(&d, i)).collect::<Vec<_>>();
    let before = d.history().position();
    assert_eq!(d.randomize_river_widths(r, -30.0, 20.0, 11).unwrap(), 4);
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    assert_eq!(width(&d, 0), widths[0], "a link's point keeps its width");
    for i in 1..5 {
        let w = width(&d, i);
        assert!(w >= widths[i] * 0.7 - 1e-6 && w <= widths[i] * 1.2 + 1e-6, "{i}: {w} from {}", widths[i]);
        assert!((w - randomized(widths[i], -30.0, 20.0, 11, i)).abs() < 1e-3);
        assert_eq!(attr(&d, i, WIDTH_BASE_ATTR).and_then(|v| v.parse::<f64>().ok()), Some(widths[i]), "its base kept");
    }

    let s = d.tile().river_width_settings(r);
    assert_eq!((s.min, s.max, s.seed), (-30.0, 20.0, 11), "kept on the river");

    // Again, another seed: from the base, not from the last draw.
    d.randomize_river_widths(r, -30.0, 20.0, 12).unwrap();
    for i in 1..5 {
        assert!((width(&d, i) - randomized(widths[i], -30.0, 20.0, 12, i)).abs() < 1e-3, "{i}: no piling up");
    }

    // Set by hand: that width is its base from now on.
    let g = d.next_gesture();
    assert!(d.set_river_point_width(r, 3, 50.0, g));
    assert_eq!(attr(&d, 3, WIDTH_BASE_ATTR).as_deref(), Some(""), "the base cleared");
    let hand = width(&d, 3);
    d.randomize_river_widths(r, -30.0, 20.0, 12).unwrap();
    assert!((width(&d, 3) - randomized(hand, -30.0, 20.0, 12, 3)).abs() < 1e-3);

    // Reset: the bases back; undone, the draw back.
    let drawn_widths = (0..5).map(|i| width(&d, i)).collect::<Vec<_>>();
    d.reset_river_widths(r).unwrap();
    assert_eq!(width(&d, 1), widths[1]);
    assert_eq!(width(&d, 3), hand, "the hand-set width");
    d.history_mut().undo();
    assert_eq!((0..5).map(|i| width(&d, i)).collect::<Vec<_>>(), drawn_widths);
    assert!(scale > 0.0);
}

/// A river tile generated by a seed: fresh relief, a river from link to link; one undo entry that takes it all back.
#[test]
fn a_generated_river_tile_is_one_undo_entry() {
    let (_dir, mut d) = open_with_river_links_and(true);
    // A river drawn and its terrain made, so that the ground type map has water on it to clear.
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.tile_mut().finish_road_jobs();
    let grounds = |d: &TileDocument| {
        let g = d.project().ground.as_ref().unwrap();
        (0..g.height()).flat_map(|y| (0..g.width()).map(move |x| (x, y))).map(|(x, y)| g.rgb(x, y)).collect::<Vec<_>>()
    };
    let ground_types = grounds(&d);
    let original = d.tile().tscene().save();
    let heights = |d: &TileDocument| (0..16).map(|i| d.tile().terrain_height(16.0 * i as f32, 100.0)).collect::<Vec<_>>();
    let ground = heights(&d);
    let before = d.history().position();
    let biomes = d.tile_biomes().to_vec();
    let made = d.generate_river_tile(4, true, RiverTileRoad::LinkToLink).unwrap();
    assert!(made.contains("a river of") && made.contains("a cliff bank by") && made.contains("wood(s) of Broadleaf wood"), "{made}");
    assert!(!d.tile().biome_areas().is_empty(), "woods: {made}");
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    assert_eq!(d.tile().tscene().find_all("SplineRiverInstance").len(), 1);
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    d.history_mut().undo();
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    let _ = d.tile().water_level(100.0, 128.0);
    assert_eq!(d.tile().tscene().save(), original, "the scene as it was");
    assert_eq!(d.tile_biomes(), &biomes[..], "the biomes as they were");
    assert_eq!(heights(&d), ground, "the ground as it was");
    d.tile_mut().finish_road_jobs();
    assert_eq!(grounds(&d), ground_types, "the ground types as they were");
}

/// A cliff bank stops at a bridge over its river: no pieces under the deck, its stretch parted round it.
#[test]
fn a_cliff_bank_is_parted_round_a_bridge() {
    let (_dir, mut d) = open_with_river_links_and(true);
    d.set_road_prefabs(std::sync::Arc::new(wce_tile::prefabs::PrefabLibrary::default()));
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    assert!(d.set_river_cliffs_mode(r, "left"));
    assert_eq!(d.tile().river_cliffs(r).len(), 1);
    d.add_polygon(
        None,
        wce_tile::new_instances::ROAD_SPLINE,
        "",
        &[Float3::new(130.0, 0.0, 40.0), Float3::new(130.0, 0.0, 128.0), Float3::new(130.0, 0.0, 216.0)],
    )
    .unwrap();
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let scene_layer = scene.add_layer(1, "tile");
    wce_editor_core::document::Document::republish(&mut d, &mut scene, scene_layer, &wce_editor_core::command::Dirty::default());
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert!(!d.tile().road_bridge_lines().is_empty(), "the road bridges the river");
    let cliffs = d.tile().river_cliffs(r);
    assert_eq!(cliffs.len(), 2, "parted round the bridge: {cliffs:?}");
    // The river runs from x 20: the bridge at 110 m along.
    assert!(cliffs[0].to < 100.0 && cliffs[1].from > 120.0, "{cliffs:?}");
    // The deck about 4 m either side of x 130, the pieces 18 m long: none whose middle is within 12 m of it.
    let pieces = d.tile().shore_items_in([118.0, 128.0, 142.0, 170.0]);
    assert!(pieces.iter().all(|p| !p.contains("attila_cliff_")), "no pieces under the deck: {pieces:#?}");
    assert!(d.tile().shore_items_in([30.0, 128.0, 90.0, 170.0]).iter().any(|p| p.contains("attila_cliff_")), "pieces up the river");
}

/// A river point's cliff bank: its stretch (halfway to its neighbours), the ground behind it raised, cliff pieces along it in the shore
/// and none of its reeds or stones there; one undo entry that takes it back.
#[test]
fn a_cliff_bank_raises_its_ground_and_lays_its_pieces() {
    use wce_editor_core::document::Document;
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line = [20.0f32, 70.0, 120.0, 170.0, 240.0].map(|x| Float3::new(x, y(&d, x, 128.0), 128.0)).to_vec();
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.set_attribute(r, "wce_shores", "1");
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let ground = |d: &TileDocument| y(d, 120.0, 128.0 + 22.5 + 9.0);
    let (before_ground, before) = (ground(&d), d.history().position());
    let right_bank = |d: &TileDocument| y(d, 120.0, 128.0 - 22.5 - 9.0);
    let before_right = right_bank(&d);

    // Points 2 and 3 on the left bank (+z, the river running along +x): one stretch from 75 to 185 m along (the line from x 20: halfway to x 70 and to x 240).
    assert!(d.set_river_cliff(r, &[2, 3], Some("left")));
    let cliffs = d.tile().river_cliffs(r);
    assert_eq!(cliffs.len(), 1, "{cliffs:?}");
    assert!((cliffs[0].from - 75.0).abs() < 1.0 && (cliffs[0].to - 185.0).abs() < 1.0 && cliffs[0].side == 1.0, "{cliffs:?}");
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let water = d.tile().water_level(120.0, 128.0).unwrap();
    let raised = ground(&d);
    assert!(raised > before_ground + 2.0 && raised > water + 3.0, "raised behind it: {before_ground} -> {raised} (water {water})");
    assert!((right_bank(&d) - before_right).abs() < 1e-3, "the right bank as it was");
    let pieces = d.tile().shore_items_in([90.0, 128.0, 190.0, 180.0]);
    let cliff_pieces = pieces.iter().filter(|p| p.contains("attila_cliff_")).count();
    assert!(cliff_pieces >= 6, "pieces along it: {pieces:#?}");
    // Its ends' rocks (attila_rock_01/03/04), and no stones on its bank.
    let end_rock = |p: &&String| ["attila_rock_01 ", "attila_rock_03 ", "attila_rock_04 "].iter().any(|k| p.contains(k));
    assert!(pieces.iter().filter(end_rock).count() >= 2, "rocks at its ends: {pieces:#?}");
    let others = pieces.iter().filter(|p| !p.contains("attila_cliff_") && !end_rock(p) && p.contains("BUILDING_INSTANCE")).count();
    assert!(others <= 1, "no stones on its bank: {pieces:#?}");

    // Its marks taken back in one undo entry.
    assert_eq!(d.history().position(), before + 1);
    d.history_mut().undo();
    assert!(d.tile().river_cliffs(r).is_empty());
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert!((ground(&d) - before_ground).abs() < 1e-3, "the ground as it was");
    assert!(d.tile().shore_items_in([0.0, 0.0, 256.0, 256.0]).iter().all(|p| !p.contains("attila_cliff_")));
}

/// A river's own cliff setting (both banks, the outer bank of its bends) under its points' own marks; a point's own amounts make its
/// stretch's shore; the shore variation gives points values of its own and takes them away, the points set by hand kept.
#[test]
fn a_rivers_cliffs_and_point_shores_go_over_one_another() {
    use wce_tile_editor::tile_document::river_point_shores::ShoreVariation;
    use wce_tile_editor::tile_document::shores::REEDS_ATTR;
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    // Straight along x but a bend at point 3 (x 150), turning to +z (left): its outer bank the right.
    let pts = [(20.0f32, 128.0f32), (60.0, 128.0), (100.0, 128.0), (150.0, 128.0), (190.0, 170.0), (230.0, 212.0)];
    let line = pts.map(|(x, z)| Float3::new(x, y(&d, x, z), z)).to_vec();
    let r = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.set_attribute(r, "wce_shores", "1");

    // Both banks along it all: two stretches, its whole length each.
    assert!(d.set_river_cliffs_mode(r, "both"));
    let c = d.tile().river_cliffs(r);
    assert_eq!(c.len(), 2, "{c:?}");
    // A point's own none parts them.
    assert!(d.set_river_cliff(r, &[2], Some("none")));
    assert_eq!(d.tile().river_cliffs(r).len(), 4);
    // The outer bank of its bends: point 3's, its right; point 2's own none no matter.
    assert!(d.set_river_cliffs_mode(r, "outer"));
    let c = d.tile().river_cliffs(r);
    assert!(c.len() == 1 && c[0].side == -1.0, "{c:?}");
    // As the river again: the same.
    assert!(d.set_river_cliff(r, &[2], None));
    assert_eq!(d.tile().river_cliffs(r), c);

    // A point's own reeds: none in its stretch, the river's thick elsewhere.
    d.set_attribute(r, REEDS_ATTR, "thick");
    assert!(d.set_river_point_shore(r, &[1], REEDS_ATTR, Some("none"), "Point shore"));
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let reeds = |d: &TileDocument, x0: f32, x1: f32| {
        d.tile().shore_items_in([x0, 100.0, x1, 156.0]).iter().filter(|p| p.starts_with("VEGETATION_INSTANCE")).count()
    };
    assert_eq!(reeds(&d, 48.0, 72.0), 0, "none by point 1");
    assert!(reeds(&d, 100.0, 124.0) > 10, "thick by point 2: {}", reeds(&d, 100.0, 124.0));

    // The variation: every point a cliff run's or a changed amount's at 100 %, but point 1 (set by hand).
    let before = d.history().position();
    let n = d.randomize_river_shore(r, ShoreVariation { cliffs: 100.0, amounts: 100.0, seed: 7 }).unwrap();
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    assert_eq!(n, 5, "all but point 1");
    assert_eq!(d.tile().river_point_amount(r, 1, REEDS_ATTR), Some("none"), "set by hand, kept");
    assert!(!d.tile().river_point_random(r, 1) && d.tile().river_point_random(r, 2));
    assert!(d.tile().river_point_cliff(r, 2).is_some() || d.tile().river_point_cliff(r, 3).is_some(), "a cliff run");
    // Set by hand afterwards: no longer the variation's, and a reset keeps it.
    assert!(d.set_river_point_shore(r, &[4], REEDS_ATTR, Some("few"), "Point shore"));
    assert_eq!(d.reset_river_shore(r).unwrap(), 4, "points 0, 2, 3 and 5");
    assert_eq!(d.tile().river_point_amount(r, 4, REEDS_ATTR), Some("few"));
    assert!((0..6).filter(|&i| i != 1 && i != 4).all(|i| d.tile().river_point_amount(r, i, REEDS_ATTR).is_none()));
    assert!((0..6).filter(|&i| i != 1 && i != 4).all(|i| d.tile().river_point_cliff(r, i).is_none()));

    // Where the river has a cliff, a run is a break in it.
    assert!(d.set_river_cliffs_mode(r, "both"));
    let whole = d.tile().river_cliffs(r).len();
    d.randomize_river_shore(r, ShoreVariation { cliffs: 100.0, amounts: 0.0, seed: 7 }).unwrap();
    assert!((1..5).any(|i| d.tile().river_point_cliff(r, i) == Some("none")), "a break");
    assert!(d.tile().river_cliffs(r).len() > whole, "parted by it");

    // A cliff is a part of the shore: none with it off.
    d.set_attribute(r, "wce_shores", "0");
    assert!(d.tile().river_cliffs(r).is_empty(), "no cliffs with the shore off");
}

/// A generated river tile with no road has a ford near its middle, clear of its cliff: the river's bed there at wading depth.
#[test]
fn a_generated_river_tile_with_no_road_has_a_ford() {
    let (_dir, mut d) = open_with_river_links_and(true);
    for seed in [4, 5] {
        let made = d.generate_river_tile(seed, true, RiverTileRoad::None).unwrap();
        assert!(made.contains("a ford") && !made.contains("a road of"), "seed {seed}: {made}");
        d.tile_mut().finish_road_jobs();
        let r = d.tile().tscene().find_all("SplineRiverInstance")[0];
        let fords = d.tile().tscene().get(r, "wce_fords").unwrap_or_default();
        assert_eq!(fords.split(';').count(), 1, "seed {seed}: {fords}");
        let at = fords.split(':').next().unwrap().parse::<f64>().unwrap();
        let shape = &d.river_ford_shapes(r)[0];
        let mid = shape.handles[1];
        assert!((f64::from(mid.x) - 128.0).abs() < 90.0 && (f64::from(mid.z) - 128.0).abs() < 90.0, "seed {seed}: by the middle: {mid:?}");
        // The ribbon's own water at its middle (this tile's links differ in height, so its water slopes over the ford's level bed).
        assert!(d.tile().water_level(mid.x, mid.z).is_some(), "seed {seed}: on the water");
        let (water, bed) = (mid.y, d.tile().terrain_height(mid.x, mid.z));
        assert!(water - bed > 0.05 && water - bed < 0.6, "seed {seed}: wading depth at {at}: water {water}, bed {bed}");
    }
}

/// A ford's edges are lined with stones and splash, whether or not its river has a shore.
#[test]
fn a_fords_edges_are_marked_with_stones_and_splashes() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.set_attribute(r, "wce_shores", "0");
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert_eq!(d.tile().shore_counts(), (0, 0), "no shore, no ford: nothing");

    d.add_river_ford(r, 110.0, 30.0);
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert!(d.tile().shore_counts().1 > 10, "its edges lined: {:?}", d.tile().shore_counts());
    assert!(d.tile().shore_splashes() >= 4, "two edges splashing: {}", d.tile().shore_splashes());

    d.set_attribute(r, "wce_ford_splashes", "0");
    d.finish_shores();
    assert_eq!(d.tile().shore_splashes(), 0);
}

/// A ford edited where it is: its outline on the water (its ends curved across the river), its handles dragged along the river (a drag
/// one undo entry), a ford drawn between two places.
#[test]
fn a_ford_is_shaped_and_dragged_on_the_river() {
    use wce_editor_core::document::Document;
    use wce_tile_editor::tile_document::river_fords::FordPart;

    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();

    // Along and across: the river runs along +x from x 20.
    let (along, across) = d.river_along_at(r, 120.0, 135.0).unwrap();
    assert!((along - 100.0).abs() < 1.0 && (across.abs() - 7.0).abs() < 0.5, "{along} {across}");
    assert!(d.river_half_width_at(r, 100.0).is_some_and(|h| (h - 22.5).abs() < 0.5));

    d.add_river_ford(r, 100.0, 30.0);
    let shapes = d.river_ford_shapes(r);
    assert_eq!(shapes.len(), 1);
    let [s, m, e] = shapes[0].handles;
    assert!((m.x - 120.0).abs() < 1.0 && s.x < m.x && e.x > m.x, "{s:?} {m:?} {e:?}");
    let xs = shapes[0].ends[0].iter().map(|p| p.x).collect::<Vec<_>>();
    assert!(xs.iter().fold(f32::INFINITY, |a, &b| a.min(b)) < xs.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b)) - 0.5, "curved");

    // A drag of its middle, in steps: one undo entry, the ford moved.
    let before = d.history().position();
    let g = d.next_gesture();
    for at in [110.0, 120.0, 130.0] {
        d.move_ford_part(r, 0, FordPart::Middle, at, g);
    }
    d.history_mut().break_merge();
    assert_eq!(d.history().position(), before + 1, "one entry");
    assert_eq!(d.tile().tscene().get(r, "wce_fords").as_deref(), Some("130:30"));

    // Its end: the start stays.
    let g = d.next_gesture();
    d.move_ford_part(r, 0, FordPart::End, 160.0, g);
    assert_eq!(d.tile().tscene().get(r, "wce_fords").as_deref(), Some("137.5:45"));

    // Drawn backwards: from 60 to 40.
    d.add_river_ford(r, 60.0, 5.0);
    let g = d.next_gesture();
    d.place_ford(r, 1, 60.0, 40.0, g);
    assert_eq!(d.tile().tscene().get(r, "wce_fords").as_deref(), Some("137.5:45;50:20"));
}

/// A river the editor draws has vanilla's AI hints in an export: a river edge along each bank, a crossing over each ford; a river without
/// its terrain patch (the kit's) none (it has its own).
#[test]
fn a_drawn_river_exports_its_ai_hints() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.add_river_ford(r, 110.0, 30.0);
    // With a shore of a few thousand reeds and stones: an export inserts them in one splice (one each took 80 s).
    let t0 = std::time::Instant::now();
    let text = String::from_utf8(d.text_for_export(false).unwrap()).unwrap();
    assert!(t0.elapsed().as_secs_f32() < 20.0, "the export took {:?}", t0.elapsed());
    assert_eq!(text.matches("hint_type=\"AIH_RIVER_EDGE\"").count(), 2, "one each bank");
    assert_eq!(text.matches("hint_type=\"AIH_BRIDGE_CROSSING\"").count(), 1, "one over the ford");
    assert_eq!(text.matches("<GO_REGION_POLYGON_INSTANCE").count(), 1, "a go region over the ford, bank to bank");
    assert!(text.contains("WCE rivers"));

    d.set_attribute(r, "wce_river_patch", "0");
    let text = String::from_utf8(d.text_for_export(false).unwrap()).unwrap();
    assert!(!text.contains("AIH_RIVER_EDGE") && !text.contains("AIH_BRIDGE_CROSSING"), "a river for its water alone: none");
}

/// A kit river's foam, flow or fade edited in an Attila battle tile: the river is marked for the editor's river shader (which draws
/// them; the game's ignores them), not given the editor's height mark (its export heights stay its file's); width marks nothing.
#[test]
fn editing_a_kit_rivers_foam_marks_it_for_the_river_shader() {
    use wce_tile::river_files::{RIVER_HEIGHT_ATTR, RIVER_SHADER_ATTR};
    let text = TED.replace(
        r#"<AI_HINT_POLYGON_INSTANCE"#,
        r#"<SplineRiverInstance flags=" OIF_VISIBLE|OIF_ACTIVE" lf_offset="0" position="vector(20,0,10)" name="r" surface_mode="MSM_FREEFORM" orientation="euler(0,0,0)">
                            <points>
                                <point position="0,0,0" controlIn="0,0,0" controlOut="4,0,0" width="90" foam_amount="0.1" alpha_fade="1" flow_speed="0.5"/>
                                <point position="20,0,0" controlIn="16,0,0" controlOut="0,0,0" width="90" foam_amount="0.1" alpha_fade="1" flow_speed="0.5"/>
                            </points>
                        </SplineRiverInstance>
                        <AI_HINT_POLYGON_INSTANCE"#,
    );
    let (dir, _) = open();
    std::fs::write(dir.path().join("tile.ted"), text).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let river = d.tile().tscene().find_all("SplineRiverInstance")[0];
    assert!(!d.tile().river_point_values_drawn(), "an Attila battle tile");

    let g = d.next_gesture();
    assert!(d.set_spline_value(river, &[0, 1], "width", "80", g));
    assert_eq!(d.tile().tscene().get(river, RIVER_SHADER_ATTR), None, "the width: no mark");

    let g = d.next_gesture();
    assert!(d.set_spline_value(river, &[0, 1], "foam_amount", "0.6", g));
    assert_eq!(d.tile().tscene().get(river, RIVER_SHADER_ATTR).as_deref(), Some("1"));
    assert_eq!(d.tile().tscene().get(river, RIVER_HEIGHT_ATTR), None, "its heights as they were");

    // The compile keeps the mark, TEd's copy doesn't.
    let export = d.text_for_export(false).unwrap();
    let compile = String::from_utf8(wce_tile::project_files::to_ted_for_compile(export.clone(), true).unwrap().0).unwrap();
    assert!(compile.contains("wce_river_shader=\"1\""));
    let ted = String::from_utf8(wce_tile::project_files::to_ted(export).unwrap().0).unwrap();
    assert!(!ted.contains("wce_river_shader"));
}

/// Baking a river: its shore's items, its AI hints and its reeds' exclusions made elements of their own in `<name> (autogen)`, the
/// river in a Don't Export layer making none of them any more (no doubles in the viewport or an export); one undo entry; not twice.
#[test]
fn baking_a_river_makes_its_shore_and_hints_elements_of_their_own() {
    use wce_tile_editor::tile_document::river_bake::{BAKED_LAYER_SUFFIX, BAKED_RIVER_LAYER_SUFFIX};
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (a, b) = (Float3::new(20.0, y(&d, 20.0, 128.0), 128.0), Float3::new(240.0, y(&d, 240.0, 128.0), 128.0));
    let r = d.create("SplineRiverInstance", graph, &Create::Line(vec![a, b]), "").unwrap();
    d.rename(r, "Brook");
    d.add_river_ford(r, 110.0, 30.0);
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    d.tile_mut().finish_river_jobs();
    let owned_height = |d: &TileDocument| {
        d.project()
            .layers
            .as_ref()
            .and_then(|l| l.height.as_ref())
            .map_or(0, |s| s.layers.iter().filter(|l| l.owner.starts_with("river:")).count())
    };
    let named_height = |d: &TileDocument, n: &str| {
        d.project()
            .layers
            .as_ref()
            .and_then(|l| l.height.as_ref())
            .is_some_and(|s| s.layers.iter().any(|l| l.name == n && l.owner.is_empty()))
    };
    assert_eq!(owned_height(&d), 1, "the river's bed layer");
    let bed = d.tile().terrain_height(130.0, 128.0);
    let (reeds, stones) = d.tile().shore_counts();
    assert!(reeds > 0 && stones > 0);
    let exported = |d: &mut TileDocument| String::from_utf8(d.text_for_export(false).unwrap()).unwrap();
    let before = exported(&mut d);
    let count = |t: &str, what: &str| t.matches(what).count();
    let (veg, hints) = (count(&before, "<VEGETATION_INSTANCE"), count(&before, "hint_type=\"AIH_RIVER_EDGE\""));
    assert!(veg >= reeds && hints == 2);

    let steps = d.history().size();
    let msg = d.bake_river(r).unwrap();
    assert_eq!(d.history().size(), steps + 1, "one undo entry: {msg}");
    let sc = d.tile().tscene();
    let baked = sc.find_all("LayerInstance").into_iter().find(|&l| sc.name(l) == format!("Brook {BAKED_LAYER_SUFFIX}")).expect(&msg);
    let kept = sc.find_all("LayerInstance").into_iter().find(|&l| sc.name(l) == format!("Brook {BAKED_RIVER_LAYER_SUFFIX}")).expect(&msg);
    assert_eq!(sc.get(kept, "export_type").as_deref(), Some("LayerExportType_Off"));
    let river = sc.find_all("SplineRiverInstance")[0];
    let layer_of = |e: usize| {
        let els = sc.doc().elements();
        std::iter::successors(els[e].parent, |&p| els[p].parent).find(|&p| sc.type_of(p) == "LayerInstance")
    };
    assert_eq!(layer_of(river), Some(kept), "the river in the Don't Export layer");
    let in_baked = |kind: &str| sc.children(baked).into_iter().filter(|&c| sc.type_of(c) == kind).count();
    assert_eq!(in_baked("VEGETATION_INSTANCE"), reeds, "{msg}");
    assert!(
        in_baked("BUILDING_INSTANCE") >= stones
            && in_baked("AI_HINT_POLYGON_INSTANCE") >= 2
            && in_baked("VegetationExclusionPolygonInstance") > 0
    );

    // Its bed: the user's height layer now, the ground as it was; the river makes none again.
    assert!(named_height(&d, "Brook (baked) height") && owned_height(&d) == 0, "{msg}");
    d.tile_mut().finish_river_jobs();
    assert_eq!(owned_height(&d), 0, "no new bed layer from the baked river");
    assert!((d.tile().terrain_height(130.0, 128.0) - bed).abs() < 1e-3, "the bed kept");

    // The river makes them no more: no shore of its own, the export has each once (the baked ones), its reeds in the game.
    d.finish_shores();
    assert_eq!(d.tile().shore_counts(), (0, 0));
    let after = exported(&mut d);
    assert_eq!(count(&after, "<VEGETATION_INSTANCE"), veg, "no doubles");
    assert_eq!(count(&after, "hint_type=\"AIH_RIVER_EDGE\""), 2);
    let scene = wce_tile::ted_scene::TedScene::parse_any(after.into_bytes()).unwrap();
    assert!(wce_tile::vegetation::trees_outside_exclusions(&scene).is_empty());
    assert!(d.can_bake_river(river).is_err(), "not twice");

    // One undo: as before.
    d.history_mut().undo();
    d.finish_shores();
    d.tile_mut().finish_river_jobs();
    assert!(owned_height(&d) == 1 && !named_height(&d, "Brook (baked) height"), "the river's layer again");
    assert_eq!(d.tile().shore_counts(), (reeds, stones));
    assert_eq!(exported(&mut d), before);
}

#[test]
fn a_second_of_smoothing_at_the_default_strength_takes_most_of_a_bump_away() {
    let (_dir, mut d) = open();
    let heights = |d: &TileDocument| d.project().height.as_ref().unwrap().samples().to_vec();
    // The bump's peak over the ground as it was (the samples' units).
    let peak = |h: &[u16], h0: &[u16]| h.iter().zip(h0).map(|(&a, &b)| i32::from(a) - i32::from(b)).max().unwrap();
    let h0 = heights(&d);
    let bump = BrushSettings { radius_m: 4.0, falloff: 0.0, strength: 20.0, ..BrushSettings::default() };
    for _ in 0..10 {
        d.brush_step(BrushKind::Raise, 40.0, 40.0, bump.clone(), 0.05);
    }

    d.end_stroke();
    let raised = peak(&heights(&d), &h0);
    assert!(raised > 0);
    let smooth = BrushSettings { radius_m: 16.0, ..BrushSettings::default() };
    for _ in 0..60 {
        d.brush_step(BrushKind::Smooth, 40.0, 40.0, smooth.clone(), 1.0 / 60.0);
    }

    d.end_stroke();
    let left = peak(&heights(&d), &h0);
    assert!(f64::from(left) < 0.5 * f64::from(raised), "{left} of {raised} left");
}

#[test]
fn smooth_textures_spreads_a_texture_and_keeps_going() {
    let (_dir, mut d) = open_with_blend();
    let weights = |d: &TileDocument| d.project().blend.as_ref().unwrap().weights().to_vec();
    // How many pixels hold some of the texture, and its most at a pixel.
    let painted = |d: &TileDocument| {
        let w = weights(d);
        (w.chunks(16).filter(|p| p[9] > 0).count(), w.chunks(16).map(|p| p[9]).max().unwrap())
    };
    let dab = BrushSettings { radius_m: 4.0, falloff: 0.0, opacity: 1.0, ..BrushSettings::default() };
    for _ in 0..10 {
        d.brush_step(BrushKind::Paint(9), 40.0, 40.0, dab.clone(), 0.05);
    }

    d.end_stroke();
    let n0 = painted(&d);
    let smooth = BrushSettings { radius_m: 16.0, paint_mode: wce_tile::blend_field::PaintMode::Smooth, ..BrushSettings::default() };
    d.brush_step(BrushKind::Paint(0), 40.0, 40.0, smooth.clone(), 1.0 / 60.0);
    let n1 = painted(&d);
    for _ in 0..30 {
        d.brush_step(BrushKind::Paint(0), 40.0, 40.0, smooth.clone(), 1.0 / 60.0);
    }

    d.end_stroke();
    let n2 = painted(&d);
    assert!(n0.0 < n1.0 && n0.1 > n1.1 && n1.1 > n2.1, "{n0:?} {n1:?} {n2:?}: it spreads and keeps softening");
    assert_eq!(d.history().size(), 2);
}

#[test]
fn a_straight_stroke_paints_from_one_point_to_the_other_in_one_undo_step() {
    let (_dir, mut d) = open();
    let heights = |d: &TileDocument| d.project().height.as_ref().unwrap().samples().to_vec();
    let h0 = heights(&d);
    let s = BrushSettings { radius_m: 4.0, falloff: 0.0, ..BrushSettings::default() };
    let n = d.stroke_line(BrushKind::Raise, (20.0, 40.0), (80.0, 40.0), &s);
    assert_eq!(n, 61, "a dab every metre (a quarter of the radius), both ends included");
    assert_eq!(d.history().size(), 1);

    // Raised along the line, from end to end, and not off it.
    let index = |d: &TileDocument, x: f32, z: f32| {
        let p = d.project();
        let (px, pz) = (p.pixel_x(f64::from(x)).round() as usize, p.pixel_z(f64::from(z)).round() as usize);
        pz * p.height.as_ref().unwrap().width() as usize + px
    };
    let raised = heights(&d);
    for x in [20.0, 50.0, 80.0] {
        let i = index(&d, x, 40.0);
        assert!(raised[i] > h0[i], "raised at x {x}");
    }

    let off = index(&d, 50.0, 60.0);
    assert_eq!(raised[off], h0[off], "20 m off the line");
    d.history_mut().undo();
    assert_eq!(heights(&d), h0);
    assert_ne!(raised, h0);
}

#[test]
fn the_changes_since_saved_are_listed_and_each_goes_back_as_saved() {
    use wce_tile::changes::Kind;
    use wce_tile_editor::tile_document::Placement;
    use wce_tile_editor::tile_document::changes::MapKind;

    let (_dir, mut d) = open_with_blend();
    d.tile_mut().load_blend().unwrap();
    assert!(d.changes_now().unwrap().is_none(), "as saved: nothing to compare");
    let (scene0, heights0) = (text(&d), d.project().height.as_ref().unwrap().samples().to_vec());
    let blend0 = d.project().blend.as_ref().unwrap().weights().to_vec();

    // A building moved, one added, the polygon removed, the ground raised and painted.
    let sc = d.tile().tscene();
    let (house, polygon) = (sc.find_all("BUILDING_INSTANCE")[0], sc.find_all("AI_HINT_POLYGON_INSTANCE")[0]);
    assert!(d.set_local(house, Some(Double3::new(12.0, 2.0, 30.0)), None, 0));
    d.add_building_in("tower", Some(house), Some(Float3::new(20.0, 0.0, 20.0)), Placement::Landscape, None).unwrap();
    let polygon = d.tile().tscene().find_all("AI_HINT_POLYGON_INSTANCE").first().copied().unwrap_or(polygon);
    assert!(d.remove(polygon));
    let s = BrushSettings { radius_m: 6.0, opacity: 1.0, ..BrushSettings::default() };
    d.brush_step(BrushKind::Raise, 40.0, 40.0, s.clone(), 0.05);
    d.end_stroke();
    d.brush_step(BrushKind::Paint(9), 15.0, 15.0, s, 0.05);
    d.end_stroke();

    let r = d.changes_now().unwrap().expect("changes");
    let kinds: Vec<(Kind, String)> = r.items.iter().map(|i| (i.kind, i.name.clone())).collect();
    assert_eq!(r.counts(), [1, 1, 1, 0, 0], "added, removed, changed: {kinds:?}");
    let moved = r.items.iter().find(|i| i.kind == Kind::Changed).unwrap();
    assert_eq!((moved.name.as_str(), moved.attrs.len(), moved.attrs[0].name.as_str()), ("a", 1, "position"));
    assert!(r.items.iter().all(|i| i.at.is_some() || i.was.is_some()), "each is marked where it is or was");
    let maps: Vec<MapKind> = r.ground.iter().map(|g| g.map).collect();
    assert!(maps.contains(&MapKind::Height) && maps.contains(&MapKind::Blend), "{maps:?}");
    let raised = r.ground.iter().find(|g| g.map == MapKind::Height).unwrap();
    assert!(raised.rect_m[0] < 40.0 && raised.rect_m[2] > 40.0 && raised.amount > 0.0, "{raised:?}");

    // Marked in the viewport while the list is wanted.
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let layer = scene.add_layer(1, "tile");
    Document::republish(&mut d, &mut scene, layer, &wce_editor_core::command::Dirty::default());
    d.want_changes(true);
    d.update_changes(&mut scene);
    assert!(
        scene
            .entities()
            .iter()
            .any(|e| matches!(&e.payload, wce_scene::render_scene::Payload::Overlay(o) if !o.lines.is_empty() && !o.depth_test))
    );

    // Each put back, one undo entry each, until nothing differs.
    let mut reverts = 0;
    while let Some(r) = d.changes_now().unwrap() {
        if r.items.is_empty() && r.ground.is_empty() {
            break;
        }

        let size = d.history().size();
        d.revert_change(0).unwrap();
        assert_eq!(d.history().size(), size + 1);
        reverts += 1;
        assert!(reverts <= 8, "{:?}", r.items.iter().map(|i| (i.kind, &i.name)).collect::<Vec<_>>());
    }

    assert_eq!(reverts, 5);
    assert_eq!(String::from_utf8_lossy(&text(&d)), String::from_utf8_lossy(&scene0), "the scene as saved");
    assert_eq!(d.project().height.as_ref().unwrap().samples(), heights0.as_slice());
    assert_eq!(d.project().blend.as_ref().unwrap().weights(), blend0.as_slice());

    // And undo takes a revert back.
    d.history_mut().undo();
    assert!(!d.changes_now().unwrap().unwrap().ground.is_empty());
}

#[test]
fn grouped_reordered_and_removed_elements_go_back_in_their_places() {
    use wce_editor_core::document::SaveTarget;
    use wce_tile::changes::Kind;
    use wce_tile_editor::tile_document::Placement;

    let (_dir, mut d) = open();
    let here = SaveTarget { path: std::path::PathBuf::new() };
    let house = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    for (k, x) in [20.0f32, 30.0, 40.0].into_iter().enumerate() {
        d.add_building_in(&format!("tower{k}"), Some(house), Some(Float3::new(x, 0.0, 20.0)), Placement::Landscape, None).unwrap();
    }

    Document::save(&mut d, &here).unwrap();
    let scene0 = text(&d);
    let find = |d: &TileDocument, key: &str| {
        let sc = d.tile().tscene();
        sc.find_all("BUILDING_INSTANCE").into_iter().find(|&e| sc.doc().get(e, "key").as_deref() == Some(key)).unwrap()
    };

    // As saved: house, tower2, tower1, tower0, polygon. The middle tower taken away, tower2 put last (behind the polygon), the house
    // and tower0 grouped.
    assert!(d.remove(find(&d, "tower1")));
    let layer = d.tile().tscene().find_all("LayerInstance")[0];
    assert!(d.move_to_layer(find(&d, "tower2"), layer).unwrap());
    d.group_items(&[find(&d, "house"), find(&d, "tower0")], "g").unwrap();
    let r = d.changes_now().unwrap().expect("changes");
    let kinds: Vec<(Kind, String)> = r.items.iter().map(|i| (i.kind, i.name.clone())).collect();
    let n = |k: Kind| kinds.iter().filter(|i| i.0 == k).count();
    assert_eq!((n(Kind::Removed), n(Kind::Moved), n(Kind::Added)), (1, 2, 1), "{kinds:?}");
    assert!(n(Kind::Reordered) > 0, "{kinds:?}");

    // Each put back (the group with what was moved into it), until the scene is as saved, byte for byte.
    let mut reverts = 0;
    while let Some(r) = d.changes_now().unwrap() {
        if r.items.is_empty() {
            break;
        }

        let k = (0..r.items.len()).find(|&k| TileDocument::change_revertible(&r.items[k]).is_ok()).expect("one that can go back");
        d.revert_change(k).unwrap();
        reverts += 1;
        assert!(reverts <= 8, "{:?}", r.items.iter().map(|i| (i.kind, &i.name)).collect::<Vec<_>>());
    }

    assert_eq!(String::from_utf8_lossy(&text(&d)), String::from_utf8_lossy(&scene0));
}

#[test]
fn the_deployment_zones_are_compared_each_against_the_other() {
    let zone = |alliance: &str, x0: f32, x1: f32| {
        format!(
            r#"<DeploymentZonePolygonInstanceGroup flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(0,0,0)" name="Deployment Zone" alliance_id="{alliance}" orientation="euler(0,0,0)">
<children>
<DEPLOYMENT_ZONE_POLYGON_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(0,0,0)" deployment_polygon_type="DZPT_ADDITIVE" name="p" polygon_shape="PS_POLYGON" orientation="euler(0,0,0)">
<points>
<point position="{x0},0,2"/>
<point position="{x1},0,2"/>
<point position="{x1},0,30"/>
<point position="{x0},0,30"/>
</points>
</DEPLOYMENT_ZONE_POLYGON_INSTANCE>
</children>
</DeploymentZonePolygonInstanceGroup>
"#
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let (src, _) = open();
    let ted = TED.replacen(
        "                    </children>\n                </LayerInstance>",
        &format!("{}{}                    </children>\n                </LayerInstance>", zone("1", 2.0, 12.0), zone("0", 40.0, 60.0)),
        1,
    );
    std::fs::write(dir.path().join("tile.ted"), ted).unwrap();
    std::fs::copy(src.path().join("height_map_0.png"), dir.path().join("height_map_0.png")).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    let mut scene = wce_scene::render_scene::RenderScene::default();
    let layer = scene.add_layer(1, "tile");
    Document::republish(&mut d, &mut scene, layer, &wce_editor_core::command::Dirty::default());
    d.tile_mut().display_mut().fairness = true;
    let started = std::time::Instant::now();
    while d.tile().fairness().is_none() {
        assert!(started.elapsed().as_secs() < 30, "the zones were not compared");
        d.update_sight(&mut scene);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let f = d.tile().fairness().unwrap();
    assert!(f.note.is_empty(), "{}", f.note);
    let zones: Vec<(&str, f32, f32)> = f.zones.iter().map(|(s, _)| (s.alliance.as_str(), s.area, s.centre[0])).collect();
    assert_eq!(zones.len(), 2);
    assert_eq!((zones[0].0, zones[1].0), ("1", "0"), "the defenders first");
    // The file's points are the game's metres, the scene half of them: the zones are 5 x 14 and 10 x 14 scene units (their middles
    // there), 10 x 28 m and 20 x 28 m (their areas, in metres).
    assert!((zones[0].1 - 280.0).abs() < 60.0 && (zones[1].1 - 560.0).abs() < 100.0, "{zones:?}");
    assert!((zones[0].2 - 3.5).abs() < 1.0 && (zones[1].2 - 25.0).abs() < 1.0, "{zones:?}");
    assert!(f.zones.iter().all(|(s, _)| s.sees_other > 0.9), "open ground: each sees the other");
}

#[test]
fn a_sea_tiles_coast_lays_its_shore_along_the_coastline_saves_and_undoes() {
    use wce_tile::biomes::Coast;
    // A tile of the sea's sets (its location says so), its ground under the sea's level (0 m) towards one corner.
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("battle/sea_coast/test/aa");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tile.ted"), TED).unwrap();
    let (w, h) = (64u32, 64u32);
    let pixels = (0..h).flat_map(|y| (0..w).flat_map(move |x| ((x * 300 + y * 200) as u16).to_be_bytes())).collect();
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 16,
        color_type: 0,
        pixels,
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.join("height_map_0.png"), png.write().unwrap()).unwrap();
    let mut p = TileProject::open(&dir).unwrap();
    p.height = Some(wce_tile::height_field::HeightField::from_png(&png, -10.0, 40.0).unwrap());
    let land = checked(TileProject::open(&dir).unwrap(), None);
    assert!(!land.tile().is_sea_tile(), "no location: no sea, whatever its folder");
    p.info.location = "terrain\\tiles\\battle\\sea_coast\\test".to_owned();
    let mut d = checked(p, None);
    assert!(d.tile().is_sea_tile());
    assert_eq!(d.tile().coast(), None);

    d.set_coast(Some(Coast::new(wce_tile::shores::ROCKY_COAST)));
    d.finish_shores();
    let length = d.tile().coastline_length().expect("a coastline");
    assert!(length > 20.0, "{length}");
    let things = d.tile().coast_item_count();
    assert!(things > 10, "{things} thing(s) along {length} m");

    // Saved in the biomes' file, read back.
    d.save(&wce_editor_core::document::SaveTarget { path: std::path::PathBuf::new() }).unwrap();
    let file = std::fs::read(dir.join(wce_tile::biomes::FILE)).unwrap();
    assert_eq!(wce_tile::biomes::parse_coast(&file), Some(Coast::new(wce_tile::shores::ROCKY_COAST)));

    // Back: no coast, no shore.
    d.history_mut().undo();
    d.finish_shores();
    assert_eq!((d.tile().coast(), d.tile().coast_item_count()), (None, 0));
}

#[test]
fn a_sea_tiles_land_edges_at_the_seas_level_are_no_coast() {
    use wce_tile::biomes::Coast;
    // All land, its edges brought down to 0 m (as the game's exported heights bring a land edge): no coastline along them.
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("battle/river_mouth/test/aa");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tile.ted"), TED).unwrap();
    let (w, h) = (64u32, 64u32);
    let pixels = (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| (if x == 0 || y == 0 || x == w - 1 || y == h - 1 { 0u16 } else { 20000 }).to_be_bytes()))
        .collect();
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 16,
        color_type: 0,
        pixels,
        pixels_edited: true,
        ..Default::default()
    };
    let mut p = TileProject::open(&dir).unwrap();
    p.height = Some(wce_tile::height_field::HeightField::from_png(&png, 0.0, 40.0).unwrap());
    let mut d = checked(p, None);
    d.set_coast(Some(Coast::new(wce_tile::shores::ROCKY_COAST)));
    d.finish_shores();
    assert_eq!(d.tile().coastline_length(), None);
    assert_eq!(d.tile().coast_item_count(), 0);
}

#[test]
fn a_rivers_waterfall_steps_its_water_and_file_lays_its_pieces_and_undoes() {
    let (_dir, mut d) = open_with_river_links();
    let y = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let graph = d.tile().tscene().scene_graph().unwrap();
    let pts = [60.0, 130.0, 200.0].map(|x| Float3::new(x, y(&d, x, 128.0), 128.0)).to_vec();
    let r = d.create("SplineRiverInstance", graph, &Create::Line(pts), "").unwrap();
    d.tile_mut().finish_road_jobs();
    assert!(d.tile().river_falls(r).is_empty());

    assert!(d.set_river_falls(r, &[1], Some(3.0)));
    assert_eq!(d.tile().river_point_falls(r, 1), 3.0);
    let falls = d.tile().river_falls(r);
    assert_eq!(falls.len(), 1, "{falls:?}");
    assert!((falls[0].drop() - 3.0).abs() < 1e-6 && (falls[0].at[0] - 130.0).abs() < 1.0, "{falls:?}");

    // Downstream: towards the last point (+x), the way the game's water runs, though the ground rises along x.
    assert!(falls[0].dir[0] > 0.99, "{falls:?}");

    // The game's file: the next segment starts 3 m (6 scene units) under the one before's end.
    let files = wce_tile::river_files::river_files(d.tile().tscene(), None, false);
    let text = String::from_utf8(files[0].1.clone()).unwrap();
    let ys = text.split(" y=\"").skip(1).map(|v| v.split('"').next().unwrap().parse::<f64>().unwrap()).collect::<Vec<_>>();
    assert!(ys.len() >= 8 && ((ys[3] - ys[4]) - 6.0).abs() < 1e-3, "{ys:?}");

    // Its pieces: curtains across its water and its pool's splashes.
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    let vfx = |d: &TileDocument, key: &str| {
        d.tile().shore_items_in([0.0, 0.0, 256.0, 256.0]).into_iter().filter(|s| s.starts_with("VFXInstance") && s.contains(key)).count()
    };
    let (all, splashes) = (vfx(&d, "campaign_vfx_waterfall"), vfx(&d, "campaign_vfx_waterfall_splash"));
    assert!(splashes >= 1 && all - splashes >= 1, "{all} effect(s), {splashes} splash(es)");

    // Back: no falls, no pieces.
    d.history_mut().undo();
    d.tile_mut().finish_road_jobs();
    d.finish_shores();
    assert!(d.tile().river_falls(r).is_empty());
    assert_eq!(vfx(&d, "campaign_vfx_waterfall"), 0);
}

/// Undoing a duplicate with the copy selected: the viewport draws once with that selection before the tool takes the undo's, and asks
/// for the copy's transform, which the scene no longer has (it panicked: an undone Generate SiegeAI, user 2026-12-05).
#[test]
fn an_undone_item_has_no_transform() {
    let (_dir, mut d) = open();
    let b = d.tile().tscene().find_all("BUILDING_INSTANCE")[0];
    let copies = d.duplicate_all(&[b], None).unwrap();
    let last = d.tile().tscene().doc().elements().len() - 1;
    let at = |e: usize| SourceRef { doc: d.id(), item: item_of(e) };
    let (copy, end) = (at(copies[0]), at(last));
    assert!(d.item_transform(copy).is_some());
    d.history_mut().undo();
    assert!(last >= d.tile().tscene().doc().elements().len(), "the undo shrank the scene");
    assert!(d.item_transform(end).is_none());
    assert!(d.item_parent_transform(end).is_none());
}

/// *Has sea*: the tile's own tick on `tile.wce`'s root, one undo entry; cleared, its tile set says (this tile has none: no sea).
#[test]
fn has_sea_is_the_tiles_own_and_undoes() {
    let (_dir, mut d) = open();
    let _ = d.take_selection_hint();
    assert!(!d.tile().has_sea() && !d.tile().has_sea_set(), "no set, not ticked: no sea");
    assert!(d.set_has_sea(true));
    assert!(d.tile().has_sea() && d.tile().has_sea_set());
    assert!(String::from_utf8_lossy(&text(&d)).contains("wce_has_sea=\"true\""));
    // A tile-wide setting: the selection stays (a hint sent the user to the Inspector, on the file's root element, 2026-12-05).
    assert_eq!(d.take_selection_hint(), None, "doing it leaves the selection");
    d.history_mut().undo();
    assert!(!d.tile().has_sea(), "undone");
    assert_eq!(d.take_selection_hint(), None, "undoing it leaves the selection");
    d.history_mut().redo();
    assert!(d.tile().has_sea(), "redone");
    assert_eq!(d.take_selection_hint(), None, "redoing it leaves the selection");
    assert!(d.set_has_sea(false));
    assert!(!d.tile().has_sea() && !d.tile().has_sea_set(), "cleared: the tile set says");
}

/// *Stable vegetation*: a mark on `<Vegetation>`, one undo entry; cleared, BOB's way.
#[test]
fn stable_vegetation_is_the_tiles_own_and_undoes() {
    let (_dir, mut d) = open();
    assert!(!d.set_stable_vegetation(true) && !d.tile().stable_vegetation(), "no seeds: nothing to mark");
    let dir = tempfile::tempdir().unwrap();
    let seeds = r#"<Vegetation generation_seed="1" decal_generation_seed="2" vfx_generation_seed="3"/>"#;
    let at = TED.rfind("</").unwrap();
    std::fs::write(dir.path().join("tile.ted"), format!("{}{seeds}{}", &TED[..at], &TED[at..])).unwrap();
    std::fs::copy(_dir.path().join("height_map_0.png"), dir.path().join("height_map_0.png")).unwrap();
    let mut d = checked(TileProject::open(dir.path()).unwrap(), None);
    assert!(!d.tile().stable_vegetation(), "an existing tile stays as BOB lays it");
    assert!(d.set_stable_vegetation(true) && d.tile().stable_vegetation());
    d.history_mut().undo();
    assert!(!d.tile().stable_vegetation(), "undone");
    d.history_mut().redo();
    assert!(d.tile().stable_vegetation(), "redone");
    assert!(d.set_stable_vegetation(false) && !d.tile().stable_vegetation());
}

/// A siege map (a siege AI graph in it) without a major capture location is a problem of the AI hints; with none of the graph, nothing.
#[test]
fn a_siege_map_needs_a_major_capture_location() {
    use wce_tile_editor::tile_document::checks::CheckKind;
    let (_dir, mut d) = open();
    let says = |d: &mut TileDocument| d.run_checks().of(CheckKind::AiHints).any(|p| p.message.contains("major capture location"));
    assert!(!says(&mut d), "not a siege map yet");
    let graph = d.tile().tscene().scene_graph().unwrap();
    let (cx, cz) = (d.tile().extent_x() as f32 / 2.0, d.tile().extent_z() as f32 / 2.0);
    d.create("SiegeAINodeInstance", graph, &Create::Point(Float3::new(cx, 0.0, cz)), "").unwrap();
    let majors = d
        .tile()
        .tscene()
        .find_all("CaptureLocationInstance")
        .into_iter()
        .any(|e| d.tile().tscene().get(e, "type").as_deref() == Some("CLT_MAJOR"));
    assert_eq!(says(&mut d), !majors);
}

/// The tile generator's relief is a layer of its own over the tile's heights: flat at the edges, one undo entry, rerolled in place,
/// taken away again, its record saved beside the tile.
#[test]
fn a_generated_tile_lays_its_relief_as_its_own_layer_and_keeps_its_record() {
    let (dir, mut d) = open();
    let heights = |d: &TileDocument| {
        let f = d.project().height.as_ref().unwrap();
        (0..f.height()).flat_map(|y| (0..f.width()).map(move |x| f.metres(x, y))).collect::<Vec<_>>()
    };
    let (w, h) = {
        let f = d.project().height.as_ref().unwrap();
        (f.width() as usize, f.height() as usize)
    };
    let edge = |i: usize| i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1;
    let original = heights(&d);
    let before = d.history().position();
    assert!(d.generate_tile(7, Some("nothing")).is_err());
    let made = d.generate_tile(7, Some("plains")).unwrap();
    assert!(made.contains("profile plains, seed 7") && made.contains("landform: the tile spans"), "{made}");
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    let first = heights(&d);
    assert!(first.iter().zip(&original).enumerate().all(|(i, (a, b))| !edge(i) || (a - b).abs() < 0.01), "the edges as they were");
    assert!(first.iter().zip(&original).any(|(a, b)| (a - b).abs() > 1.0), "relief inside");
    assert_eq!(d.tile_gen_record().map(|r| (r.seed, r.profile.as_str())), Some((7, "plains")));

    // Generated again by the same seed: the same; rerolled: other relief, one layer still.
    d.generate_tile(7, Some("plains")).unwrap();
    assert!(heights(&d).iter().zip(&first).all(|(a, b)| (a - b).abs() < 1e-3));
    d.reroll_tile_stage("landform").unwrap();
    assert!(heights(&d).iter().zip(&first).any(|(a, b)| (a - b).abs() > 0.5));
    let owned = |d: &TileDocument| {
        d.project()
            .layers
            .as_ref()
            .and_then(|l| l.height.as_ref())
            .map_or(0, |s| s.layers.iter().filter(|l| l.owner.starts_with("tile_gen#")).count())
    };
    assert_eq!(owned(&d), 1);
    assert!(d.reroll_tile_stage("cliffs").unwrap_err().contains("no stage cliffs"));

    let here = wce_editor_core::document::SaveTarget { path: std::path::PathBuf::new() };
    d.save(&here).unwrap();
    let file = dir.path().join(wce_tile::tile_gen::record::FILE);
    let record = wce_tile::tile_gen::record::parse(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!((record.seed, record.rerolls_of("landform")), (7, 1));
    assert_eq!(TileProject::open(dir.path()).unwrap().tile_gen, Some(record));

    // Undone to before the first: the ground and no record; taken away: the same.
    while d.history().position() > before {
        d.history_mut().undo();
    }
    assert!(heights(&d).iter().zip(&original).all(|(a, b)| (a - b).abs() < 1e-3), "the ground as it was");
    assert_eq!(d.tile_gen_record(), None);
    d.history_mut().redo();
    assert!(d.remove_tile_gen());
    assert!(heights(&d).iter().zip(&original).all(|(a, b)| (a - b).abs() < 1e-3));
    assert_eq!((d.tile_gen_record(), owned(&d)), (None, 0));
    d.save(&here).unwrap();
    assert!(!file.exists(), "taken away with the record");
}

/// The forests stage's woods are biome areas marked with their stage, their biome taken into the tile; generating again replaces
/// them, taking the generator away removes them.
#[test]
fn a_generated_tiles_woods_are_biome_areas_of_its_forests_stage() {
    let (_dir, mut d) = open();
    let woods = |d: &TileDocument| {
        let doc = d.tile().tscene().doc();
        (0..doc.elements().len())
            .filter(|&e| doc.get(e, wce_tile::new_instances::GEN_STAGE).as_deref() == Some("forests"))
            .map(|e| doc.get(e, wce_tile::biomes::BIOME_ATTR).unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let mut found = None;
    for seed in 1..12 {
        let made = d.generate_tile(seed, Some("forest")).unwrap();
        if !woods(&d).is_empty() {
            found = Some((seed, made));
            break;
        }
    }
    let (seed, made) = found.expect("woods on some seed");
    assert!(made.contains("forests:"), "{made}");
    let first = woods(&d);
    assert!(first.iter().all(|b| d.tile_biomes().iter().any(|t| &t.name == b)), "{first:?}");
    assert_eq!(d.tile().biome_areas().len(), first.len());
    d.generate_tile(seed, Some("forest")).unwrap();
    assert_eq!(woods(&d), first, "the same again, not added");
    assert!(d.remove_tile_gen());
    assert!(woods(&d).is_empty());
}

/// A generated tile's cliffs are buildings of its cliffs stage (standing free where the stage put them): the same seed makes the same
/// ones, a reroll of the stage others, undo brings the first back, and taking the generator off takes them away.
#[test]
fn a_generated_tiles_cliff_pieces_are_buildings_of_its_cliffs_stage() {
    let (_dir, mut d) = open();
    let pieces = |d: &TileDocument| {
        let doc = d.tile().tscene().doc();
        (0..doc.elements().len())
            .filter(|&e| doc.get(e, wce_tile::new_instances::GEN_STAGE).as_deref() == Some("cliffs"))
            .map(|e| {
                assert_eq!(d.tile().tscene().type_of(e), "BUILDING_INSTANCE");
                assert_eq!(doc.get(e, "surface_mode").as_deref(), Some("MSM_FREEFORM"));
                let p = wce_tile::world_transform::world_transform(d.tile().tscene(), e).position;
                (doc.get(e, "key").unwrap_or_default(), format!("{:.2} {:.2} {:.2}", p.x, p.y, p.z))
            })
            .collect::<Vec<_>>()
    };
    let mut found = None;
    for seed in 1..16 {
        let made = d.generate_tile(seed, Some("rugged")).unwrap();
        if !pieces(&d).is_empty() {
            found = Some((seed, made));
            break;
        }
    }
    let (seed, made) = found.expect("cliffs on some seed");
    assert!(made.contains("cliffs: ") && made.contains(" set"), "{made}");
    let first = pieces(&d);
    assert!(first.iter().any(|(k, _)| k.starts_with("attila_cliff_")), "no kit packs here: the vanilla set; {first:?}");
    d.generate_tile(seed, Some("rugged")).unwrap();
    assert_eq!(pieces(&d), first, "the same again, not added");
    d.reroll_tile_stage("cliffs").unwrap();
    assert_ne!(pieces(&d), first, "rerolled");
    d.history_mut().undo();
    assert_eq!(pieces(&d), first, "undone");
    assert!(d.remove_tile_gen());
    assert!(pieces(&d).is_empty());
}

/// The roads stage on a road tile: a procedural road from road link to road link, marked with its stage; the kit's road painted in
/// the blend map and the ground types taken off under a layer of the stage's; generated again: replaced; undone or taken away: the
/// tile as it was.
#[test]
fn a_generated_road_tiles_road_goes_link_to_link_and_the_kits_painted_road_comes_off() {
    let (dir, _) = open();
    // A blend map and ground types with the kit's road painted along the row at z = 128 (channel 8, the road ground type).
    let (w, h) = (64u32, 64u32);
    let road_row = 32;
    let mut bytes = wce_formats::image_containers::TiffFile::ted_header(w, h);
    for y in 0..h {
        for _ in 0..w {
            let mut px = [0u16; 16];
            px[if y == road_row { 8 } else { 0 }] = u16::MAX;
            bytes.extend(px.iter().flat_map(|v| v.to_le_bytes()));
        }
    }

    std::fs::write(dir.path().join("blend_map.tif"), bytes).unwrap();
    let road_rgb = [255u8, 96, 0];
    let pixels = (0..h).flat_map(|y| (0..w).flat_map(move |_| if y == road_row { road_rgb } else { [0, 0, 0] })).collect();
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 8,
        color_type: 2,
        pixels,
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.path().join("ground_type_map.png"), png.write().unwrap()).unwrap();

    let mut p = TileProject::open(dir.path()).unwrap();
    let link = |x: i32, y: i32| {
        format!(
            "<TILE_LINK serialise_version='1' link_set='roads' x='{x}' y='{y}' base_x='1' base_y='0' is_entry='false' blend_size='64' \
             no_offline_blend='false' test='TLT_EQUALS'><blend_quad/></TILE_LINK>"
        )
    };
    let entry = format!(
        "<TILE serialise_version='3' location='terrain\\tiles\\battle\\roads\\2x2' tile_set='roads' width='2' height='2'>\
         <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/><TILE_LINKS>{}{}</TILE_LINKS></TILE>",
        link(-1, 0),
        link(2, 1),
    );
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.into_bytes()).unwrap());
    (p.info.cells_x, p.info.cells_y) = (2, 2);
    p.info.found = true;
    let mut d = checked(p, None);
    assert_eq!(d.tile_set_name(), "roads");

    let roads = |d: &TileDocument| {
        let doc = d.tile().tscene().doc();
        (0..doc.elements().len())
            .filter(|&e| doc.get(e, wce_tile::new_instances::GEN_STAGE).as_deref() == Some("roads"))
            .map(|e| {
                assert_eq!(d.tile().tscene().type_of(e), wce_tile::new_instances::ROAD_SPLINE);
                let line = d.tile().polygon_world_points(e).iter().map(|q| [q.x.round(), q.z.round()]).collect::<Vec<_>>();
                (doc.get(e, "road_type").unwrap_or_default(), line)
            })
            .collect::<Vec<_>>()
    };
    // The road's pixel of each map with the roads' own layers left out (their road is another test's).
    let painted = |d: &TileDocument| {
        let l = d.project().layers.as_ref();
        let i = (road_row * w + 28) as usize;
        let blend = l.and_then(|l| l.blend.as_ref()).map_or(u16::MAX, |s| s.composite(&|l| !l.owner.starts_with("road:"))[i * 16 + 8]);
        let ground = l
            .and_then(|l| l.ground.as_ref())
            .map_or(road_rgb.to_vec(), |s| s.composite(&|l| !l.owner.starts_with("road:"))[i * 4..i * 4 + 3].to_vec());
        (blend, ground)
    };
    assert_eq!(painted(&d), (u16::MAX, road_rgb.to_vec()));

    let before = d.history().position();
    let made = d.generate_tile(3, None).unwrap();
    assert!(made.contains("profile roads") && made.contains("from 2 road links"), "{made}");
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    let first = roads(&d);
    assert_eq!(first.len(), 1, "{first:?}");
    let line = &first[0].1;
    assert_eq!((line[0], line[line.len() - 1]), ([0.0, 192.0], [256.0, 64.0]), "from link to link");
    assert_eq!(painted(&d), (0, vec![0, 0, 0]), "the kit's road taken off");

    d.generate_tile(3, None).unwrap();
    assert_eq!(roads(&d), first, "the same again, not added");
    d.history_mut().undo();
    d.history_mut().undo();
    assert!(roads(&d).is_empty());
    assert_eq!(painted(&d), (u16::MAX, road_rgb.to_vec()), "undone: painted again");
    d.history_mut().redo();
    assert!(d.remove_tile_gen());
    assert!(roads(&d).is_empty());
    assert_eq!(painted(&d), (u16::MAX, road_rgb.to_vec()), "taken away: painted again");
}

/// A river tile generated: its kit river (along z = 192, from link to link, its bed painted in channel 0 with the deep water ground
/// type) replaced by a generated one between the same links, the kit's paint taken off, the kit river kept in the record and put
/// back by undo and by taking the generator off.
#[test]
fn a_generated_river_tiles_river_replaces_the_kits_and_taking_it_off_puts_the_kits_back() {
    let (dir, _) = open();
    // 8 m a pixel over the tile and its border: the row at z = 192 is 40.
    let (w, h) = (64u32, 64u32);
    let bed_rows = 39..=41;
    let mut bytes = wce_formats::image_containers::TiffFile::ted_header(w, h);
    for y in 0..h {
        for _ in 0..w {
            let mut px = [0u16; 16];
            px[if bed_rows.contains(&y) { 0 } else { 1 }] = u16::MAX;
            bytes.extend(px.iter().flat_map(|v| v.to_le_bytes()));
        }
    }

    std::fs::write(dir.path().join("blend_map.tif"), bytes).unwrap();
    let water_rgb = [0u8, 0, 255];
    let pixels = (0..h).flat_map(|y| (0..w).flat_map(move |_| if (39..=41).contains(&y) { water_rgb } else { [0, 0, 0] })).collect();
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 8,
        color_type: 2,
        pixels,
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.path().join("ground_type_map.png"), png.write().unwrap()).unwrap();

    let mut p = TileProject::open(dir.path()).unwrap();
    let link = |x: i32, y: i32| {
        format!(
            "<TILE_LINK serialise_version='1' link_set='river' x='{x}' y='{y}' base_x='1' base_y='0' is_entry='false' blend_size='64' \
             no_offline_blend='false' test='TLT_EQUALS'><blend_quad/></TILE_LINK>"
        )
    };
    let entry = format!(
        "<TILE serialise_version='3' location='terrain\\tiles\\battle\\river\\2x2' tile_set='river' width='2' height='2'>\
         <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/>\
         <TILE_LINK_TARGETS><TILE_LINK_TARGET serialise_version='1' tile_set='river' x='0' y='0'/>\
         <TILE_LINK_TARGET serialise_version='1' tile_set='river' x='1' y='0'/></TILE_LINK_TARGETS><TILE_LINKS>{}{}</TILE_LINKS></TILE>",
        link(-1, 0),
        link(2, 0),
    );
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.into_bytes()).unwrap());
    (p.info.cells_x, p.info.cells_y) = (2, 2);
    p.info.found = true;
    let mut d = checked(p, None);

    // The kit's river: plain (no bed of its own, no shore), from link to link.
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line = vec![Float3::new(-6.0, -3.0, 192.0), Float3::new(128.0, -3.0, 192.0), Float3::new(262.0, -3.0, 192.0)];
    let kit = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    for a in ["wce_bed", "wce_river_patch", "wce_shores"] {
        d.set_attribute(kit, a, "0");
    }

    let rivers = |d: &TileDocument| {
        let sc = d.tile().tscene();
        sc.find_all("SplineRiverInstance")
            .into_iter()
            .map(|e| {
                let line = d.tile().polygon_world_points(e).iter().map(|q| [q.x.round(), q.z.round()]).collect::<Vec<_>>();
                (sc.get(e, wce_tile::new_instances::GEN_STAGE), line)
            })
            .collect::<Vec<_>>()
    };
    let kit_rivers = rivers(&d);
    assert_eq!(kit_rivers.len(), 1);
    // The bed's pixel (z = 192, x = 128) of each map with the rivers' and roads' own layers left out.
    let painted = |d: &TileDocument| {
        let l = d.project().layers.as_ref();
        let i = (40 * w + 32) as usize;
        let ours = |o: &str| !o.starts_with("road:") && !o.starts_with("river:");
        let blend = l.and_then(|l| l.blend.as_ref()).map_or(u16::MAX, |s| s.composite(&|l| ours(&l.owner))[i * 16]);
        let ground =
            l.and_then(|l| l.ground.as_ref()).map_or(water_rgb.to_vec(), |s| s.composite(&|l| ours(&l.owner))[i * 4..i * 4 + 3].to_vec());
        (blend, ground)
    };
    assert_eq!(painted(&d), (u16::MAX, water_rgb.to_vec()));

    let before = d.history().position();
    let made = d.generate_tile(3, None).unwrap();
    assert!(made.contains("profile rivers") && made.contains("rivers: a river"), "{made}");
    assert_eq!(d.history().position(), before + 1, "one undo entry");
    let first = rivers(&d);
    assert_eq!(first.len(), 1, "the kit's river replaced: {first:?}");
    assert_eq!(first[0].0.as_deref(), Some("rivers"));
    let line = &first[0].1;
    assert_eq!((line[0], line[line.len() - 1]), ([-6.0, 192.0], [262.0, 192.0]), "from link to link");
    assert!(line.len() > 3 && line.iter().any(|p| (p[1] - 192.0).abs() > 4.0), "meandering: {line:?}");
    // Its water the stage's at every point: both links' here, as the links put its ends.
    let made_river = d.tile().tscene().find_all("SplineRiverInstance")[0];
    let water = d.river_profile(made_river).unwrap().points.iter().map(|q| q.water).collect::<Vec<_>>();
    assert!(water.iter().all(|w| (w - water[0]).abs() < 1e-3), "level from link to link: {water:?}");
    let stash = d.tile_gen_record().unwrap().stash.clone();
    assert_eq!(stash.len(), 1, "the kit's river kept");
    assert!(stash[0].text.starts_with("<SplineRiverInstance") && stash[0].river.len() >= 2);
    assert_eq!(painted(&d), (0, vec![0, 0, 0]), "the kit's bed paint taken off");

    d.generate_tile(3, None).unwrap();
    assert_eq!(rivers(&d), first, "the same again, not added");
    assert_eq!(d.tile_gen_record().unwrap().stash, stash, "kept once");
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(rivers(&d), kit_rivers, "undone: the kit's river back");
    assert_eq!(painted(&d), (u16::MAX, water_rgb.to_vec()), "undone: painted again");
    d.history_mut().redo();
    assert!(d.remove_tile_gen());
    assert_eq!(rivers(&d), kit_rivers, "taken off: the kit's river back");
    assert_eq!(painted(&d), (u16::MAX, water_rgb.to_vec()), "taken off: painted again");
    assert!(d.tile_gen_record().is_none());
}

/// The Generate tile panel's runs: off the editor's thread, laid when polled, the same as a run on it; results laid one after another
/// are one undo entry; a result made from a tile edited meanwhile is let go; what a record sets goes into its run and its file.
#[test]
fn a_generated_tile_made_off_the_thread_is_the_same_and_its_runs_join_in_one_undo_entry() {
    use wce_tile::tile_gen::record::Record;

    let (_dir, mut d) = open();
    let position = d.history().position();
    let mut record = Record::new(5, "rolling");
    d.start_tile_gen(record.clone()).unwrap();
    assert!(d.tile_gen_running());
    d.poll_tile_gen(true).expect("a result").unwrap();
    assert!(!d.tile_gen_running());
    let layers =
        |d: &TileDocument| d.project().layers.as_ref().and_then(|l| l.height.as_ref()).map(|s| s.composite(&|_| true)).unwrap_or_default();
    let first = layers(&d);
    let plain = record.clone();

    // A setting set: another run, joined with the first in one undo entry.
    record.set("forests", "cover", Some(toml::Value::Float(0.3)));
    d.start_tile_gen(record.clone()).unwrap();
    let made = d.poll_tile_gen(true).unwrap().unwrap();
    assert!(made.contains("30 %") || made.contains("forests: "), "{made}");
    assert_eq!(d.tile_gen_record(), Some(&record));
    assert_eq!(d.history().position(), position + 1, "one undo entry for both runs");
    d.history_mut().undo();
    assert!(d.tile_gen_record().is_none());

    // The first record on the editor's thread: the same heights.
    d.generate_tile_with(plain).unwrap();
    assert_eq!(layers(&d), first, "{made}");
    d.history_mut().undo();

    // Edited while it ran: its result goes.
    d.start_tile_gen(record.clone()).unwrap();
    d.generate_tile(9, Some("plains")).unwrap();
    assert!(d.poll_tile_gen(true).is_none(), "a run on the editor's thread lets the waiting one go");
    d.start_tile_gen(record.clone()).unwrap();
    assert!(d.remove_tile_gen());
    assert!(d.poll_tile_gen(true).unwrap().is_err());
    assert!(d.tile_gen_record().is_none());
}

/// A height patch owns a height layer made from it: drawn, it raises the ground inside its outline; a setting changed remakes it;
/// deleted, its layer goes; undone, it comes back; Save for Assembly Kit keeps its heights and drops the element.
#[test]
fn a_height_patch_raises_the_ground_inside_it_and_its_layer_follows_it() {
    let (_dir, mut d) = open();
    let (ex, ez) = (d.project().extent_x() as f32, d.project().extent_z() as f32);
    let (cx, cz, r) = (ex * 0.5, ez * 0.5, ex.min(ez) * 0.3);
    let at = |d: &TileDocument, x: f32, z: f32| d.tile().terrain_height(x, z);
    let (mid0, out0) = (at(&d, cx, cz), at(&d, cx + r * 1.5, cz));
    let pts = (0..12)
        .map(|k| {
            let a = std::f32::consts::TAU * k as f32 / 12.0;
            Float3::new(cx + r * a.cos(), 0.0, cz + r * a.sin())
        })
        .collect::<Vec<_>>();
    let graph = d.tile().tscene().scene_graph().unwrap();
    let attrs = BTreeMap::from([("patch_height".to_owned(), "12".to_owned()), ("patch_roughness".to_owned(), "0".to_owned())]);
    let p = d.create_with(wce_tile::new_instances::HEIGHT_PATCH, graph, &Create::Line(pts.clone()), "", &attrs).unwrap();
    d.refresh_terrain();
    let mid = at(&d, cx, cz);
    assert!((mid - mid0 - 12.0).abs() < 0.3, "{mid0} -> {mid}");
    assert!((at(&d, cx + r * 1.5, cz) - out0).abs() < 1e-3, "outside as it was");
    let owners = |d: &TileDocument| {
        d.project()
            .layers
            .as_ref()
            .and_then(|l| l.height.as_ref())
            .map(|s| s.layers.iter().filter(|l| l.owner.starts_with("height_patch#")).map(|l| l.owner.clone()).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    assert_eq!(owners(&d).len(), 1);
    assert!(owners(&d)[0].starts_with("height_patch#1#"), "{:?}", owners(&d));

    // A basin instead: down.
    assert!(d.set_attribute(p, "patch_shape", "basin"));
    d.refresh_terrain();
    assert!((at(&d, cx, cz) - mid0 + 12.0).abs() < 0.3);

    // Kept by Save for Assembly Kit as the heights it makes.
    let (ted, report) = wce_tile::project_files::to_ted(d.tile().tscene().save()).unwrap();
    assert!(!String::from_utf8_lossy(&ted).contains("WceHeightPatch"));
    assert!(report.polyfilled.iter().any(|l| l.contains("height patch")), "{report:?}");

    // Deleted: its layer goes; undone: back.
    assert!(d.remove_items(&[p]));
    d.refresh_terrain();
    assert!(owners(&d).is_empty());
    assert!((at(&d, cx, cz) - mid0).abs() < 1e-3, "the ground as it was");
    d.history_mut().undo();
    d.refresh_terrain();
    assert_eq!(owners(&d).len(), 1);
    assert!((at(&d, cx, cz) - mid0 + 12.0).abs() < 0.3);
}

/// A river tile whose kit river cuts its own bed (its terrain patch on, a layer of its own): the generator fills the old bed from the
/// tile's ground without that cut, since the kit river and its layer go when the generated river takes its place (read with the cut,
/// the fill was laid over ground without it and rose by the cut's depth over its banks: a strip with a cliff at its edge).
#[test]
fn a_generated_river_fills_a_kit_rivers_own_cut_bed_from_the_ground_without_it() {
    let (dir, _) = open();
    // Flat ground, as the kit's river tiles have round their rivers: the bed's cut stays within the old bed the stage fills.
    let (w, h) = (64u32, 64u32);
    let png = wce_formats::png_file::PngFile {
        width: w,
        height: h,
        bit_depth: 16,
        color_type: 0,
        pixels: (0..w * h).flat_map(|_| 0u16.to_be_bytes()).collect(),
        pixels_edited: true,
        ..Default::default()
    };
    std::fs::write(dir.path().join("height_map_0.png"), png.write().unwrap()).unwrap();
    let mut p = TileProject::open(dir.path()).unwrap();
    let link = |x: i32, y: i32| {
        format!(
            "<TILE_LINK serialise_version='1' link_set='river' x='{x}' y='{y}' base_x='1' base_y='0' is_entry='false' blend_size='64' \
             no_offline_blend='false' test='TLT_EQUALS'><blend_quad/></TILE_LINK>"
        )
    };
    let entry = format!(
        "<TILE serialise_version='3' location='terrain\\tiles\\battle\\river\\2x2' tile_set='river' width='2' height='2'>\
         <TEXTURE_GROUP red='grass' green='mud' blue='forest' alpha='rock'/><VARIATIONS/>\
         <TILE_LINK_TARGETS><TILE_LINK_TARGET serialise_version='1' tile_set='river' x='0' y='0'/>\
         <TILE_LINK_TARGET serialise_version='1' tile_set='river' x='1' y='0'/></TILE_LINK_TARGETS><TILE_LINKS>{}{}</TILE_LINKS></TILE>",
        link(-1, 0),
        link(2, 0),
    );
    p.entry = Some(wce_formats::tile_entry::TileEntry::parse(entry.into_bytes()).unwrap());
    (p.info.cells_x, p.info.cells_y) = (2, 2);
    p.info.found = true;
    let mut d = checked(p, None);

    // The kit's river with a bed of its own (as the editor draws one), from link to link.
    let graph = d.tile().tscene().scene_graph().unwrap();
    let line = vec![Float3::new(-6.0, -3.0, 192.0), Float3::new(128.0, -3.0, 192.0), Float3::new(262.0, -3.0, 192.0)];
    let kit = d.create("SplineRiverInstance", graph, &Create::Line(line), "").unwrap();
    d.set_attribute(kit, "wce_shores", "0");
    d.tile_mut().finish_road_jobs();

    let heights = |d: &TileDocument, keep: &dyn Fn(&str) -> bool| {
        d.project().layers.as_ref().and_then(|l| l.height.as_ref()).unwrap().composite(&|l| keep(&l.owner))
    };
    let raw = heights(&d, &|_| false);
    let cut = heights(&d, &|o| o.starts_with("river:")).iter().zip(&raw).map(|(c, r)| r - c).fold(0.0f32, f32::max);
    assert!(cut > 2.0, "the kit river cuts its bed: {cut}");

    // The old bed's middle away from the new river and the edges, over a few seeds (each meanders its own way), each generated from
    // the kit's river (undone after it: generated again, the kit's river is in the record and its layer gone already).
    let (w, mpp, border) = {
        let p = d.project();
        (p.height.as_ref().unwrap().width() as usize, p.mpp_x(), p.border_m())
    };
    let mut seen = 0;
    for seed in 1..12 {
        // Swinging far and in a narrow valley: the old bed's middle lies past the new valley's reach, where only the fill acts.
        let sets = [("meander", toml::Value::Float(0.6)), ("valley", toml::Value::Float(40.0))];
        let sets = sets.into_iter().map(|(k, v)| ("rivers".to_owned(), k.to_owned(), v)).collect();
        let record = wce_tile::tile_gen::record::Record { seed, profile: "rivers".to_owned(), sets, ..Default::default() };
        d.generate_tile_with(record).unwrap();
        d.tile_mut().finish_road_jobs();
        let made = d.tile().tscene().find_all("SplineRiverInstance")[0];
        let new = d.tile().polygon_world_points(made).iter().map(|q| [f64::from(q.x), f64::from(q.z)]).collect::<Vec<_>>();
        let rivers = heights(&d, &|o| o == "tile_gen#rivers");
        for (i, (v, r)) in rivers.iter().zip(&raw).enumerate() {
            let p = [(i % w) as f64 * mpp - border, (i / w) as f64 * mpp - border];
            let away = wce_tile::river_tile_gen::distance_to_line(p, &wce_tile::river_tile_gen::smooth_line(&new, 4)) > 45.0;
            if (p[1] - 192.0).abs() < 4.0 && (80.0..176.0).contains(&p[0]) && away {
                assert!(v - r < cut * 0.5, "seed {seed}: the old bed at {p:?} raised by {} over the ground (cut {cut})", v - r);
                seen += 1;
            }
        }

        d.history_mut().undo();
        d.tile_mut().finish_road_jobs();
    }

    assert!(seen > 0, "no seed left the old bed away from the new river");
}
