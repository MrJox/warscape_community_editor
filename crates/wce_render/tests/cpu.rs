//! Tests of the renderer's CPU side. `render_cpu_dump` compares the wind and the environment mapping with the C++ code over the game's files.

use std::collections::BTreeMap;

use wce_assets::weather_vfx::WeatherDefinition;
use wce_render::cbuffers::{ConstantBuffers, Var};
use wce_render::environment_apply::{apply_environment, set_fog_3k_amount, set_tone_mapping_3k};
use wce_render::wind::WindSim;
use wce_scene::environment::{EnvironmentParams, ThreeKingdomsFog, ThreeKingdomsPost};

#[test]
fn constant_buffers() {
    let mut cbs = ConstantBuffers::default();
    let vars = BTreeMap::from([("a".to_owned(), Var { offset: 0, size: 8 }), ("b".to_owned(), Var { offset: 16, size: 4 })]);
    cbs.declare("cb", 20, &vars);
    cbs.declare("cb", 8, &BTreeMap::from([("a".to_owned(), Var { offset: 4, size: 4 })]));
    assert_eq!(cbs.find("cb").unwrap().cpu.len(), 32);
    assert!(cbs.has("cb", "a") && !cbs.has("cb", "c"));

    cbs.find_mut("cb").unwrap().dirty = false;
    cbs.set_f("cb", "a", &[1.0, 2.0, 3.0]);
    let buffer = cbs.find("cb").unwrap();
    assert!(buffer.dirty);
    assert_eq!(&buffer.cpu[..12], &[0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 0, 0]);

    cbs.find_mut("cb").unwrap().dirty = false;
    cbs.set_f("cb", "a", &[1.0, 2.0]);
    assert!(!cbs.find("cb").unwrap().dirty);

    cbs.set_i("cb", "c", 1);
    cbs.set_i("cb", "c", 2);
    cbs.set_i("other", "x", 2);
    assert_eq!(cbs.missing(), ["cb.c", "other.x"]);
}

#[test]
fn environment_mapping() {
    let mut cbs = ConstantBuffers::default();
    cbs.declare("fog_VS_PS", 16, &BTreeMap::from([("g_fog_height_top".to_owned(), Var { offset: 0, size: 4 })]));
    apply_environment(&EnvironmentParams::default(), &mut cbs);
    assert_eq!(&cbs.find("fog_VS_PS").unwrap().cpu[..4], &0.001f32.to_le_bytes());
    assert!(cbs.missing().contains(&"hdr_to_screen_PS.colour_matrix".to_owned()));
}

#[test]
fn a_three_kingdoms_environment_is_mapped_in_its_own_units() {
    let fog = ThreeKingdomsFog { density: 0.11, height_density: 0.29, ..Default::default() };
    let e = EnvironmentParams {
        sun_colour_scale: 50_000.0,
        fog_distance_strength: 0.5,
        three_kingdoms: Some(ThreeKingdomsPost { fog: Some(fog.clone()), ..Default::default() }),
        ..Default::default()
    };
    let mut cbs = ConstantBuffers::default();
    let one = |name: &str| BTreeMap::from([(name.to_owned(), Var { offset: 0, size: 4 })]);
    let two = |a: &str, b: &str| BTreeMap::from([(a.to_owned(), Var { offset: 0, size: 4 }), (b.to_owned(), Var { offset: 4, size: 4 })]);
    cbs.declare("lighting_VS_PS", 16, &one("sun_colour"));
    cbs.declare("fog_legacy", 16, &one("g_legacy_fog_distance_strength"));
    cbs.declare("fog", 16, &two("g_fog_density_constant", "g_fog_density_height"));
    let floats = |cbs: &ConstantBuffers, cb: &str| -> Vec<f32> {
        cbs.find(cb).unwrap().cpu.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
    };
    let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-6, "{a} is not {b}");
    apply_environment(&e, &mut cbs);
    assert_eq!(floats(&cbs, "lighting_VS_PS")[0], 50_000.0);
    assert_eq!(floats(&cbs, "fog_legacy")[0], 0.5);
    near(floats(&cbs, "fog")[0], 0.0121);
    near(floats(&cbs, "fog")[1], 0.1682);

    // The view's fog amount thins both.
    set_fog_3k_amount(&fog, 0.5, &mut cbs);
    near(floats(&cbs, "fog")[0], 0.00605);
    near(floats(&cbs, "fog")[1], 0.0841);
}

#[test]
fn a_three_kingdoms_exposure_follows_its_file() {
    let of = |auto_exposure: bool, burn: f32| {
        let tk = ThreeKingdomsPost { auto_exposure, burn, target_exposure: -2.5, ..Default::default() };
        let mut cbs = ConstantBuffers::default();
        let var = |name: &str, offset| (name.to_owned(), Var { offset, size: 4 });
        cbs.declare("tone_mapping", 16, &BTreeMap::from([var("g_tone_mapping_burn", 4), var("g_use_auto_exposure", 8)]));
        cbs.declare("Auto_exposure_cb", 16, &BTreeMap::from([var("g_target_exposure", 0)]));
        set_tone_mapping_3k(&tk, &mut cbs);
        let word = |cb: &str, at: usize| -> [u8; 4] { cbs.find(cb).unwrap().cpu[at..at + 4].try_into().unwrap() };
        (i32::from_le_bytes(word("tone_mapping", 8)), f32::from_le_bytes(word("tone_mapping", 4)), word("Auto_exposure_cb", 0))
    };
    let target = (-2.5f32).to_le_bytes();
    // A whole number, as the shader reads it; the game's burn for a file's 0.
    assert_eq!(of(true, 0.04), (1, 0.04, target));
    assert_eq!(of(false, 0.0), (0, 0.05, target));
}

#[test]
fn wind() {
    let def = WeatherDefinition { wind_size_min: 0.2, wind_size_max: 0.8, wind_gust_interval: 1.0, ..Default::default() };
    let run = |def: Option<&WeatherDefinition>| {
        let mut w = WindSim::default();
        w.reset(WindSim::DEFAULT_SEED);
        let mut strongest = 0.0f32;
        for i in 1..=1200 {
            w.update(def, 90.0, i as f32 / 60.0, 1.0 / 60.0);
            strongest = strongest.max(w.strength);
        }

        (w, strongest)
    };

    let (w, strongest) = run(Some(&def));
    assert!(strongest > 0.2 && strongest <= 0.8 + 1e-6);
    assert!((w.direction.y - 1.0).abs() < 1e-6 && w.smoothed.y > 0.0);
    assert_eq!(run(Some(&def)).0, w);

    let (calm, _) = run(None);
    assert_eq!((calm.strength, calm.vfx_velocity.x), (0.0, 2.0));
}
