//! Tests of the scene layer. `scene_dump` compares the environment and clouds with the C++ code over the game's files, and `half_sweep`
//! the half-float conversion over every float.

use wce_formats::xml_doc::XmlDoc;
use wce_foundation::math::{Float3, Float4x4, translation};
use wce_scene::clouds::{CloudField, cloud_texture, generate_clouds};
use wce_scene::environment::{blend_environments, build_scurve, colour_matrix, parse_graphics_options, read_environment};
use wce_scene::half::f32_to_f16;
use wce_scene::render_scene::{
    Kind, LfMap, MeshInstance, Overlay, Payload, RenderScene, SkinnedInstance, SourceRef, StructureChange, Terrain, overlay_colour,
};

const ENVIRONMENT: &str = "<ENVIRONMENT>\
<LIGHTING sun_direction_azimuth='90' sun_direction_elevation='0' sun_colour='rgb(1,0.5,0.25)' use_custom_ambient_cube_colours='false'/>\
<SKYGEN sky_colour_scale='2.5'/>\
<FOG volume_fog_colour='argb(0.1,0.2,0.3,0.4)'/>\
<HDR low_tones_bias_red='0.2' high_tones_bias_blue='0.9'/>\
<DEPTH_OF_FIELD DOF_focus='variance(1,50)'/>\
<SKY_DOME><CLOUD_PLANE_MESH name='Far Clouds' grid_size='4' cloud_density='1' cloud_velocity='100' cloud_rotation='0.5'>\
<CLOUD probability='1'><CLOUD_ELEMENT enabled='true' scale='2' offset_x='0.5'/><CLOUD_ELEMENT enabled='false'/></CLOUD>\
</CLOUD_PLANE_MESH></SKY_DOME>\
<WEATHER definition_name='rain_heavy' wind_dir_random='true'/></ENVIRONMENT>";

#[test]
fn half_floats() {
    assert_eq!(f32_to_f16(1.0), 0x3C00);
    assert_eq!(f32_to_f16(-2.0), 0xC000);
    assert_eq!(f32_to_f16(65504.0), 0x7BFF);
    assert_eq!(f32_to_f16(65520.0), 0x7C00);
    assert_eq!(f32_to_f16(5.960_464_5e-8), 0x0001);
    assert_eq!(f32_to_f16(2.980_232_2e-8), 0x0000);
    assert_eq!(f32_to_f16(f32::NAN) & 0x7E00, 0x7E00);
    assert_eq!(f32_to_f16(1.0 + 1.0 / 2048.0), 0x3C00);
}

#[test]
fn environment_reading_and_mapping() {
    let e = read_environment(&XmlDoc::parse(ENVIRONMENT.as_bytes().to_vec()).unwrap());
    assert_eq!((e.sun_azimuth, e.sun_colour, e.use_custom_ambient), (90.0, Float3::new(1.0, 0.5, 0.25), false));
    assert!(e.has_sky && e.wind_dir_random);
    assert_eq!((e.sky_colour_scale, e.volume_fog_colour, e.dof_focus), (2.5, [0.1, 0.2, 0.3, 0.4], [1.0, 50.0]));
    assert_eq!((e.low_tones_bias[0], e.high_tones_bias[2], e.weather_definition.as_str()), (0.2, 0.9, "rain_heavy"));
    assert!((e.to_sun().x - 1.0).abs() < 1e-6);

    assert_eq!(colour_matrix(&Default::default(), 1.0), Float4x4::IDENTITY);
    let curve = build_scurve(&e);
    assert_eq!((curve[0], curve[255 * 4], curve[3]), (0, 0x3C00, 0));

    let mut b = e.clone();
    b.sun_azimuth = 350.0;
    b.fog_clear_distance = 0.0;
    let mid = blend_environments(&e, &b, 0.5);
    assert_eq!((mid.sun_azimuth, mid.fog_clear_distance), (40.0, 5000.0));
    assert_eq!(mid.weather_definition, b.weather_definition);

    let options = parse_graphics_options("gfx_gamma_setting 1.8;\r\ngfx_vignette false;\ngfx_shadow_quality 9;\nbroken\n");
    assert_eq!((options.gamma, options.vignette, options.shadow_quality, options.ssao), (1.8, false, 5, true));
    assert!(e.three_kingdoms.is_none());
}

/// A Three Kingdoms `environment_file` (its layout, made-up values): lowercase blocks, colours as child elements.
const ENVIRONMENT_3K: &str = r"<environment_file serialise_version='12' environment_prefab='prefabs\3k_sky_test.bmd' time_of_day='12.0'>
	<lighting serialise_version='7' sun_colour_scale='40000.0' sun_direction_azimuth='45.0' sun_direction_elevation='30.0' sky_colour_scale='100000.0'>
		<sun_colour r='1.0' g='0.5' b='0.25'/>
		<ambient_cube_top r='0.1' g='0.2' b='0.3'/>
	</lighting>
	<post_processing serialise_version='4' lut_texture_file='blue1' lut_texture_file_2='blue2' saturation_r='0.9' saturation_g='0.8' saturation_b='0.7' hue='5.0'>
		<overlay r='1.0' g='0.9' b='0.8'/>
	</post_processing>
	<bloom serialise_version='1' bloom_threshold='2.5' bloom_strength='0.1'/>
	<tone_mapping serialise_version='4' brightness='1.3' burn='0.05' auto_exposure='true' target_exposure='-3.5' adaptation_speed_up='0.1'
		adaptation_speed_down='0.2' max_relative_correction='0.15' sensitivity='0.4'/>
	<sunsky serialise_version='2' sky_colour_scale='1.5' horizon_decay='0.54' render_skydome='true'>
		<sky_colour r='0.15' g='0.3' b='0.75'/>
	</sunsky>
	<legacy_fog serialise_version='2' fog_distance_start='30.0' fog_distance_strength='0.002' fog_distance_scale='0.7' fog_height_top='90.0' fog_height_strength='0.4' fog_clear_distance='12.0' fog_colour_blend='0.25'>
		<volume_fog_colour r='0.4' g='0.5' b='0.6' a='1.0'/>
	</legacy_fog>
	<weather serialise_version='5' wind_dir_degrees='262.5' definition_name='dry gusty'/>
	<sun_mesh serialise_version='2' sun_texture='moondisk1.dds' sun_scale='0.2' sun_flare='0.5' sun_brightness_factor='0.001'/>
</environment_file>";

#[test]
fn three_kingdoms_environment_reading() {
    let e = read_environment(&XmlDoc::parse(ENVIRONMENT_3K.as_bytes().to_vec()).unwrap());
    assert_eq!((e.sun_azimuth, e.sun_elevation, e.sun_colour_scale), (45.0, 30.0, 40000.0));
    assert_eq!((e.sun_colour, e.ambient_top), (Float3::new(1.0, 0.5, 0.25), Float3::new(0.1, 0.2, 0.3)));
    assert_eq!((e.saturation, e.overlay, e.hue), (Float3::new(0.9, 0.8, 0.7), Float3::new(1.0, 0.9, 0.8), 5.0));
    assert!(e.has_sky);
    assert_eq!((e.sky_colour, e.sky_colour_scale, e.horizon_decay), (Float3::new(0.15, 0.3, 0.75), 1.5, 0.54));
    assert_eq!((e.wind_dir_degrees, e.weather_definition.as_str()), (262.5, "dry gusty"));
    let tk = e.three_kingdoms.expect("a Three Kingdoms file");
    assert_eq!((tk.lut.as_str(), tk.lut_2.as_str(), tk.prefab.as_str()), ("blue1", "blue2", r"prefabs\3k_sky_test.bmd"));
    assert_eq!((e.sun_texture.as_str(), e.sun_scale, tk.sun_brightness), ("moondisk1.dds", 0.2, 0.001));
    assert_eq!((tk.brightness, tk.burn), (1.3, 0.05));
    assert_eq!((tk.auto_exposure, tk.target_exposure, tk.max_relative_correction, tk.sensitivity), (true, -3.5, 0.15, 0.4));
    assert_eq!((tk.adaptation_speed_up, tk.adaptation_speed_down), (0.1, 0.2));
    assert_eq!((tk.bloom_threshold, tk.bloom_strength, tk.render_skydome, tk.sky_light_scale), (2.5, 0.1, true, 100_000.0));
    assert_eq!((e.fog_distance_start, e.fog_distance_strength, e.fog_distance_scale), (30.0, 0.002, 0.7));
    assert_eq!((e.fog_height_top, e.fog_height_strength, e.fog_clear_distance, e.fog_colour_blend), (90.0, 0.4, 12.0, 0.25));
    assert_eq!(e.volume_fog_colour, [0.4, 0.5, 0.6, 1.0]);
}

#[test]
fn a_three_kingdoms_environment_without_a_look_up_table_has_the_releases_default() {
    let e = read_environment(&XmlDoc::parse(b"<environment_file><tone_mapping brightness='1.0'/></environment_file>".to_vec()).unwrap());
    let tk = e.three_kingdoms.expect("a Three Kingdoms file");
    assert_eq!((tk.lut.as_str(), tk.lut_2.as_str(), tk.fog, tk.auto_exposure), ("default", "default", None, false));
    assert_eq!(tk.sun_brightness, 1.0);
}

#[test]
fn a_campaign_group_is_read_at_the_campaigns_hour() {
    let environment =
        |hour: &str, scale: &str| format!("<environment time_of_day='{hour}'><lighting sun_colour_scale='{scale}'/></environment>");
    let group = format!(
        "<environment_group_file time_of_day='4.0'>{}{}{}</environment_group_file>",
        environment("4.0", "100.0"),
        environment("17.0", "40000.0"),
        environment("23.0", "200.0")
    );
    assert_eq!(read_environment(&XmlDoc::parse(group.into_bytes()).unwrap()).sun_colour_scale, 40000.0);
}

#[test]
fn clouds() {
    let e = read_environment(&XmlDoc::parse(ENVIRONMENT.as_bytes().to_vec()).unwrap());
    let plane = &e.cloud_planes[0];
    assert!(plane.far_plane);
    assert_eq!(cloud_texture(plane, 1), "rigidmodels/skybox/cloudsets/cloudset_1/far2.dds");

    // Density 1: every cell of the (4 + 2)^2 grid gets a cloud of one enabled element.
    let clouds = generate_clouds(plane, 5);
    assert_eq!(clouds.len(), 36);
    assert_eq!(clouds, generate_clouds(plane, 5));
    assert_ne!(clouds, generate_clouds(plane, 6));

    // cloud_velocity 100 drifts a cloud 10 rad/s (cloud_velocity * 0.1, +-2.5%), not 100.
    let mut field = CloudField::default();
    field.reset(plane, 5);
    let before = field.instances()[0].t2[0];
    field.update(plane, 0.001);
    let moved = field.instances()[0].t2[0] - before;
    assert!((0.00975..=0.01025).contains(&moved), "{moved}");

    let mut field = CloudField::default();
    field.reset(plane, 5);
    for _ in 0..100 {
        field.update(plane, 1.0);
    }

    assert!(!field.instances().is_empty());
}

#[test]
fn render_scene() {
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(7, "doc");
    let source = SourceRef { doc: 7, item: 3 };
    let mesh = scene.add(layer, Float4x4::IDENTITY, Payload::MeshInstance(MeshInstance::default()), source);
    let terrain = scene.add(layer, Float4x4::IDENTITY, Payload::Terrain(Terrain::flat(10.0, "grass.dds", 4.0)), SourceRef::default());
    let overlay = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(Overlay::default()), source);
    assert_eq!(scene.entities_of(source), [mesh, overlay]);
    assert_eq!(scene.find(terrain).map(|e| e.kind()), Some(Kind::Terrain));

    let (revision, structure, terrain_rev) = (scene.revision(), scene.structure_revision(), scene.terrain_revision());
    let content = scene.content_revision();
    let mut cursor = 0;
    assert_eq!(scene.moved_since(&mut cursor), Some(vec![]));
    scene.update_world(mesh, translation(Float3::new(1.0, 0.0, 0.0)));
    scene.update_payload(terrain, Payload::Terrain(Terrain::default()));
    scene.update_payload(overlay, Payload::Overlay(Overlay::default()));
    assert_eq!((scene.revision(), scene.structure_revision(), scene.terrain_revision()), (revision + 3, structure, terrain_rev + 1));

    // An overlay's payload and place are no content; a mesh's and a terrain's are, and an entity added.
    assert_eq!(scene.content_revision(), content + 2);
    assert_eq!(scene.moved_since(&mut cursor), Some(vec![mesh]));
    assert_eq!(scene.moved_since(&mut cursor), Some(vec![]));
    assert_eq!(scene.moved_since(&mut 99), None);
    scene.update_world(overlay, translation(Float3::new(0.0, 1.0, 0.0)));
    assert_eq!(scene.content_revision(), content + 2);
    assert_eq!(scene.moved_since(&mut cursor), Some(vec![overlay]), "moved all the same");

    // A pose moves nothing on, past the first, which lists the entity; ids removed together are ranges, which the renderer can follow.
    let skinned = || SkinnedInstance {
        parts: Default::default(),
        palette: Default::default(),
        bones: Default::default(),
        casts_shadow: true,
        faction_colours: [[0.0; 3]; 4],
        wounds: Default::default(),
    };

    let (soldier, other) = (
        scene.add(layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), source),
        scene.add(layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), source),
    );
    scene.update_pose(soldier, Float4x4::IDENTITY, skinned());
    let (revision, structure) = (scene.revision(), scene.structure_revision());
    let mut moved = 0;
    scene.moved_since(&mut moved);
    let pose = translation(Float3::new(2.0, 0.0, 0.0));
    let posed = scene.pose_revision();
    scene.update_pose(soldier, pose, skinned());
    assert_eq!((scene.revision(), scene.structure_revision()), (revision, structure));
    assert_eq!(scene.find(soldier).map(|e| e.world), Some(pose));
    assert_ne!(scene.pose_revision(), posed);
    assert_eq!(scene.moved_since(&mut moved), Some(vec![]));

    let mut changes = 0;
    scene.structure_since(&mut changes);
    scene.remove_ids(&[other, soldier]);
    assert_eq!(scene.structure_since(&mut changes), Some(vec![StructureChange::Removed(soldier..other + 1)]));

    scene.clear_layer_except(layer, terrain);
    assert_eq!(scene.entities().len(), 1);
    assert!(scene.find(mesh).is_none() && scene.find(terrain).is_some());

    let entity = scene.find(terrain).unwrap().clone();
    assert!(scene.drawable(&entity) && scene.pickable(&entity));
    scene.layer_mut(layer).unwrap().locked = true;
    assert!(scene.drawable(&entity) && !scene.pickable(&entity));
    scene.set_layer_visible(layer, false);
    assert!(!scene.drawable(&entity));

    scene.remove_layer(layer);
    assert!(scene.entities().is_empty() && scene.layers().is_empty());
    assert_eq!(overlay_colour(0.25, 0.5, 1.2, 1.0), 0xFFFF_8040);

    let mut lines = Overlay::default();
    lines.box_wire(Float3::default(), Float3::new(1.0, 1.0, 1.0), 0);
    lines.polygon_outline(&[Float3::default(), Float3::new(1.0, 0.0, 0.0), Float3::new(0.0, 0.0, 1.0)], true, 0);
    assert_eq!(lines.lines.len(), 24 + 6);
}

#[test]
fn structure_log() {
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(1, "context");
    let mut cursor = 0;
    let _ = scene.structure_since(&mut cursor);
    let ids: Vec<_> = (0..6)
        .map(|_| scene.add(layer, Float4x4::IDENTITY, Payload::MeshInstance(MeshInstance::default()), SourceRef::default()))
        .collect();

    // Additions are not logged (their ids follow the last one seen); removals by ranges are, one pass for all.
    assert_eq!(scene.structure_since(&mut cursor), Some(vec![]));
    scene.remove_ranges(&[ids[4]..ids[5] + 1, ids[0]..ids[2]]);
    assert_eq!(scene.entities().iter().map(|e| e.id).collect::<Vec<_>>(), [ids[2], ids[3]]);
    assert!(scene.find(ids[3]).is_some() && scene.find(ids[0]).is_none());
    assert_eq!(
        scene.structure_since(&mut cursor),
        Some(vec![StructureChange::Removed(ids[0]..ids[2]), StructureChange::Removed(ids[4]..ids[5] + 1)])
    );
    scene.remove_range(ids[3]..ids[4]);
    assert_eq!(scene.structure_since(&mut cursor), Some(vec![StructureChange::Removed(ids[3]..ids[4])]));

    // A payload of another kind, and anything else.
    scene.update_payload(ids[2], Payload::Overlay(Overlay::default()));
    scene.set_layer_visible(layer, false);
    assert_eq!(scene.structure_since(&mut cursor), Some(vec![StructureChange::Payload(ids[2]), StructureChange::Other]));
    assert_eq!(scene.structure_since(&mut 999), None);
}

#[test]
fn lf_map_and_ground() {
    // 3 x 2 samples 10 apart from (100, 200): values 0, 65535 ... scaled by 30, less 5.
    let lf = LfMap {
        x0: 100.0,
        z0: 200.0,
        step: 10.0,
        nx: 3,
        nz: 2,
        values: wce_scene::render_scene::LfSamples::new(vec![0, 65535, 0, 65535, 65535, 65535]),
        scale: 30.0,
        offset: 5.0,
        ..Default::default()
    };
    assert!((lf.height_at(100.0, 200.0) + 5.0).abs() < 1e-4);
    assert!((lf.height_at(105.0, 200.0) - 10.0).abs() < 1e-3);
    assert!((lf.height_at(105.0, 205.0) - 17.5).abs() < 1e-3);
    assert!((lf.height_at(-1e6, 200.0) + 5.0).abs() < 1e-4, "clamped");
    assert_eq!(lf.range(100.0, 200.0, 101.0, 201.0), (-5.0, 25.0));

    // The same samples with a z step of its own (a campaign map's, the hex world's): row 1 at z 220, halfway at 210.
    let tall = LfMap { step_z: 20.0, ..lf.clone() };
    assert!((tall.height_at(105.0, 210.0) - 17.5).abs() < 1e-3);
    assert!((tall.height_at(100.0, 220.0) - 25.0).abs() < 1e-3);
    assert_eq!(tall.range(100.0, 215.0, 101.0, 216.0), (-5.0, 25.0));

    // The ground an edit of the samples is felt on: up to the samples next to them, without end past the map's edge.
    assert_eq!(lf.reach([1, 1, 2, 2]), [100.0, 200.0, 120.0, f32::MAX]);
    assert_eq!(lf.reach([0, 0, 1, 1]), [f32::MIN, f32::MIN, 110.0, 210.0]);
    let nowhere = lf.reach([0; 4]);
    assert!(nowhere[0] > nowhere[2]);

    // What was edited since a revision, and that it isn't known for one from before the edits remembered.
    assert_eq!(lf.values.changed_since(0), (Some([0; 4]), 0));
    lf.values.touched([0, 0, 1, 1]);
    lf.values.touched([1, 1, 2, 2]);
    assert_eq!(lf.values.changed_since(0), (Some([0, 0, 2, 2]), 2));
    assert_eq!(lf.values.changed_since(1), (Some([1, 1, 2, 2]), 2));
    for _ in 0..300 {
        lf.values.touched([2, 0, 3, 1]);
    }
    assert_eq!(lf.values.changed_since(1), (None, 302));
    assert_eq!(lf.values.changed_since(300), (Some([2, 0, 3, 1]), 302));

    // A 2 x 2 grid (heights 0, 1 / 2, 3) turned a quarter about y and moved: world (x, z) = (z + 50, -x + 60).
    let t = Terrain {
        nx: 2,
        nz: 2,
        origin_x: 0.0,
        origin_z: 0.0,
        step: 10.0,
        heights: std::sync::Arc::new(vec![0.0, 1.0, 2.0, 3.0]),
        ..Default::default()
    };
    let mut w = Float4x4::IDENTITY;
    w.m[0] = [0.0, 0.0, 1.0, 50.0];
    w.m[2] = [-1.0, 0.0, 0.0, 60.0];
    // Local (10, 0) is world (50, 50): height 1; local (0, 10) is world (60, 60): height 2.
    assert!((t.ground_at(&w, 50.0, 50.0).unwrap() - 1.0).abs() < 1e-5);
    assert!((t.ground_at(&w, 60.0, 60.0).unwrap() - 2.0).abs() < 1e-5);
    assert!(t.ground_at(&w, 0.0, 0.0).is_none());
    let with_lf = Terrain { lf: Some(std::sync::Arc::new(lf)), ..t };
    assert!((with_lf.ground_at(&w, 50.0, 50.0).unwrap() - (1.0 - 5.0)).abs() < 1e-4, "the LF clamped to its first sample");
}

#[test]
fn every_scene_has_its_own_uid_even_where_another_was_dropped() {
    let mut seen = std::collections::HashSet::new();
    let mut slot = None;
    for _ in 0..4 {
        // A scene made in the slot of the one before (as the thumbnailer's jobs are): its address may repeat, its uid does not.
        slot = Some(RenderScene::default());
        assert!(seen.insert(slot.as_ref().unwrap().uid()));
    }

    let a = slot.unwrap();
    let b = a.clone();
    assert_ne!(a.uid(), b.uid(), "a clone is a scene of its own");
}

#[test]
fn carried_effects_are_told_once() {
    let mut scene = RenderScene::default();
    let layer = scene.add_layer(1, "effects");
    let id =
        scene.add(layer, Float4x4::IDENTITY, Payload::VfxEmitter(wce_scene::render_scene::VfxEmitter::default()), SourceRef::default());
    let mut cursor = 0;
    assert!(scene.carried_since(&mut cursor).is_empty());

    let mut world = Float4x4::IDENTITY;
    world.m[0][3] = 3.0;
    scene.update_emitter(id, world);
    assert!(scene.carried_since(&mut cursor).is_empty(), "an effect on a bone leaves its particles behind");
    world.m[2][3] = -2.0;
    scene.carry_emitter(id, world);
    assert_eq!(scene.carried_since(&mut cursor), [(id, Float3::new(0.0, 0.0, -2.0))]);
    assert_eq!(scene.find(id).unwrap().world, world);
    assert!(scene.carried_since(&mut cursor).is_empty());
    assert!(scene.carried_since(&mut 99).is_empty(), "another scene's cursor");
}
