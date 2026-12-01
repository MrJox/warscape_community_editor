//! A campaign map's lighting in the view as the game evaluates it (`wce_scene::campaign_lighting`): `environment_collection.xml`'s
//! spheres and global lighting, each resolved for the view's season and climate stage, or (Rome 2) `light_grid.xml`'s season's files,
//! blended at the camera every frame.

use wce_editor::editor::Editor;
use wce_formats::xml_doc::XmlDoc;
use wce_scene::campaign_lighting::{CAMPAIGN_Z_SCALE, EnvironmentCollection, LightGrid, read_collection, read_light_grid, season_candidates};
use wce_scene::environment::{EnvironmentParams, read_environment};
use wce_terrain_editor::document::TerryFrame;
use wce_vfs::files::Files;

/// Where the lightings come from.
enum Source {
    /// `environment_collection.xml` (Attila, TDD, Thrones).
    Spheres(EnvironmentCollection),

    /// `light_grid.xml` (Rome 2) over a map `bounds` `.terry` units across (its cells times their size).
    Grid { grid: LightGrid, bounds: [f64; 2] },
}

/// The lightings read, and the weights last applied.
pub(crate) struct CampaignLighting {
    /// What the editor's preview is named (no file: no document follows it).
    key: String,
    source: Source,
    frame: TerryFrame,

    /// The files read (resolved path, parameters); each sphere's (or the grid's entries') and the global's index into it (none: no
    /// file found).
    files: Vec<(String, EnvironmentParams)>,
    spheres: Vec<Option<usize>>,
    global: Option<usize>,
    last: Vec<f64>,
}

impl CampaignLighting {
    /// The map folder's collection (`dir`: `terrain/campaigns/<map>`) for season `season` (0 to 3) and the climate stage's number `n`
    /// (the snow masks' `n`: the stage + 1). None: the folder has no collection.
    pub fn load(files: &dyn Files, dir: &str, season: usize, n: u32, frame: TerryFrame) -> Option<Self> {
        let doc = XmlDoc::parse(files.read(&format!("{dir}/environment_collection.xml")).ok()?).ok()?;
        let collection = read_collection(&doc)?;
        let mut me = Self {
            key: format!("{dir}/environment_collection.xml"),
            source: Source::Spheres(collection.clone()),
            frame,
            files: vec![],
            spheres: vec![],
            global: None,
            last: vec![],
        };
        let mut resolve = |name: &str| -> Option<usize> {
            let path = season_candidates(name, season, n).into_iter().find(|f| files.exists(f))?;
            if let Some(k) = me.files.iter().position(|(p, _)| *p == path) {
                return Some(k);
            }

            let doc = XmlDoc::parse(files.read(&path).ok()?).ok()?;
            me.files.push((path, read_environment(&doc)));
            Some(me.files.len() - 1)
        };
        let names: Vec<String> = collection.spheres.iter().map(|s| s.lighting.clone()).collect();
        let global = collection.global.clone();
        let spheres: Vec<Option<usize>> = names.iter().map(|n| resolve(n)).collect();
        let global = resolve(&global);
        me.spheres = spheres;
        me.global = global;
        (me.global.is_some() || me.spheres.iter().any(Option::is_some)).then_some(me)
    }

    /// Rome 2's `light_grid.xml` in the map folder (`dir`) for season `season` (0 to 3), on a map `cells` (w, h) across. None: the folder
    /// has no grid, or none of its files is found.
    pub fn load_grid(files: &dyn Files, dir: &str, season: usize, frame: TerryFrame, cells: (u32, u32)) -> Option<Self> {
        let doc = XmlDoc::parse(files.read(&format!("{dir}/light_grid.xml")).ok()?).ok()?;
        let grid = read_light_grid(&doc)?;
        let mut me = Self {
            key: format!("{dir}/light_grid.xml"),
            source: Source::Grid { grid: grid.clone(), bounds: [f64::from(cells.0) * frame.cell, f64::from(cells.1) * frame.cell] },
            frame,
            files: vec![],
            spheres: vec![],
            global: None,
            last: vec![],
        };
        for path in grid.files(season) {
            let k = match me.files.iter().position(|(p, _)| p == path) {
                Some(k) => Some(k),
                None => files.read(path).ok().and_then(|b| XmlDoc::parse(b).ok()).map(|doc| {
                    me.files.push((path.clone(), read_environment(&doc)));
                    me.files.len() - 1
                }),
            };
            me.spheres.push(k);
        }
        me.spheres.iter().any(Option::is_some).then_some(me)
    }

    /// The files the spheres and the global lighting resolved to, for the log.
    pub fn summary(&self) -> String {
        let grid = matches!(self.source, Source::Grid { .. });
        let missing = self.spheres.iter().filter(|s| s.is_none()).count() + usize::from(self.global.is_none() && !grid);
        let names: Vec<String> = self
            .files
            .iter()
            .map(|(p, e)| {
                let name = p.rsplit('/').next().unwrap_or(p);
                if e.weather_definition.is_empty() { name.to_owned() } else { format!("{name} (weather {})", e.weather_definition) }
            })
            .collect();
        let what = match &self.source {
            Source::Spheres(c) => format!("{} spheres", c.spheres.len()),
            Source::Grid { grid, .. } => format!("a {} x {} grid", grid.width, grid.height),
        };
        let global = match (grid, self.global) {
            (true, _) => String::new(),
            (false, g) => format!(", global {}", g.map_or("(missing)", |k| self.files[k].0.rsplit('/').next().unwrap_or(""))),
        };
        format!(
            "{what}{global}; files {}{}",
            names.join(", "),
            if missing > 0 { format!("; {missing} not found") } else { String::new() }
        )
    }

    /// The files' weights at the camera's eye, the heaviest first (for `terrain_weather`).
    pub fn weights_note(&self, e: &Editor) -> String {
        let (w, g) = self.weights(e);
        let mut items: Vec<(f64, String)> = self
            .spheres
            .iter()
            .enumerate()
            .filter_map(|(k, s)| s.map(|f| (w[k], self.files[f].0.rsplit('/').next().unwrap_or("").to_owned())))
            .filter(|(w, _)| *w > 1e-4)
            .collect();
        if let Some(f) = self.global {
            items.push((g, format!("{} (global)", self.files[f].0.rsplit('/').next().unwrap_or(""))));
        }
        items.sort_by(|a, b| b.0.total_cmp(&a.0));
        items.iter().map(|(w, n)| format!("{n} {w:.3}")).collect::<Vec<_>>().join(", ")
    }

    /// The weights at the camera's eye (`.terry` units: x and z through the frame, y by the frame's unit, ASSUMPTION) and the global's.
    /// A grid's: its entries' (four of them not 0) at the eye in the game's world (z stretched), no global.
    pub fn weights(&self, e: &Editor) -> (Vec<f64>, f64) {
        let eye = e.viewport.camera().eye;
        let (x, z) = self.frame.from_frame(f64::from(eye.x), f64::from(eye.z));
        match &self.source {
            Source::Spheres(c) => c.weights([x, f64::from(eye.y) * self.frame.unit, z]),
            Source::Grid { grid, bounds } => {
                let mut w = vec![0.0; grid.width * grid.height];
                for (k, x) in grid.weights([x, z * CAMPAIGN_Z_SCALE], *bounds) {
                    w[k] += x;
                }
                (w, 0.0)
            }
        }
    }

    /// Lights the view at the camera, when the weights changed.
    pub fn update(&mut self, e: &mut Editor) {
        let (mut w, g) = self.weights(e);
        w.push(g);
        if w.len() == self.last.len() && w.iter().zip(&self.last).all(|(a, b)| (a - b).abs() < 1e-4) {
            return;
        }

        // A sphere without a file counts as the global lighting (ASSUMPTION; every shipped sphere's file exists).
        let mut items: Vec<(f64, &EnvironmentParams)> = vec![];
        let mut to_global = g;
        for (k, s) in self.spheres.iter().enumerate() {
            match s {
                Some(f) => items.push((w[k], &self.files[*f].1)),
                None => to_global += w[k],
            }
        }

        if let Some(f) = self.global {
            items.push((to_global, &self.files[f].1));
        }

        if let Some(p) = wce_scene::campaign_lighting::blend_weighted(&items) {
            e.set_weather_params(&self.key, p);
        }

        self.last = w;
    }

    /// The spheres' files and weights at the camera, heaviest first (the panel's readout).
    pub fn readout(&self, e: &Editor) -> Vec<(String, f64)> {
        let (w, g) = self.weights(e);
        let mut v: Vec<(String, f64)> = vec![];
        let mut add = |name: String, x: f64| match v.iter_mut().find(|(n, _)| *n == name) {
            Some(it) => it.1 += x,
            None => v.push((name, x)),
        };
        for (k, s) in self.spheres.iter().enumerate() {
            add(s.map_or("(missing)".to_owned(), |f| self.files[f].0.rsplit('/').next().unwrap_or("").to_owned()), w[k]);
        }

        add(self.global.map_or("(missing)".to_owned(), |f| self.files[f].0.rsplit('/').next().unwrap_or("").to_owned()) + " (global)", g);
        v.retain(|(_, x)| *x > 1e-4);
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }
}
