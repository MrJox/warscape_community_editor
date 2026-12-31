//! Stage B of the compile: what BOB's Tile processor makes of a project, as the exported tile's files: `blend.dds`, `index.dds`,
//! `normal.dds`, `ground_types.dds` and `tile.agf` (`bob_tile::textures`); `outfield_mesh.rigid_model_v2`, `mesh.rigid_model_v2`,
//! `hf_height_map.data`, `hf_water_map.data` and `terrain_outlines.xml` (`terrain_mesh::terrain_files`). docs/formats/tile_compile.md,
//! stage B.

use std::path::Path;

use wce_tile_model::{MapKind, Tile};

use super::compile::CompileNotes;
use crate::conventions::{Bob, TileConventions};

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

/// The fingerprint of the project's rivers alone (Three Kingdoms makes their files on their own: `three_kingdoms_rivers`).
const RIVERS: &str = "rivers";

/// Three Kingdoms' river files: the models BOB writes and the water map rasterised from them (none without a river).
const RIVER_FILES: [&str; 5] = [
    "river_mesh.wsmodel",
    "river_mesh.wsmodel.rigid_model_v2",
    "outfield_river_mesh.wsmodel",
    "outfield_river_mesh.wsmodel.rigid_model_v2",
    "hf_water_map.compressed_map",
];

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
    std::collections::BTreeMap::from([
        ("textures", textures.0),
        ("terrain", terrain.0),
        ("water", water.0),
        (GROUND, ground.0),
        (RIVERS, rivers.0),
    ])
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
/// port's are not Rome 2's, docs/formats/rome2_tiles.md). Three Kingdoms' are the carried ones, made again only where an edit reaches
/// ([`three_kingdoms_files`]).
///
/// # Errors
///
/// Nothing is carried and nothing can be made (the reason of [`made_files`]).
pub fn stage_b_files(raw: &Tile, ctx: &StageB, conventions: &TileConventions) -> Result<(Files, CompileNotes), String> {
    let river = conventions.river;
    let (carried, stored) = super::carry::carried(raw, CARRIED_DIR);
    // Only a decompiled project stores fingerprints; without them nothing is kept and the project's aren't needed (they hash every map).
    let current = if stored.is_empty() { Default::default() } else { fingerprints(raw) };
    let has = |g: Group| carried.iter().any(|(n, _)| group_of(n) == Some(g));
    // An unchanged group the binary had no file of stays without one.
    let keep = |g: Group| stored.get(g.name()).is_some_and(|v| current.get(g.name()) == Some(v));
    if conventions.bob == Bob::ThreeKingdoms {
        if stored.is_empty() {
            return Err("a Three Kingdoms tile's terrain is made from an exported tile's only".into());
        }

        // the rivers edited since the decompile (not known of a project decompiled without its rivers: it stores no fingerprint of them)
        let rivers_changed = stored.get(RIVERS).is_some_and(|v| current.get(RIVERS) != Some(v));
        return three_kingdoms_files(raw, &carried, keep(Group::Terrain), rivers_changed);
    }

    let ground_kept = stored.get(GROUND).is_some_and(|v| current.get(GROUND) == Some(v));
    let respliced = !keep(Group::Terrain) && ground_kept && MESHES.iter().all(|m| carried.iter().any(|(n, _)| n == m));
    let mut notes = CompileNotes::default();
    let mut out = vec![];
    let tessellated = respliced.then(|| {
        // The tile's cells along z: the grid's (h - 1) / density of `terrain_files`.
        let cells_y =
            raw.entry.as_ref().and_then(|e| e.root.get("height")).and_then(wce_tile_model::Value::as_int).unwrap_or(0).max(0) as usize;
        super::river::tessellate_marked(&super::river::river_splines(raw, Some(cells_y)), river, &super::river::editor_rivers(raw))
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

/// Stage B's files of a Three Kingdoms project: the decompiled tile's, but for its heights' where they changed
/// ([`three_kingdoms_terrain`]; not looked for with `keep_terrain`) and its rivers' where `rivers_changed` ([`three_kingdoms_rivers`]).
/// The edits that are not in the export are noted.
fn three_kingdoms_files(
    raw: &Tile,
    carried: &[(&str, &wce_tile_model::Blob)],
    keep_terrain: bool,
    rivers_changed: bool,
) -> Result<(Files, CompileNotes), String> {
    let mut out: Files = vec![];
    for (name, blob) in carried.iter().filter(|(n, _)| group_of(n).is_some()) {
        out.push(((*name).to_owned(), blob.bytes().map_err(|e| format!("{CARRIED_DIR}/{name}: {e}"))?.to_vec()));
    }

    let mut notes = CompileNotes::default();
    if !keep_terrain {
        match three_kingdoms_terrain(raw, carried) {
            Ok((made, more)) => {
                // none for heights as they were (a building moved)
                if !made.is_empty() {
                    out.retain(|(name, _)| !made.iter().any(|(m, _)| m.eq_ignore_ascii_case(name)));
                    out.extend(made);
                    notes.notes.push(
                        "Three Kingdoms: the terrain meshes, the height map, normal.dds and the no-go outlines made again where the \
                         heights changed, the mesh delta 0 there; the rest as decompiled"
                            .to_owned(),
                    );
                }
                notes.notes.extend(more.notes);
            }

            Err(e) => notes
                .notes
                .push(format!("Three Kingdoms: the terrain exported as decompiled, edits of the heights are NOT in the export ({e})")),
        }
    }

    if rivers_changed {
        match three_kingdoms_rivers(raw, carried) {
            Ok((made, note)) => {
                out.retain(|(name, _)| !RIVER_FILES.iter().any(|m| m.eq_ignore_ascii_case(name)));
                out.extend(made);
                notes.notes.push(format!("Three Kingdoms: the river models made from the project's rivers; {note}"));
            }

            Err(e) => {
                notes.notes.push(format!("Three Kingdoms: the rivers exported as decompiled, edits of them are NOT in the export ({e})"));
            }
        }
    }

    if raw.map(MapKind::GroundType, 0).is_some_and(|m| types_painted(&m.raster)) {
        notes.notes.push("Three Kingdoms: the ground types exported as decompiled, the painted ones are NOT in the export".to_owned());
    }

    Ok((out, notes))
}

/// Whether a ground type map (RGB or RGBA) has a pixel that is not black: a painted ground type.
fn types_painted(map: &wce_tile_model::Raster) -> bool {
    matches!(&map.samples, wce_tile_model::Samples::U8(px) if px.chunks_exact(map.channels.max(3) as usize).any(|p| p[..3] != [0; 3]))
}

/// Three Kingdoms' river files ([`RIVER_FILES`]) made from the project's rivers, the decompile's (fitted to the carried model) or edited
/// since, and what became of the water map. The models are BOB's (`three_kingdoms::river::battle_river_files`), every river a part with
/// its material of the carried model; `hf_water_map.compressed_map` is the model rasterised, none without a river. A water map that
/// holds other water than the carried rivers' stays as it is.
///
/// # Errors
///
/// A campaign tile (its river model's scale is unknown), a missing or unreadable river model, a rebuilt model that loses
/// rivers, or no tile size in the entry.
fn three_kingdoms_rivers(raw: &Tile, carried: &[(&str, &wce_tile_model::Blob)]) -> Result<(Files, String), String> {
    use crate::three_kingdoms::river as tk;
    use wce_formats::compressed_map::CompressedMap;
    use wce_formats::wsmodel::WsModel;
    const UNIT_SCALE: f32 = 2.0;
    const WATER_MAP: &str = "hf_water_map.compressed_map";
    const MODEL: &str = "river_mesh.wsmodel.rigid_model_v2";
    let get = |n: &str| carried.iter().find(|(name, _)| name.eq_ignore_ascii_case(n)).and_then(|(_, b)| b.bytes().ok());
    let model = get(MODEL).ok_or("no carried river model")?;
    let before = tk::model_rows(&model, UNIT_SCALE).ok_or("the tile's river model does not read")?;

    let entry = &raw.entry.as_ref().ok_or("the project has no tile database entry")?.root;
    let location = entry.get("location").and_then(wce_tile_model::Value::as_str).ok_or("the entry has no location")?;
    let folder = format!("{}/{}", location.replace('\\', "/"), raw.variation.as_deref().ok_or("the project has no variation")?);
    if wce_tile::tile_project::is_campaign_tile(Path::new(&format!("/{folder}"))) {
        return Err("a campaign tile's river model is not made yet".into());
    }

    let size =
        |k: &str| entry.get(k).and_then(wce_tile_model::Value::as_int).filter(|&v| v > 0).ok_or_else(|| format!("the entry has no {k}"));
    let cells = (size("width")? as usize, size("height")? as usize);
    let splines: Vec<_> = super::river::river_splines(raw, None).into_iter().filter(|segments| !segments.is_empty()).collect();
    let mut rivers = tk::splines_of(&splines, UNIT_SCALE);

    // A deletion followed by a new river can renumber the survivors even when the count is the same. Compare both ends
    // in the project's number format before falling back to part number (a moved river) or distance (a different count).
    let source = get("river_mesh.wsmodel").and_then(|b| WsModel::parse(b.to_vec()).ok());
    let material = |part| source.as_ref()?.materials.iter().find(|m| m.lod == 0 && m.part == part);
    let (instances, fitted) = super::decompile::river_nodes_of(&before, None, f64::from(UNIT_SCALE), tk::FIT_TOLERANCE);
    let original = super::river::river_splines(&Tile { rivers: fitted, ..Default::default() }, None);
    if original.len() != before.len() || original.iter().any(Vec::is_empty) {
        return Err("the carried river parts could not all be fitted".into());
    }
    let ends = |s: &[super::river::RiverSegment]| {
        let xz = |p: [f32; 3]| [p[0], p[2]];
        (xz(s[0].points[0]), xz(s[s.len() - 1].points[3]))
    };
    let mut keep = Vec::with_capacity(rivers.len());
    let mut adjusted = None;
    let mut shared_heights = vec![];
    for (i, (river, segments)) in rivers.iter_mut().zip(&splines).enumerate() {
        let (start, end) = (segments[0].points[0], segments[segments.len() - 1].points[3]);
        let apart = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let off = |rows: &[super::river::RiverRow]| apart(start, rows[0].centre) + apart(end, rows[rows.len() - 1].centre);
        let mut matching = (0..original.len()).filter(|&n| ends(&original[n]) == ends(segments));
        let matches = (matching.next(), matching.next());
        let part = match matches {
            (Some(n), None) => Some(n),
            _ if before.len() == splines.len() => Some(i),
            _ => (0..before.len()).min_by(|&a, &b| off(&before[a]).total_cmp(&off(&before[b]))),
        };
        // Endpoints alone can only identify a material. Preserve a complete match, or a verified height-only
        // edit at a repeated centre where sampling the fitted spline again would fold the river.
        let mut saved = part.filter(|&n| &original[n] == segments);
        if saved.is_none()
            && before.len() == splines.len()
            && matches == (Some(i), None)
            && let Some(changed) = tk::move_snapped_height(adjusted.as_deref().unwrap_or(&model), i, &instances[i], &original[i], segments)
        {
            adjusted = Some(changed);
            shared_heights.push(i);
            saved = Some(i);
        }
        keep.push(saved);
        river.material = part.and_then(material).map_or(tk::DEFAULT_MATERIAL, |m| &m.path).to_owned();
    }

    let mut out = tk::battle_river_files(&rivers, cells, "", &folder);
    if keep.iter().any(Option::is_some) {
        let made = out.iter().find(|(name, _)| name == MODEL).map(|(_, b)| b).ok_or("no rebuilt river model")?;
        let joined = tk::keep_river_parts(adjusted.as_deref().unwrap_or(&model), made, &keep)
            .ok_or("could not preserve the unedited river geometry")?;
        for (name, bytes) in &mut out {
            if name.ends_with(".rigid_model_v2") {
                bytes.clone_from(&joined);
            }
        }
    }
    // A change of course alone leaves both XML files intact, including the packs' attribute order and spacing.
    for (name, bytes) in &mut out {
        if name.ends_with(".wsmodel")
            && let Some(original) = get(name)
            && let Ok(mut old) = WsModel::parse(original.to_vec())
            && let Ok(new) = WsModel::parse(bytes.clone())
        {
            old.materials.sort_by_key(|m| (m.lod, m.part));
            if old == new {
                *bytes = original.to_vec();
            }
        }
    }

    let rebuilt = out.iter().find(|(name, _)| name == MODEL).map(|(_, b)| b).ok_or("no rebuilt river model")?;
    if tk::model_rows(rebuilt, UNIT_SCALE).is_none_or(|rows| rows.len() != splines.len()) {
        return Err("the rebuilt model does not contain a readable part for each river".into());
    }

    // A vertical centreline has no horizontal tangent for the banks. The sampled strip may skip the edited height.
    // Keep the authored spline and warn only for parts that were actually rebuilt.
    let note = |water: &str| {
        let mut text = water.to_owned();
        for i in &shared_heights {
            text.push_str(&format!(
                ". river_spline{i}.xml: moved coincident vertices together at the edited height and kept the original triangles"
            ));
        }
        for (i, (segments, saved)) in splines.iter().zip(&keep).enumerate() {
            if saved.is_some() {
                continue;
            }
            if let Some(k) = segments.iter().position(|s| {
                let [x, y, z] = s.points[0];
                y != s.points[3][1] && s.points.iter().all(|p| p[0] == x && p[2] == z)
            }) {
                text.push_str(&format!(
                    ". Warning: river_spline{i}.xml points {k} and {} form a vertical segment. The exported mesh may miss the requested height. Move one point horizontally or give both the same height",
                    k + 1
                ));
            }
        }
        text
    };

    let water = get(WATER_MAP);
    if let Some(water) = &water
        && tk::holds_other_water(water, &model)
    {
        out.push((WATER_MAP.to_owned(), water.to_vec()));
        return Ok((out, note("hf_water_map exported as decompiled, it holds other water than the rivers")));
    }

    let map = water.or_else(|| get("hf_height_map.compressed_map")).ok_or("no carried height map")?;
    let map = CompressedMap::parse(&map).map_err(|e| e.0)?;
    let made = tk::hf_water_map(rebuilt, map.width as usize, map.height as usize);
    let Some(made) = made else { return Ok((out, note("no hf_water_map, as the tile has no river"))) };
    let mut made = CompressedMap::parse(&made).map_err(|e| e.0)?;
    made.version = map.version;
    out.push((WATER_MAP.to_owned(), made.write()));
    Ok((out, note("hf_water_map made from them")))
}

/// Three Kingdoms' terrain made from a changed project: the meshes the tile has, its height map file, `normal.dds` and the no-go
/// outlines, each as carried but for what the changed heights reach (`three_kingdoms::terrain_edit`); the other terrain files
/// stay as carried (noted by the caller). The project's height map is the decompile's: the tile's samples inside a border subtile.
/// Heights changed where the tile's mask leaves the ground out are noted: the game has nothing there.
///
/// # Errors
///
/// The project has no 16-bit height map of a tile's size, no carried height map of its size, or a mask of another size.
pub fn three_kingdoms_terrain(raw: &Tile, carried: &[(&str, &wce_tile_model::Blob)]) -> Result<(Files, CompileNotes), String> {
    let n = super::bob_tile::HeightNumbers::of(raw);
    let hm = raw.map(MapKind::Height, 0).ok_or("the project has no height map")?;
    let wce_tile_model::Samples::U16(hs) = &hm.raster.samples else { return Err("the height map is not 16 bit".into()) };
    let (w, h, t) = (hm.raster.width as usize, hm.raster.height as usize, n.tri_density.max(1));
    if !w.is_multiple_of(t) || !h.is_multiple_of(t) || w < 3 * t || h < 3 * t {
        return Err(format!("a height map of {w} x {h} is not a tile of {t} samples per subtile with a border subtile"));
    }

    // the tile's samples, metres (row r at z = r, as the compressed map's)
    let (fw, fh) = ((w / t - 2) * t + 1, (h / t - 2) * t + 1);
    let metres: Vec<f32> = (0..fh)
        .flat_map(|y| (0..fw).map(move |x| (x, y)))
        .map(|(x, y)| f32::from(hs[(y + t) * w + x + t]) / 65535.0 * n.scale + n.min_height)
        .collect();
    use crate::three_kingdoms::{mesh_file, nogo, terrain as tk, terrain_edit as edit};
    let of_name =
        |name: &str| carried.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).and_then(|(_, b)| b.bytes().ok()).map(|b| b.to_vec());
    let old = edit::HeightMap::of(of_name)?;
    if old.size != (fw, fh) {
        return Err(format!("the heights are {fw} x {fh}, the tile's {} {} x {}", old.name, old.size.0, old.size.1));
    }

    // The terrain group changes with the buildings too (Attila stamps them into its heights; 3K does not): with the heights as carried
    // (to 1 mm, or a step of the project's range, which grows with a high edit), nothing is made and the carried files stand.
    let carried_m = old.metres();
    let same = edit::SAME.max(n.scale / 65535.0);
    let changed = |i: usize| (carried_m[i] - metres[i]).abs() >= same;
    let mut notes = CompileNotes::default();
    if !(0..metres.len()).any(changed) {
        return Ok((vec![], notes));
    }

    let (cells, mask) = (((fw - 1) / t, (fh - 1) / t), super::bob_tile::entry_mask(raw));
    if !mask.is_empty() && mask.len() != cells.0 * cells.1 {
        return Err(format!("the entry's mask has {} cells, the tile {} x {}", mask.len(), cells.0, cells.1));
    }

    let mut field = tk::Field { heights: &[], w: fw, h: fh, density: t, cells, mask: &mask, normal_strength: n.normal_strength };
    let ground = field.ground();
    let moved: Vec<f32> = (0..metres.len()).map(|i| if changed(i) && ground[i] { metres[i] - carried_m[i] } else { 0.0 }).collect();
    if (0..metres.len()).any(|i| changed(i) && !ground[i]) {
        notes.notes.push(
            "Three Kingdoms: heights were changed outside the tile's mask, where the game has no ground of it: they are NOT in the export"
                .to_owned(),
        );
        if moved.iter().all(|&m| m == 0.0) {
            return Ok((vec![], notes));
        }
    }
    let metres: Vec<f32> = carried_m.iter().zip(&moved).map(|(c, m)| c + m).collect();
    field.heights = &metres;

    let mut out: Files = vec![];
    let mut infield = None;
    for (name, mode) in [("outfield_mesh.rigid_model_v2", tk::Mode::Outfield), ("mesh.rigid_model_v2", tk::Mode::Mesh)] {
        let Some(bytes) = of_name(name) else { continue };
        let old = mesh_file::read(&bytes).map_err(|e| format!("{name}: {e}"))?;
        if let Some(new) = edit::mesh(&old, &field, &moved, mode).map_err(|e| format!("{name}: {e}"))? {
            out.push((name.to_owned(), new.write()));
            infield = (mode == tk::Mode::Mesh).then_some((old, new));
        }
    }

    // the outfield's mountains have no mesh.rigid_model_v2
    let heights = edit::heights(&field, &moved, &carried_m, infield.as_ref().map(|(old, new)| (old, new)));
    let (px, range) = edit::samples_of(&old.px, old.range, &carried_m, &heights);
    out.push((old.name.to_owned(), old.with(&px, range)));

    // hf_height_map_mesh_delta (signed metres, mostly 0: relief over flattened ground, the river paddies' +-0.5 m): kept where the heights
    // stand, 0 where they changed (what it is made from is not known; docs/formats/three_kingdoms_terrain.md).
    if let Some(bytes) = of_name("hf_height_map_mesh_delta.compressed_map")
        && let Ok(delta) = wce_formats::compressed_map::CompressedMap::parse(&bytes)
        && let Ok(dpx) = delta.pixels()
        && (delta.width as usize, delta.height as usize) == (fw, fh)
    {
        let (dlo, dhi) = (delta.header[1], delta.header[4]);
        let zero = ((-dlo / (dhi - dlo).max(1e-6)) * 65535.0).round().clamp(0.0, 65535.0) as u16;
        let new: Vec<u16> = dpx.iter().enumerate().map(|(i, &v)| if heights[i] == carried_m[i] { v } else { zero }).collect();
        if new != dpx {
            let map = edit::with_pixels(&delta, &dpx, &new, (dlo, dhi));
            out.push(("hf_height_map_mesh_delta.compressed_map".to_owned(), map.write()));
        }
    }

    // normal.dds: BOB's rule over the whole height map; the game's own blocks where the edit does not reach
    let texture = |tile: &[f32]| {
        let mut whole: Vec<f32> = hs.iter().map(|&v| f32::from(v) / 65535.0 * n.scale + n.min_height).collect();
        for (y, row) in tile.chunks_exact(fw).enumerate() {
            whole[(y + t) * w + t..][..fw].copy_from_slice(row);
        }
        tk::normal_texture(&tk::kit_heights(&whole, w, h), w, h, n.normal_strength)
    };
    let (before, after) = rayon::join(|| texture(&carried_m), || texture(&metres));
    let normal = edit::blocks(of_name("normal.dds").as_deref().unwrap_or_default(), &before, after);
    out.push(("normal.dds".to_owned(), normal));

    // bmd_nogo_data.bin: the carried one (the objects' carry) with the no-go outlines the edit changes, as BOB makes them
    let (objects, _) = super::carry::carried(raw, crate::three_kingdoms::carried_objects::CARRIED_DIR);
    if let Some((_, blob)) = objects.iter().find(|(name, _)| name.eq_ignore_ascii_case("bmd_nogo_data.bin"))
        && let Ok(bytes) = blob.bytes()
    {
        let cell = ((fw - 1) / t * 256) as f32 / (fw - 1) as f32;
        let theirs = nogo::terrain_outlines(&bytes).map_err(|e| format!("bmd_nogo_data.bin: {e}"))?;
        let outlines = nogo::edited(&theirs, [&carried_m, &metres], &ground, (fw, fh), cell);
        if outlines != theirs {
            let bmd = nogo::with_terrain_outlines(&bytes, &outlines).map_err(|e| format!("bmd_nogo_data.bin: {e}"))?;
            out.push(("bmd_nogo_data.bin".to_owned(), bmd));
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

#[cfg(test)]
mod tests {
    use super::*;
    use wce_tile_model::{Blob, OpaqueFile, Raster, RiverSplines, Samples, TileMap};

    /// A one-subtile project (128 samples a subtile, a border subtile round it) whose height map holds `inner` (129 x 129, the
    /// project's rows) at the border.
    fn project(inner: &[u16]) -> Tile {
        let (t, n, w) = (128, 129, 384);
        let mut hs = vec![0u16; w * w];
        for y in 0..w {
            for x in 0..w {
                let (sx, sy) = ((x as i64 - t).clamp(0, n - 1) as usize, (y as i64 - t).clamp(0, n - 1) as usize);
                hs[y * w + x] = inner[sy * n as usize + sx];
            }
        }
        let raster = Raster { width: w as u32, height: w as u32, channels: 1, samples: Samples::U16(hs) };
        Tile { maps: vec![TileMap { kind: MapKind::Height, index: 0, raster }], ..Default::default() }
    }

    #[test]
    fn a_three_kingdoms_projects_heights_are_the_compressed_maps_row_by_row() {
        // a map that is not the same either way up: its rows rise from 0 at row 0 (z = 0) to the top at row 128
        let n = 129usize;
        let carried: Vec<u16> = (0..n * n).map(|i| ((i / n) * 500 + (i % n)) as u16).collect();
        let mut map =
            wce_formats::compressed_map::CompressedMap::from_pixels(n as u32, n as u32, (16, 16), [0.0, 0.0, 0.0, 0.0, 1.0, 0.0], &carried);
        map.version = 2;
        let blob = Blob::Bytes(map.write().into());
        let files = [("hf_height_map.compressed_map", &blob)];

        // Unchanged: nothing made, the carried files stand.
        assert!(three_kingdoms_terrain(&project(&carried), &files).expect("terrain").0.is_empty());

        // Rows 16 to 47 raised to the top: made anew, the map in the version it had, raised at the same rows.
        let mut raised = carried.clone();
        raised[16 * n..48 * n].fill(65535);
        let (made, _) = three_kingdoms_terrain(&project(&raised), &files).expect("terrain");
        let heights = &made.iter().find(|(name, _)| name == "hf_height_map.compressed_map").expect("heights").1;
        let map = wce_formats::compressed_map::CompressedMap::parse(heights).expect("parses");
        assert_eq!(map.version, 2);
        let (lo, hi) = (map.header[1], map.header[4]);
        let metres = |v: u16| lo + f32::from(v) / 65535.0 * (hi - lo);
        let px = map.pixels().expect("pixels");
        let off = |r: usize| metres(px[r * n + 64]) - f32::from(carried[r * n + 64]) / 65535.0;
        assert!(off(32) > 0.7 && off(96).abs() < 0.01, "{} {}", off(32), off(96));
    }

    #[test]
    fn a_three_kingdoms_river_edit_leaves_the_carried_files_and_is_said() {
        let n = 129usize;
        let map = wce_formats::compressed_map::CompressedMap::from_pixels(
            n as u32,
            n as u32,
            (16, 16),
            [0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            &vec![0; n * n],
        );
        let mut tile = project(&vec![0; n * n]);
        let prints = super::super::carry::text(&fingerprints(&tile)).into_bytes();
        let mesh = crate::three_kingdoms::terrain::empty_model();
        let files = [("hf_height_map.compressed_map", map.write()), (MESHES[0], mesh.clone()), (MESHES[1], mesh)];
        for (name, bytes) in files.iter().cloned().chain([(super::super::carry::FINGERPRINTS, prints)]) {
            tile.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data: Blob::Bytes(bytes.into()) });
        }

        let made = |tile: &Tile| {
            let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
            stage_b_files(tile, &ctx, &TileConventions::THREE_KINGDOMS).expect("stage B")
        };
        let same = |out: &Files| files.iter().all(|(name, bytes)| out.iter().any(|(n, b)| n == name && b == bytes));
        let (out, notes) = made(&tile);
        assert!(same(&out) && notes.notes.is_empty(), "{:?}", notes.notes);

        // another entry (the first save fits its height range to the heights): nothing of the terrain is lost
        tile.entry = Some(wce_tile_model::Entry { file_name: "tile.xml".into(), root: wce_tile_model::Node::new("TILE") });
        let (out, notes) = made(&tile);
        assert!(same(&out) && notes.notes.is_empty(), "{:?}", notes.notes);

        tile.rivers.push(RiverSplines { index: Some(0), root: wce_tile_model::Node::new("river") });
        let (out, notes) = made(&tile);
        assert!(same(&out), "no mesh gets another game's river");
        assert!(notes.notes.iter().any(|n| n.contains("rivers") && n.contains("NOT in the export")), "{:?}", notes.notes);

        // an empty ground type map is no edit, a painted one is said
        for (green, said) in [(0, false), (128, true)] {
            let raster = Raster { width: 1, height: 1, channels: 4, samples: Samples::U8(vec![0, green, 0, 255]) };
            tile.maps.retain(|m| m.kind != MapKind::GroundType);
            tile.maps.push(TileMap { kind: MapKind::GroundType, index: 0, raster });
            assert_eq!(made(&tile).1.notes.iter().any(|n| n.contains("ground types")), said);
        }
    }

    /// A Three Kingdoms project with rivers (the files' frame, across its one cell at these z): its river files as BOB makes them, each
    /// river with its own material, and its fingerprints.
    fn river_project(zs: &[f32]) -> Tile {
        use crate::three_kingdoms::river as tk;
        let n = 129usize;
        let map = |version, px: &[u16]| {
            let mut m =
                wce_formats::compressed_map::CompressedMap::from_pixels(n as u32, n as u32, (16, 16), [0.0, 0.0, 0.0, 0.0, 1.0, 0.0], px);
            m.version = version;
            m.write()
        };
        let mut tile = project(&vec![0; n * n]);
        let mut entry = wce_tile_model::Node::new("TILE");
        for (k, v) in [("width", 1), ("height", 1)] {
            entry.set(k, wce_tile_model::Value::Int(v));
        }

        entry.set("location", wce_tile_model::Value::Str(r"terrain\tiles\battle\river".into()));
        tile.entry = Some(wce_tile_model::Entry { file_name: "river_two.xml".into(), root: entry });
        tile.variation = Some("two".into());
        tile.rivers = zs.iter().enumerate().map(|(i, &z)| river(i as u32, z)).collect();
        let mut rivers = tk::splines_of(&super::super::river::river_splines(&tile, None), 2.0);
        for (i, r) in rivers.iter_mut().enumerate() {
            r.material = format!("materials/{i}.xml.material");
        }

        let made = tk::battle_river_files(&rivers, (1, 1), "", "terrain/tiles/battle/river/two");
        let prints = super::super::carry::text(&fingerprints(&tile)).into_bytes();
        let others = [
            ("hf_height_map.compressed_map", map(3, &vec![0; n * n])),
            ("hf_water_map.compressed_map", map(2, &vec![0; n * n])),
            (super::super::carry::FINGERPRINTS, prints),
        ];
        for (name, bytes) in made.into_iter().chain(others.map(|(n, b)| (n.to_owned(), b))) {
            tile.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data: Blob::Bytes(bytes.into()) });
        }

        tile
    }

    /// A straight river 10 wide along x at the files' z.
    fn river(index: u32, z: f32) -> RiverSplines {
        use wce_tile_model::{Node, Value};
        let mut spline = Node::new("SPLINE");
        for k in 0..4 {
            let mut point = Node::new(format!("POINT{k}").as_str());
            for (name, v) in [("x", 16.0 + 32.0 * k as f32), ("y", -2.0), ("z", z), ("width", 10.0)] {
                point.set(name, Value::Float(f64::from(v)));
            }

            spline.children.push(point);
        }

        let mut root = Node::new("SEGMENTED_SPLINE");
        root.children.push(spline);
        RiverSplines { index: Some(index), root }
    }

    #[test]
    fn moving_a_river_keeps_the_model_references_byte_for_byte() {
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let mut tile = river_project(&[30.0, 90.0]);
        // Material order in the XML need not be part order. The two files have different geometry references.
        let mut expected = vec![];
        for name in ["river_mesh.wsmodel", "outfield_river_mesh.wsmodel"] {
            let file = tile.files.iter_mut().find(|f| f.path == format!("{CARRIED_DIR}/{name}")).unwrap();
            let xml = String::from_utf8(file.data.bytes().unwrap().to_vec()).unwrap();
            let mut lines = xml.lines().collect::<Vec<_>>();
            lines.swap(3, 4);
            let bytes = lines.join("\r\n").into_bytes();
            file.data = Blob::Bytes(bytes.clone().into());
            expected.push((name.to_owned(), bytes));
        }

        tile.rivers[0] = river(0, 32.0);
        let (after, notes) = stage_b_files(&tile, &ctx, &TileConventions::THREE_KINGDOMS).unwrap();
        assert!(notes.notes.iter().any(|n| n.contains("river models made")), "{:?}", notes.notes);
        assert!(expected.iter().all(|entry| after.contains(entry)));
    }

    #[test]
    fn rebuilt_vertical_river_segment_warns_without_dropping_the_export() {
        use wce_tile_model::Value;
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let mut tile = river_project(&[30.0]);
        let segments = &mut tile.rivers[0].root.children;
        let mut first = segments[0].clone();
        for point in &mut first.children {
            point.set("x", Value::Float(16.0));
        }
        first.children[0].set("y", Value::Float(3.0));
        first.children[1].set("y", Value::Float(3.0));
        segments.insert(0, first);
        let (_, notes) = stage_b_files(&tile, &ctx, &TileConventions::THREE_KINGDOMS).unwrap();
        assert!(notes.notes.iter().any(|n| n.contains("river_spline0.xml points 0 and 1 form a vertical segment")), "{:?}", notes.notes);
        tile.rivers[0].root.children[0].children[1].set("x", Value::Float(17.0));
        let (_, notes) = stage_b_files(&tile, &ctx, &TileConventions::THREE_KINGDOMS).unwrap();
        assert!(notes.notes.iter().any(|n| n.contains("river models made")));
        assert!(!notes.notes.iter().any(|n| n.contains("vertical segment")));
    }

    #[test]
    fn a_collapsed_three_kingdoms_river_keeps_the_carried_files() {
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let made = |tile: &Tile| stage_b_files(tile, &ctx, &TileConventions::THREE_KINGDOMS).expect("stage B");
        let mut tile = river_project(&[30.0]);
        let (before, _) = made(&tile);
        for point in &mut tile.rivers[0].root.children[0].children {
            point.set("x", wce_tile_model::Value::Float(16.0));
        }

        let (after, notes) = made(&tile);
        assert!(before == after);
        assert!(notes.notes.iter().any(|n| n.contains("rivers") && n.contains("NOT in the export")), "{:?}", notes.notes);
    }

    #[test]
    fn changing_one_river_does_not_resample_the_other_parts() {
        use crate::three_kingdoms::river as tk;
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let mut tile = river_project(&[30.0, 90.0]);
        let name = "river_mesh.wsmodel.rigid_model_v2";
        let file = tile.files.iter_mut().find(|f| f.path == format!("{CARRIED_DIR}/{name}")).unwrap();
        let mut original = file.data.bytes().unwrap().to_vec();
        let rows = tk::model_rows(&original, 2.0).unwrap();
        let (_, fitted) = super::super::decompile::river_nodes_of(&rows, None, 2.0, tk::FIT_TOLERANCE);
        // A normal byte on the first river that no spline records. A full rebuild would discard it.
        let normal = |bytes: &[u8]| {
            let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            let first = word(0x98);
            first + word(first + 8) + 32
        };
        let marker = normal(&original);
        original[marker] ^= 0x3f;
        let expected = original[marker];
        file.data = Blob::Bytes(original.into());
        tile.rivers = fitted;
        tile.rivers[1] = river(1, 72.0);
        let (after, notes) = stage_b_files(&tile, &ctx, &TileConventions::THREE_KINGDOMS).unwrap();
        assert!(notes.notes.iter().any(|n| n.contains("river models made")), "{:?}", notes.notes);
        let made = &after.iter().find(|(n, _)| n == name).unwrap().1;
        let now = tk::model_rows(made, 2.0).unwrap();
        assert_eq!(now[0], rows[0]);
        assert_ne!(now[1], rows[1]);
        assert_eq!(made[normal(made)], expected);
    }

    #[test]
    fn replacing_a_river_keeps_the_materials_of_renumbered_survivors() {
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let mut tile = river_project(&[30.0, 60.0, 90.0]);
        tile.rivers = vec![river(0, 60.0), river(1, 90.0), river(2, 20.0)];
        let (after, notes) = stage_b_files(&tile, &ctx, &TileConventions::THREE_KINGDOMS).unwrap();
        assert!(notes.notes.iter().any(|n| n.contains("river models made")), "{:?}", notes.notes);
        for name in ["river_mesh.wsmodel", "outfield_river_mesh.wsmodel"] {
            let xml = after.iter().find(|(n, _)| n == name).unwrap();
            let model = wce_formats::wsmodel::WsModel::parse(xml.1.clone()).unwrap();
            for part in 0..2 {
                let m = model.materials.iter().find(|m| m.lod == 0 && m.part == part).unwrap();
                assert_eq!(m.path, format!("materials/{}.xml.material", part + 1));
            }
        }
    }

    #[test]
    fn a_removed_three_kingdoms_river_leaves_the_others_as_they_were() {
        use crate::three_kingdoms::river as tk;
        let ctx = StageB { roots: &[], models: &|_| None, height_meshes: None };
        let made = |tile: &Tile| stage_b_files(tile, &ctx, &TileConventions::THREE_KINGDOMS).expect("stage B");
        let file = |out: &Files, name: &str| out.iter().find(|(n, _)| n == name).map(|(_, b)| b.clone());
        let (model, water) = ("river_mesh.wsmodel.rigid_model_v2", "hf_water_map.compressed_map");
        let mut tile = river_project(&[30.0, 90.0]);
        let (before, notes) = made(&tile);
        assert!(notes.notes.is_empty(), "{:?}", notes.notes);
        let rows = |out: &Files| tk::model_rows(&file(out, model).expect("model"), 2.0).expect("reads");
        assert_eq!(rows(&before).len(), 2);

        // the first removed: the other is the first now, in its place and with its material
        tile.rivers = vec![river(0, 90.0)];
        let (out, _) = made(&tile);
        let (was, is) = (rows(&before), rows(&out));
        assert_eq!((is.len(), is[0].len()), (1, was[1].len()));
        assert!(is[0].iter().zip(&was[1]).all(|(a, b)| (0..3).all(|k| (a.centre[k] - b.centre[k]).abs() < 1e-3)));
        let wsmodel = String::from_utf8(file(&out, "river_mesh.wsmodel").expect("wsmodel")).expect("text");
        let model_xml = wce_formats::wsmodel::WsModel::parse(wsmodel.as_bytes().to_vec()).unwrap();
        assert_eq!(model_xml.materials.len(), 1);
        assert_eq!(model_xml.materials[0].path, "materials/1.xml.material");
        assert!(wsmodel.contains("<geometry>terrain/tiles/battle/river/two/river_mesh.wsmodel.rigid_model_v2</geometry>"), "{wsmodel}");
        let map = wce_formats::compressed_map::CompressedMap::parse(&file(&out, water).expect("water")).expect("parses");
        assert_eq!(map.version, 2);

        // both removed: a model without parts, no water map
        tile.rivers.clear();
        let (out, _) = made(&tile);
        assert!(rows(&out).is_empty() && file(&out, water).is_none());
        assert_eq!(out.len(), before.len() - 1);

        // a model that does not read as rivers: nothing is made of it
        let at = tile.files.iter_mut().find(|f| f.path.ends_with(&format!("/{model}")) && !f.path.contains("outfield")).expect("model");
        let mut bytes = at.data.bytes().expect("bytes").to_vec();
        bytes.truncate(bytes.len() - 1);
        at.data = Blob::Bytes(bytes.into());
        let (out, notes) = made(&tile);
        assert_eq!(out.len(), before.len());
        assert!(notes.notes.iter().any(|n| n.contains("rivers") && n.contains("NOT in the export")), "{:?}", notes.notes);
    }
}
