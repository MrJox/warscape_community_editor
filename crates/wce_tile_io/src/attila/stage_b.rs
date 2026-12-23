//! Stage B of the compile: what BOB's Tile processor makes of a project, as the exported tile's files: `blend.dds`, `index.dds`,
//! `normal.dds`, `ground_types.dds` and `tile.agf` (`bob_tile::textures`); `outfield_mesh.rigid_model_v2`, `mesh.rigid_model_v2`,
//! `hf_height_map.data`, `hf_water_map.data` and `terrain_outlines.xml` (`terrain_mesh::terrain_files`). docs/formats/tile_compile.md,
//! stage B.

use std::path::Path;

use wce_tile_model::Tile;

use super::compile::CompileNotes;

/// What stage B needs besides the project: the `raw_data` folders its kit-layout inputs come from, the first that has one winning (the
/// projects', then the Assembly Kits' in the settings' order: the tile database's `_settings.xml` and entries, the linking tiles' final
/// heights, the buildings' raw height-map meshes and any db tables there), a model's bytes by key (BOB's VFS: the game's packs, for the
/// water planes) and the packs' `height_map_mesh` flags (for the buildings the roots' tables lack: `terrain_mesh::building_stamps`).
#[derive(Clone, Copy)]
pub struct StageB<'a> {
    pub roots: &'a [std::path::PathBuf],
    pub models: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync),
    pub height_meshes: Option<super::terrain_mesh::HeightMeshFlags<'a>>,
}

/// Files by name, as they go into the exported tile's folder.
pub type Files = Vec<(String, Vec<u8>)>;

/// The files BOB writes into the raw folder rather than the exported tile.
const RAW_FOLDER_FILES: [&str; 2] = ["final_heights.dds", "final_alpha.dds"];

/// The project folder a decompiled tile's stage-B files are carried in ([`super::carry`]).
pub const CARRIED_DIR: &str = "decompiled_terrain";

/// The fingerprint of the terrain's inputs but the rivers ([`fingerprints`]).
const GROUND: &str = "ground";

/// The meshes, whose river block a river edit replaces.
const MESHES: [&str; 2] = ["mesh.rigid_model_v2", "outfield_mesh.rigid_model_v2"];

/// The groups of stage B's files, each made again on its own when its inputs change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// `blend.dds`, `index.dds`, `ground_types.dds`: the blend and ground type maps.
    Textures,

    /// `normal.dds`, `tile.agf`, the meshes, `hf_height_map.data`, `terrain_outlines.xml`: the heights, buildings, go outlines, rivers.
    Terrain,

    /// `hf_water_map.data`: the rivers and water planes.
    Water,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::Textures, Self::Terrain, Self::Water];

    fn name(self) -> &'static str {
        match self {
            Self::Textures => "textures",
            Self::Terrain => "terrain",
            Self::Water => "water",
        }
    }
}

/// The group of a stage-B file, by name.
pub fn group_of(name: &str) -> Option<Group> {
    Some(match name.to_lowercase().as_str() {
        // Three Kingdoms' ([`three_kingdoms_files`]): `blend0` / `blend1` (the weights of the texture set's eight textures) and
        // `overlay_color`; the compressed heights, the shadow and river meshes; the compressed water.
        "blend.dds" | "index.dds" | "ground_types.dds" | "blend0.dds" | "blend1.dds" | "overlay_color.dds" => Group::Textures,
        "normal.dds"
        | "tile.agf"
        | "mesh.rigid_model_v2"
        | "outfield_mesh.rigid_model_v2"
        | "hf_height_map.data"
        | "terrain_outlines.xml"
        | "hf_height_map.compressed_map"
        | "hf_height_map_mesh_delta.compressed_map"
        | "shadow_mesh.rigid_model_v2"
        | "river_mesh.wsmodel"
        | "river_mesh.wsmodel.rigid_model_v2"
        | "outfield_river_mesh.wsmodel"
        | "outfield_river_mesh.wsmodel.rigid_model_v2" => Group::Terrain,
        "hf_water_map.data" | "hf_water_map.compressed_map" => Group::Water,
        _ => return None,
    })
}

/// What each group is made from, hashed: the entry (all), the blend and ground type maps (textures), the other maps, the buildings'
/// keys and world matrices, the go outlines and the rivers (terrain), the rivers and the simple meshes (the water planes). `ground` is
/// the terrain's without the rivers: while it holds, a river edit only changes the meshes' river block ([`stage_b_files`]).
pub fn fingerprints(raw: &Tile) -> std::collections::BTreeMap<&'static str, u64> {
    wce_foundation::wce_prof!("stage_b.fingerprints");
    use super::carry::Fnv;
    use wce_tile_model::MapKind;
    let entry = raw
        .entry
        .as_ref()
        .map(|e| crate::xml::write(&e.root, &super::ted_project::entry_style(), &super::schema::EntrySchema))
        .unwrap_or_default();
    let mut base = Fnv::new();
    base.bytes(&entry).str(raw.variation.as_deref().unwrap_or_default());
    let mut rivers = Fnv::new();
    for r in &raw.rivers {
        rivers.u32(r.index.unwrap_or(u32::MAX)).bytes(&crate::xml::write(
            &r.root,
            &crate::xml::DocStyle::ted(),
            &super::schema::RiverSchema,
        ));
    }

    let instances = |h: &mut Fnv, list: Vec<(String, [f32; 16])>| {
        for (k, m) in list {
            h.str(&k);
            for v in m {
                h.f32(v);
            }
        }
    };

    let mut textures = base;
    let mut terrain = base;
    for m in &raw.maps {
        let h = if matches!(m.kind, MapKind::Blend | MapKind::GroundType) { &mut textures } else { &mut terrain };
        h.u32(m.kind as u32).u32(m.index).raster(&m.raster);
    }

    instances(&mut terrain, super::compile::buildings(raw));
    for o in super::compile::go_outlines(raw) {
        terrain.u32(o.len() as u32);
        for (x, z) in o {
            terrain.f32(x).f32(z);
        }
    }

    let ground = terrain;
    terrain.u32(rivers.0 as u32).u32((rivers.0 >> 32) as u32);
    let mut water = base;
    water.u32(rivers.0 as u32).u32((rivers.0 >> 32) as u32);
    instances(&mut water, super::compile::water_planes(raw));
    std::collections::BTreeMap::from([("textures", textures.0), ("terrain", terrain.0), ("water", water.0), (GROUND, ground.0)])
}

/// Whether a decompiled project's group is as it was decompiled (its stored fingerprint is the project's).
pub fn unchanged(raw: &Tile, group: Group) -> bool {
    let (_, stored) = super::carry::carried(raw, CARRIED_DIR);
    stored.get(group.name()).is_some_and(|v| fingerprints(raw).get(group.name()) == Some(v))
}

/// Whether a decompiled project's terrain is as it was decompiled but maybe its rivers (the carried meshes' ground stays).
pub fn ground_unchanged(raw: &Tile) -> bool {
    let (_, stored) = super::carry::carried(raw, CARRIED_DIR);
    let current = fingerprints(raw);
    [Group::Terrain.name(), GROUND].iter().any(|k| stored.get(*k).is_some_and(|v| current.get(k) == Some(v)))
}

/// Stage B's files of a project as the exported tile's: a group whose files the project carries (a decompiled tile's, in
/// [`CARRIED_DIR`]) and whose inputs are unchanged ([`fingerprints`]) is the carried files; the others are made ([`made_files`]). A
/// group that can't be made is noted, the rest kept. When only the rivers changed the terrain's (`ground` holds), its carried files are
/// kept with the meshes' river block made again from the project's rivers in the game's `river` format: the game's own meshes stay (the
/// port's are not Rome 2's, docs/formats/rome2_tiles.md).
///
/// # Errors
///
/// Nothing is carried and nothing can be made (the reason of [`made_files`]).
pub fn stage_b_files(raw: &Tile, ctx: &StageB, river: super::river::RiverFormat) -> Result<(Files, CompileNotes), String> {
    let (carried, stored) = super::carry::carried(raw, CARRIED_DIR);
    // Only a decompiled project stores fingerprints; without them nothing is kept and the project's aren't needed (they hash every map).
    let current = if stored.is_empty() { Default::default() } else { fingerprints(raw) };
    let has = |g: Group| carried.iter().any(|(n, _)| group_of(n) == Some(g));
    // An unchanged group the binary had no file of stays without one.
    let keep = |g: Group| stored.get(g.name()).is_some_and(|v| current.get(g.name()) == Some(v));
    // a decompiled Three Kingdoms tile carries its compressed heights
    if carried.iter().any(|(n, _)| n.eq_ignore_ascii_case("hf_height_map.compressed_map")) {
        return three_kingdoms_files(&carried, &keep);
    }

    let ground_kept = stored.get(GROUND).is_some_and(|v| current.get(GROUND) == Some(v));
    let respliced = !keep(Group::Terrain) && ground_kept && MESHES.iter().all(|m| carried.iter().any(|(n, _)| n == m));
    let mut notes = CompileNotes::default();
    let mut out = vec![];
    let tessellated = respliced.then(|| {
        // The tile's cells along z: the grid's (h - 1) / density of `terrain_files`.
        let cells_y =
            raw.entry.as_ref().and_then(|e| e.root.get("height")).and_then(wce_tile_model::Value::as_int).unwrap_or(0).max(0) as usize;
        super::river::tessellate_marked(&super::river::river_splines(raw, cells_y), river, &super::river::editor_rivers(raw))
    });
    for (name, blob) in &carried {
        let Some(g) = group_of(name) else { continue };
        if keep(g) || (g == Group::Terrain && respliced) {
            let mut bytes = blob.bytes().map_err(|e| format!("{CARRIED_DIR}/{name}: {e}"))?.to_vec();
            if let (Some(t), true) = (&tessellated, MESHES.contains(name)) {
                bytes = super::river::with_river_block(&bytes, t).ok_or_else(|| format!("{CARRIED_DIR}/{name}: not a terrain mesh"))?;
            }

            out.push(((*name).to_owned(), bytes));
        }
    }

    if respliced {
        notes
            .notes
            .push("stage B: the decompiled tile's meshes kept with their river block made again (only the rivers changed)".to_owned());
    }

    let wanted = Group::ALL.into_iter().filter(|&g| !keep(g) && !(g == Group::Terrain && respliced)).collect::<Vec<_>>();
    if wanted.is_empty() {
        return Ok((out, notes));
    }

    for g in wanted.iter().filter(|&&g| has(g)) {
        notes
            .notes
            .push(format!("stage B: the decompiled tile's {} files made again (the project changed since it was decompiled)", g.name()));
    }

    match made_files(raw, ctx, river) {
        Ok((made, more)) => {
            notes.notes.extend(more.notes);
            out.extend(made.into_iter().filter(|(n, _)| group_of(n).is_some_and(|g| wanted.contains(&g))));
            Ok((out, notes))
        }

        // Carried groups stand; the others are missing, noted.
        Err(e) if !out.is_empty() => {
            let names = wanted.iter().map(|g| g.name()).collect::<Vec<_>>().join(", ");
            notes.notes.push(format!("stage B not compiled for the {names} files ({e})"));
            Ok((out, notes))
        }

        Err(e) => Err(e),
    }
}

/// Stage B's files of a Three Kingdoms project: the decompiled tile's. The edits, which are not in
/// the export, are noted.
fn three_kingdoms_files(carried: &[(&str, &wce_tile_model::Blob)], keep: &dyn Fn(Group) -> bool) -> Result<(Files, CompileNotes), String> {
    let mut out: Files = vec![];
    for (name, blob) in carried.iter().filter(|(n, _)| group_of(n).is_some()) {
        out.push(((*name).to_owned(), blob.bytes().map_err(|e| format!("{CARRIED_DIR}/{name}: {e}"))?.to_vec()));
    }

    let mut notes = CompileNotes::default();
    for (group, what) in [(Group::Terrain, "heights"), (Group::Water, "rivers and the water"), (Group::Textures, "ground types")] {
        if !keep(group) {
            notes.notes.push(format!("Three Kingdoms: the {what} exported as decompiled, edits of them are NOT in the export"));
        }
    }

    Ok((out, notes))
}

/// Stage B's files made from the project, in the order BOB's processor declares them, with notes on what BOB itself would not finish.
///
/// # Errors
///
/// The project lacks a blend or height map, or a linking tile's heights are missing.
pub fn made_files(raw: &Tile, ctx: &StageB, river: super::river::RiverFormat) -> Result<(Files, CompileNotes), String> {
    let mut notes = CompileNotes::default();
    // The textures and the terrain are made from different maps: side by side on the thread pool, their files taken in order.
    let (textures, terrain) = rayon::join(|| super::bob_tile::textures(raw), || made_terrain(raw, ctx, river));
    let mut out = textures?;
    let (terrain, more) = terrain?;
    notes.notes.extend(more.notes);
    out.extend(terrain.into_iter().filter(|(name, _)| !RAW_FOLDER_FILES.contains(&name.as_str())));
    Ok((out, notes))
}

/// [`made_files`]' terrain: the building stamps, the meshes, the height fields, the outlines.
fn made_terrain(raw: &Tile, ctx: &StageB, river: super::river::RiverFormat) -> Result<(Files, CompileNotes), String> {
    let mut notes = CompileNotes::default();
    let (stamps, missing) = super::terrain_mesh::building_stamps(raw, ctx.roots, ctx.height_meshes);
    if !missing.is_empty() {
        notes.notes.push(format!(
            "stage B: no height-map mesh for {} (no <key>.cs2 with one under the project's or the Assembly Kits' raw_data/art): the height \
             map is the ground's under them (BOB: \"Height map mesh file ... is missing\", no hf_height_map.data nor terrain_outlines.xml)",
            missing.join(", ")
        ));
    }

    let angle = super::terrain_mesh::decimation_angle(ctx.roots);
    let terrain = super::terrain_mesh::terrain_files(raw, ctx.roots, angle, &stamps, ctx.models, river)?;
    Ok((terrain, notes))
}

/// The files of a game's `data` folder as BOB's VFS sees them: the packs in name order, the first that holds a path (case aside) wins.
/// The packs this editor writes (`wce_*.pack`: exported tiles, procedural walls) are left out: one installed in `data` would otherwise
/// come back as the game's own tile (its extra files mixed into the next decompile). The packs' file lists are indexed on first use.
pub struct PackIndex {
    data: std::path::PathBuf,
    index: std::sync::OnceLock<std::collections::HashMap<String, (std::path::PathBuf, String)>>,
}

impl PackIndex {
    pub fn new(data: &Path) -> Self {
        Self { data: data.to_path_buf(), index: std::sync::OnceLock::new() }
    }

    fn game() -> Option<rpfm_lib::games::GameInfo> {
        rpfm_lib::games::supported_games::SupportedGames::default().game("attila").cloned()
    }

    fn index(&self) -> &std::collections::HashMap<String, (std::path::PathBuf, String)> {
        use rpfm_lib::files::pack::Pack;
        self.index.get_or_init(|| {
            let ours = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().starts_with("wce_"));
            let mut packs = std::fs::read_dir(&self.data)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "pack") && !ours(p))
                .collect::<Vec<_>>();
            packs.sort();
            let mut out = std::collections::HashMap::new();
            let Some(game) = Self::game() else { return out };
            for p in packs {
                let Ok(pack) = Pack::read_and_merge(std::slice::from_ref(&p), &game, true, false, false) else { continue };
                for name in pack.files().keys() {
                    out.entry(name.to_lowercase()).or_insert_with(|| (p.clone(), name.clone()));
                }
            }

            out
        })
    }

    fn key(path: &str) -> String {
        path.replace('\\', "/").to_lowercase()
    }

    /// Whether a pack holds the path.
    pub fn exists(&self, path: &str) -> bool {
        self.index().contains_key(&Self::key(path))
    }

    /// The files below a folder (`terrain/tiles/battle/.../aa`), by their path relative to it, each from the first pack that holds it;
    /// each pack is opened once.
    pub fn folder(&self, folder: &str) -> Vec<(String, Vec<u8>)> {
        use rpfm_lib::files::pack::Pack;
        let prefix = format!("{}/", Self::key(folder).trim_end_matches('/'));
        // The path below the folder as the pack spells it: by its parts, not by the lower-cased key's length in bytes (lower case can
        // change it in other alphabets, which cut the name wrong or inside a character).
        let parts = prefix.split('/').filter(|p| !p.is_empty()).count();
        let mut by_pack: std::collections::BTreeMap<&std::path::PathBuf, Vec<(&String, String)>> = std::collections::BTreeMap::new();
        for (key, (pack, name)) in self.index() {
            if key.starts_with(&prefix) {
                let rel = name.replace('\\', "/").split('/').skip(parts).collect::<Vec<_>>().join("/");
                by_pack.entry(pack).or_default().push((name, rel));
            }
        }

        let Some(game) = Self::game() else { return vec![] };
        let mut out = vec![];
        for (pack, names) in by_pack {
            let Ok(mut pack) = Pack::read_and_merge(std::slice::from_ref(pack), &game, true, false, false) else { continue };
            for (name, rel) in names {
                if let Some(Ok(Some(bytes))) = pack.files_mut().get_mut(name).map(|f| f.encode(&None, false, false, true)) {
                    out.push((rel, bytes));
                }
            }
        }

        out.sort();
        out
    }

    /// The bytes of a path, from the first pack that holds it.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        use rpfm_lib::files::pack::Pack;
        let (pack, name) = self.index().get(&Self::key(path))?;
        let game = Self::game()?;
        let mut pack = Pack::read_and_merge(std::slice::from_ref(pack), &game, true, false, false).ok()?;
        pack.files_mut().get_mut(name)?.encode(&None, false, false, true).ok().flatten()
    }
}

/// A model lookup over a game's `data` folder, as BOB's VFS finds the water planes' models ([`PackIndex::read`]).
pub fn pack_models(data: &Path) -> impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + use<> {
    let index = PackIndex::new(data);
    move |key: &str| index.read(key)
}
