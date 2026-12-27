//! A campaign map's lighting as the game evaluates it (docs/re/renderer.md, "The campaign map", "Lighting and weather"):
//! `environment_collection.xml`'s global lighting and spheres, each sphere's file resolved for the season and climate stage, and the
//! spheres blended at the camera.
//!
//! - The collection (parser fns 0x116c5a50 / 0x116c5530 / 0x116bd080): `ENVIRONMENT_COLLECTION@global_lighting`,
//!   `ENVIRONMENT_SPHERES/SPHERE@lighting x y z inner_radius outer_radius`, in the `.terry`'s units (the campaign world's, a cell
//!   0.33391 on Attila's map). Its loader (fn 0x11760cf0) multiplies each sphere's z by `CAMPAIGN_Z_SCALE` (2 / sqrt 3): the game's
//!   campaign world is the hex grid's, its z that much longer (`map_data.esf`: 556.14 / 1437 rows against 678.5 / 2032 columns).
//! - A file's name per season (fn 0x118f6360): `<stem>_<season><n>.lighting`, else `<stem>_<season>.lighting`, else the name as
//!   written; the seasons `sp su au wi`, `n` the climate stage's (the same number as `snow_mask_<season><n>.dds`). ASSUMPTION: the
//!   order of the three. A name that already ends in a season (Attila's `europe_sp.lighting`) finds no `europe_sp_sp*`: it is spring
//!   all year, as written.
//! - The blend (fns 0x1173d760, 0x117609c0): a sphere's weight `1 - clamp((d² - inner²) / (outer² - inner²), 0, 1)`; the weighted
//!   sum of the spheres' lightings, divided by the weights' sum when that is above 1, else topped up with the global lighting's
//!   `1 - sum`. Every frame, at the camera (ASSUMPTION: its eye, not the point it looks at). No fade when the season changes.

use wce_formats::xml_doc::XmlDoc;

use crate::environment::{EnvironmentParams, blend_environments};

/// `CAMPAIGN_Z_SCALE` (tweakable, registered at 0x100b8290): the sphere's z into the game's campaign world.
pub const CAMPAIGN_Z_SCALE: f64 = 1.154_700_538_379_251_5;

/// The season suffixes, season 0 to 3 (fn 0x118f6360).
pub const SEASONS: [&str; 4] = ["sp", "su", "au", "wi"];

/// One `SPHERE`: its lighting file (as written) and where it is (`.terry` units, z as the file has it).
#[derive(Clone, Debug, PartialEq)]
pub struct LightingSphere {
    pub lighting: String,
    pub centre: [f64; 3],
    pub inner: f64,
    pub outer: f64,
}

/// `environment_collection.xml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvironmentCollection {
    pub global: String,
    pub spheres: Vec<LightingSphere>,
}

/// Reads an `environment_collection.xml` (None: no `ENVIRONMENT_COLLECTION`). Paths are lower-cased with forward slashes, as the packs
/// key them.
pub fn read_collection(doc: &XmlDoc) -> Option<EnvironmentCollection> {
    let els = doc.elements();
    let root = els.iter().position(|e| e.name == "ENVIRONMENT_COLLECTION")?;
    let path = |s: String| s.replace('\\', "/").to_lowercase();
    let num = |e: usize, n: &str| doc.get(e, n).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
    let spheres = (0..els.len())
        .filter(|&e| els[e].name == "SPHERE")
        .filter_map(|e| {
            Some(LightingSphere {
                lighting: path(doc.get(e, "lighting")?),
                centre: [num(e, "x"), num(e, "y"), num(e, "z")],
                inner: num(e, "inner_radius"),
                outer: num(e, "outer_radius"),
            })
        })
        .collect();
    Some(EnvironmentCollection { global: doc.get(root, "global_lighting").map(path).unwrap_or_default(), spheres })
}

/// Rome 2's `light_grid.xml`: `ENV_GRID@width height`, a `SEASON` block per season (spring, summer, autumn, winter) of `width x height`
/// `ENV@file`s, entry `y * width + x` (main_rome_map's names `<season>_<x><y>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightGrid {
    pub width: usize,
    pub height: usize,
    pub seasons: Vec<Vec<String>>,
}

/// Reads a `light_grid.xml` (None: no `ENV_GRID`, or a size of 0). A season block whose count is not `width x height` is dropped, as
/// the loader (fn 0x11760e00) skips it. Paths as `read_collection`'s.
pub fn read_light_grid(doc: &XmlDoc) -> Option<LightGrid> {
    let els = doc.elements();
    let root = els.iter().position(|e| e.name == "ENV_GRID")?;
    let num = |n: &str| doc.get(root, n).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
    let (width, height) = (num("width"), num("height"));
    if width == 0 || height == 0 {
        return None;
    }

    let mut seasons: Vec<Vec<String>> = vec![];
    for e in 0..els.len() {
        match els[e].name.as_str() {
            "SEASON" => seasons.push(vec![]),
            "ENV" => {
                if let Some(s) = seasons.last_mut() {
                    s.push(doc.get(e, "file").unwrap_or_default().replace('\\', "/").to_lowercase());
                }
            }
            _ => {}
        }
    }
    seasons.retain(|s| s.len() == width * height);
    (!seasons.is_empty()).then_some(LightGrid { width, height, seasons })
}

impl LightGrid {
    /// The season's files (`season` 0 to 3, wrapped by the blocks there are, as the lookup's `season % count`).
    pub fn files(&self, season: usize) -> &[String] {
        &self.seasons[season % self.seasons.len()]
    }

    /// The four entries around a point and their bilinear weights (fn 0x11791ea0, every frame at the camera's eye; RenderDoc, Rome 2's
    /// ten campaign captures: the sun colour to 0.2 %): the grid's points at its cells' centres over `bounds` (the map's width and
    /// height in `.terry` units, row 0 at the north edge), the point's index clamped to the grid and its fraction to 0 .. 1. `at` is in
    /// the game's world (x, z north): its z stretched by `CAMPAIGN_Z_SCALE`, the bounds' not (as the engine has them), so the rows lie
    /// a little south of the map's fifths. The row's coordinate is a world unit short of the edge's distance (`SCENE::update_env`).
    pub fn weights(&self, at: [f64; 2], bounds: [f64; 2]) -> [(usize, f64); 4] {
        let (w, h) = (self.width, self.height);
        let cell = [bounds[0] / w as f64, bounds[1] / h as f64];
        let f = [at[0] / cell[0] - 0.5, (bounds[1] - at[1] - 1.0) / cell[1] - 0.5];
        let axis = |f: f64, n: usize| {
            let i0 = (f.floor().max(0.0) as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            (i0, i1, (f - i0 as f64).clamp(0.0, 1.0))
        };
        let (x0, x1, tx) = axis(f[0], w);
        let (y0, y1, ty) = axis(f[1], h);
        [(y0 * w + x0, (1.0 - tx) * (1.0 - ty)), (y0 * w + x1, tx * (1.0 - ty)), (y1 * w + x0, (1.0 - tx) * ty), (y1 * w + x1, tx * ty)]
    }
}

/// The files the engine tries for a lighting name in a season (`season`: 0 to 3) and climate stage `n`, in order: stage 0 the season's
/// own (`europe_sp`), stage n its numbered one (`europe_sp2`), as the snow masks (fn 0x118f6360; RenderDoc: `snow_mask_wi` at stage 0),
/// then the season's own, then the name.
///
/// Three Kingdoms' spheres name a season's group (`lighting/cold/cold_su.environment_group`; `season` 4: harvest, `ha`): that name
/// with the season's code, then the name.
pub fn season_candidates(name: &str, season: usize, n: u32) -> Vec<String> {
    if let Some(stem) = name.strip_suffix(".environment_group")
        && let Some((base, code)) = stem.rsplit_once('_')
        && matches!(code, "sp" | "su" | "au" | "wi" | "ha")
    {
        let s = if season == 4 { "ha" } else { SEASONS[season.min(3)] };
        return vec![format!("{base}_{s}.environment_group"), name.to_owned()];
    }

    let s = SEASONS[season.min(3)];
    let stem = name.strip_suffix(".lighting").unwrap_or(name);
    let mut out = vec![];
    if n > 0 {
        out.push(format!("{stem}_{s}{n}.lighting"));
    }

    out.push(format!("{stem}_{s}.lighting"));
    out.push(name.to_owned());
    out
}

/// A sphere's weight at a squared distance (fn 0x1173d760).
pub fn sphere_weight(d2: f64, inner: f64, outer: f64) -> f64 {
    let (i2, o2) = (inner * inner, outer * outer);
    if o2 <= i2 {
        return if d2 <= i2 { 1.0 } else { 0.0 };
    }

    1.0 - ((d2 - i2) / (o2 - i2)).clamp(0.0, 1.0)
}

impl EnvironmentCollection {
    /// Each sphere's weight at a point (`.terry` units), and the global lighting's (`1 - sum` when the sum is below 1, else 0; the
    /// spheres' then divided by the sum).
    pub fn weights(&self, at: [f64; 3]) -> (Vec<f64>, f64) {
        let mut w: Vec<f64> = self
            .spheres
            .iter()
            .map(|s| {
                let d = [at[0] - s.centre[0], at[1] - s.centre[1], (at[2] - s.centre[2]) * CAMPAIGN_Z_SCALE];
                sphere_weight(d[0] * d[0] + d[1] * d[1] + d[2] * d[2], s.inner, s.outer)
            })
            .collect();
        let sum: f64 = w.iter().sum();
        if sum > 1.0 {
            w.iter_mut().for_each(|x| *x /= sum);
            (w, 0.0)
        } else {
            (w, 1.0 - sum)
        }
    }
}

/// The weighted sum of environments (weights summing to 1, in the engine's order: the spheres', then the global; those of 0 left
/// out), as `SCENE_ENVIRONMENT::accumulate` over `lerp_environments`: every number the weighted sum, the sun's colour too (blended as
/// the files have it, gamma-corrected only after: `SCENE::set_shared_lighting`) and the sun's azimuth (summed, no wrap); the custom
/// ambient cube and depth of field on when any input has them; the wind's direction summed, never random. The weather (its definition
/// name) is the heaviest input's, the earlier on a tie (the engine replaces it only for a strictly greater weight); with `fold`
/// (Thrones: `MapFacts::campaign_weather_fold`) a cross-fade fold's instead: a next one's when its share of the weight so far reaches a
/// half (RenderDoc V2 over Anglesey: `bri_sp` 0.420 (dry), `scot_sp` 0.156, `ire_sp` 0.424 (rain), the game's dry). Other switches and
/// names (the sun's texture, the sky) follow the fold.
pub fn blend_weighted(items: &[(f64, &EnvironmentParams)], fold: bool) -> Option<EnvironmentParams> {
    let items: Vec<(f64, &EnvironmentParams)> = items.iter().copied().filter(|(w, _)| *w > 1e-6).collect();
    let (first, rest) = items.split_first()?;
    let mut acc = first.1.clone();
    let mut total = first.0;
    for (w, p) in rest {
        total += w;
        acc = blend_environments(&acc, p, (w / total) as f32);
    }

    let sum = |f: &dyn Fn(&EnvironmentParams) -> f32| items.iter().map(|(w, p)| *w as f32 * f(p)).sum::<f32>();
    acc.sun_azimuth = sum(&|p| p.sun_azimuth);
    acc.wind_dir_degrees = sum(&|p| p.wind_dir_degrees);
    acc.wind_dir_random = false;
    acc.use_custom_ambient = items.iter().any(|(_, p)| p.use_custom_ambient);
    acc.use_dof = items.iter().any(|(_, p)| p.use_dof);
    if !fold {
        let mut heaviest = (0.0, first.1);
        for &(w, p) in &items {
            if w > heaviest.0 {
                heaviest = (w, p);
            }
        }

        acc.weather_definition = heaviest.1.weather_definition.clone();
    }

    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_per_season() {
        let c = season_candidates("terrain/campaigns/m/lighting/europe.lighting", 3, 2);
        assert_eq!(c[0], "terrain/campaigns/m/lighting/europe_wi2.lighting");
        assert_eq!(c[1], "terrain/campaigns/m/lighting/europe_wi.lighting");
        assert_eq!(c[2], "terrain/campaigns/m/lighting/europe.lighting");
        // Attila's names already carry a season: never found with another, so spring all year.
        assert_eq!(season_candidates("l/europe_sp.lighting", 1, 1)[0], "l/europe_sp_su1.lighting");
        // Stage 0: the season's own file first.
        assert_eq!(season_candidates("l/europe.lighting", 0, 0), ["l/europe_sp.lighting", "l/europe.lighting"]);
        // Three Kingdoms' groups: the season's code swapped (4: harvest).
        assert_eq!(
            season_candidates("l/cold/cold_su.environment_group", 4, 0),
            ["l/cold/cold_ha.environment_group", "l/cold/cold_su.environment_group"]
        );
        assert_eq!(season_candidates("l/cold/cold_su.environment_group", 3, 0)[0], "l/cold/cold_wi.environment_group");
    }

    #[test]
    fn weights_inside_between_outside() {
        assert_eq!(sphere_weight(0.0, 100.0, 150.0), 1.0);
        assert_eq!(sphere_weight(200.0 * 200.0, 100.0, 150.0), 0.0);
        let mid = (100.0f64 * 100.0 + 150.0 * 150.0) / 2.0;
        assert!((sphere_weight(mid, 100.0, 150.0) - 0.5).abs() < 1e-12);

        let c = EnvironmentCollection {
            global: "g".into(),
            spheres: vec![
                LightingSphere { lighting: "a".into(), centre: [0.0; 3], inner: 10.0, outer: 20.0 },
                LightingSphere { lighting: "b".into(), centre: [1.0, 0.0, 0.0], inner: 10.0, outer: 20.0 },
            ],
        };
        let (w, g) = c.weights([0.5, 0.0, 0.0]);
        assert!((w[0] - 0.5).abs() < 1e-12 && (w[1] - 0.5).abs() < 1e-12 && g == 0.0);
        let (w, g) = c.weights([0.0, 0.0, 100.0]);
        assert!(w.iter().all(|&x| x == 0.0) && g == 1.0);
        // z counts 2 / sqrt 3 times: 15 along z is 17.3 away.
        let one = EnvironmentCollection { global: "g".into(), spheres: vec![c.spheres[0].clone()] };
        assert!(one.weights([0.0, 0.0, 15.0]).0[0] < one.weights([15.0, 0.0, 0.0]).0[0]);
    }

    #[test]
    fn light_grid_read_and_weighed() {
        let mut xml = String::from("<ENV_GRID width='2' height='5'>");
        for s in ["spring", "summer", "autumn", "winter"] {
            xml.push_str("<SEASON>");
            for k in 0..10 {
                xml.push_str(&format!("<ENV file='L/{s}_{}{}.lighting' />", k % 2, k / 2));
            }
            xml.push_str("</SEASON>");
        }
        xml.push_str("</ENV_GRID>");
        let g = read_light_grid(&XmlDoc::parse(xml.into_bytes()).unwrap()).unwrap();
        assert_eq!((g.width, g.height, g.seasons.len()), (2, 5, 4));
        assert_eq!(g.files(1)[3], "l/summer_11.lighting");

        // Rome 2's capture A (Rome, the eye at 209, 276.67 in a map 678.5 x 481.19): rows 1 and 2 (0.385, 0.615: the row a world unit
        // short of the edge's distance, `SCENE::update_env`), a little east.
        let w = g.weights([209.0, 276.67], [678.5, 481.19]);
        let total: f64 = w.iter().map(|x| x.1).sum();
        assert!((total - 1.0).abs() < 1e-12);
        let row2: f64 = w.iter().filter(|x| x.0 / 2 == 2).map(|x| x.1).sum();
        let east: f64 = w.iter().filter(|x| x.0 % 2 == 1).map(|x| x.1).sum();
        assert!((row2 - 0.615).abs() < 0.001 && (east - 0.116).abs() < 0.001, "{w:?}");
        // Past the edges: clamped to the corner entries.
        let w = g.weights([-50.0, 900.0], [678.5, 481.19]);
        assert!(w.iter().all(|x| x.0 == 0 || x.1 == 0.0) && w.iter().map(|x| x.1).sum::<f64>() > 0.999);
    }

    #[test]
    fn weighted_sum() {
        let mut a = EnvironmentParams::default();
        let mut b = EnvironmentParams::default();
        let mut c = EnvironmentParams::default();
        a.sun_colour_scale = 1.0;
        b.sun_colour_scale = 2.0;
        c.sun_colour_scale = 4.0;
        let r = blend_weighted(&[(0.5, &a), (0.25, &b), (0.25, &c)], false).unwrap();
        assert!((r.sun_colour_scale - 2.0).abs() < 1e-5);
    }

    #[test]
    fn weather_heaviest_or_thrones_fold() {
        // Thrones' V2: Britain's dry, Scotland's none, Ireland's rain a little heavier than Britain's; the game's dry.
        let mut bri = EnvironmentParams::default();
        let scot = EnvironmentParams::default();
        let mut ire = EnvironmentParams::default();
        bri.weather_definition = "dry gusty".to_owned();
        ire.weather_definition = "C_rain gusty".to_owned();
        let v2 = [(0.420, &bri), (0.156, &scot), (0.424, &ire)];
        assert_eq!(blend_weighted(&v2, true).unwrap().weather_definition, "dry gusty");
        // Past a half of the total so far, the next one's.
        assert_eq!(blend_weighted(&[(0.3, &bri), (0.7, &ire)], true).unwrap().weather_definition, "C_rain gusty");
        // Attila's: the heaviest, the earlier on a tie.
        assert_eq!(blend_weighted(&v2, false).unwrap().weather_definition, "C_rain gusty");
        assert_eq!(blend_weighted(&[(0.5, &bri), (0.5, &ire)], false).unwrap().weather_definition, "dry gusty");
    }

    #[test]
    fn sun_colour_and_azimuth_summed_as_stored() {
        let mut a = EnvironmentParams::default();
        let mut b = EnvironmentParams::default();
        a.sun_colour = wce_foundation::math::Float3::new(1.0, 0.0, 0.0);
        b.sun_colour = wce_foundation::math::Float3::new(0.0, 0.0, 0.0);
        a.sun_azimuth = 350.0;
        b.sun_azimuth = 10.0;
        let r = blend_weighted(&[(0.5, &a), (0.5, &b)], false).unwrap();
        assert!((r.sun_colour.x - 0.5).abs() < 1e-6);
        assert!((r.sun_azimuth - 180.0).abs() < 1e-4);
    }
}
