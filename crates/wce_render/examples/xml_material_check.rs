//! xml_material_check: Three Kingdoms' models against the material shaders the renderer draws (`renderer::xml_material`).
//!
//!   WCE_GAME_KEY=three_kingdoms cargo run --release -p wce_render --example xml_material_check      (the game folder: the settings or WCE_GAME)
//!
//! Gates, for every shader of `MATERIAL_SHADERS`: its two compiled shaders load and are the ones its G-buffer technique names, with
//! the states the pass draws with; its node graph reads. For every `.wsmodel` in the packs with a material of such a shader: the mesh
//! it is for is a static one (the rigid vertex layout) of the default material or TerrainBlend; every texture the pixel shader reads
//! is given, by the material or by the graph, and is a file of the packs (a key of the asset variation database: in each of its
//! climates) or one of `NOT_IN_THE_GAME`; every parameter is given; the vertices are where the mesh's box in the file is.
//!
//! Report: the textures that are in no pack, the TerrainBlend meshes whose vertices are not read right (rpfm_lib takes another layout
//! for them after version 6: they are millimetres small, so nothing of them is seen), the models with a material file that names no
//! shader (all but one are groups, `.xml.matgroup`: a material for each of the mesh's states, which the renderer does not read), and
//! the models with a material that has neither a shader drawn nor a base colour texture, by shader.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::asset_variation_db::{AssetVariationDb, PATH as VARIATION_DB};
use rpfm_lib::files::rigidmodel::materials::MaterialType;
use rpfm_lib::files::rigidmodel::vertices::VertexFormat;
use wce_d3d11::*;
use wce_formats::wsmodel::{WsModel, XmlMaterial};
use wce_formats::xml_doc::XmlDoc;
use wce_foundation::settings::Settings;
use wce_render::cbuffers::ConstantBuffers;
use wce_render::gpu_adapter::choose_adapter;
use wce_render::renderer::xml_material::{MATERIAL_SHADERS, asset_file, material_shader, texture_name};
use wce_render::shader_lib::{GameShader, ShaderLibrary};
use wce_vfs::{Config, GameProfile, Vfs};

/// The textures these materials name that no pack of the game has. The renderer has a stand-in for them.
const NOT_IN_THE_GAME: [&str; 9] = [
    "rigidmodels/terrain_props/temperate/textures/3k_main_tmp_mountain_cliff1_tiled_occlusion.dds",
    "rigidmodels/terrain_props/yellowstone/textures/3k_ard_mountainlarge01_occlusion.dds",
    "rigidmodels/terrain_props/yellowstone/textures/3k_ard_mountainlarge02_occlusion.dds",
    "rigidmodels/terrain_props/yellowstone/textures/3k_ard_mountainlarge03_occlusion.dds",
    "rigidmodels/terrain_props/yellowstone/textures/3k_ard_mountainlarge04_occlusion.dds",
    "terrain/textures/battle/cld_rock0_material_map.dds",
    "terrain/textures/battle/cld_rock0_normal.dds",
    "terrain/textures/battle/sbt_grass1_material_map.dds",
    "terrain/textures/battle/sbt_grass1_normal.dds",
];

#[derive(Default)]
struct Gate {
    failures: BTreeSet<String>,
}

impl Gate {
    fn check(&mut self, ok: bool, msg: impl Fn() -> String) {
        if !ok {
            self.failures.insert(msg());
        }
    }
}

fn make_device() -> Option<ID3D11Device> {
    // SAFETY: before other threads; valid arguments.
    unsafe {
        init_platform();
        let adapter = choose_adapter();
        let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        let mut dev = None;
        D3D11CreateDevice(
            adapter.as_ref(),
            driver,
            HMODULE::default(),
            0,
            Some([D3D_FEATURE_LEVEL_11_0].as_ptr()),
            1,
            D3D11_SDK_VERSION as u32,
            Some(&mut dev),
            None,
            None,
        )
        .ok()
        .ok()?;
        dev
    }
}

/// A shader that is drawn: its pixel shader's textures (`t_xml_*`) and parameters, and its graph's defaults.
struct Drawn {
    textures: Vec<String>,
    params: Vec<String>,
    defaults: XmlMaterial,
}

/// The G-buffer technique of `shaders/<name>.xml.shader`: the entries and the states the pass draws with.
fn check_technique(g: &mut Gate, doc: &XmlDoc, name: &str, vs: &str, ps: &str) {
    let find = |of: usize, name: &str| {
        let mut open = doc.elements()[of].children.clone();
        while let Some(e) = open.pop() {
            if doc.elements()[e].name == name {
                return doc.inner_text(e).map(|t| String::from_utf8_lossy(&t).trim().to_owned()).unwrap_or_default();
            }
            open.extend(&doc.elements()[e].children);
        }
        String::new()
    };
    let technique = (0..doc.elements().len()).find(|&e| doc.elements()[e].name == "TECHNIQUE" && find(e, "svt") == "SVT_GBUFFER");
    let Some(e) = technique else { return g.check(false, || format!("{name}: no G-buffer technique")) };
    for (element, stage, file) in [("vs", "vs", vs), ("ps", "ps", ps)] {
        let entry = find(e, element);
        g.check(file.ends_with(&format!("_sm_5_0__{stage}_{entry}")), || format!("{name}: {file} is not the technique's {entry}"));
    }

    // `rs_back`, `ds_gbuffer`
    let states = [("cull_mode", "CULL_MODE_CCW"), ("depth_bias", "0"), ("depth_function", "CF_LESSEQUAL"), ("stencil_ref_val", "1")];
    for (state, expected) in states {
        let value = find(e, state);
        g.check(value == expected, || format!("{name}: {state} {value} (drawn with {expected})"));
    }
}

fn run(g: &mut Gate) -> Result<(), String> {
    let dev = make_device().ok_or("no Direct3D 11 device")?;
    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let vfs = Vfs::mount(&Config::new(game, GameProfile::from_env().clone())).map_err(|e| e.to_string())?;
    let read = |path: &str| vfs.read(path).map_err(|e| format!("{path}: {e}"));

    let (mut lib, mut cbs) = (ShaderLibrary::new(&dev), ConstantBuffers::default());
    let mut drawn = vec![];
    for (name, vs, ps) in MATERIAL_SHADERS {
        let mut load = |file: &str| lib.get(&read, &mut cbs, file).map_err(|e| format!("{name}: {file}: {}", e.0));
        load(vs)?;
        let shader: std::rc::Rc<GameShader> = load(ps)?;
        check_technique(g, &XmlDoc::parse(read(&format!("shaders/{name}.xml.shader"))?).map_err(|e| e.to_string())?, name, vs, ps);
        let defaults = XmlMaterial::parse_graph(read(&format!("shaders/{name}.xml"))?)?;
        let textures: Vec<_> = shader.textures.keys().cloned().collect();
        let params: Vec<_> = shader.params.keys().cloned().collect();
        g.check(textures.iter().all(|t| t.starts_with("t_xml_")), || format!("{name}: reads more than the material: {textures:?}"));
        g.check(shader.cbuffers.keys().all(|c| c == "shader_params"), || {
            format!("{name}: reads more than the material: {:?}", shader.cbuffers)
        });
        println!("{name}: {} textures, {} parameters", textures.len(), params.len());
        drawn.push(Drawn { textures, params, defaults });
    }

    let db = AssetVariationDb::decode(&mut Cursor::new(read(VARIATION_DB)?), &None).map_err(|e| e.to_string())?;
    let climates = db.category("climate").map(|c| c.values().clone()).unwrap_or_default();
    g.check(!climates.is_empty(), || format!("{VARIATION_DB}: no climates"));

    let (mut models, mut with_own, mut meshes, mut textures) = (0, 0, 0, BTreeSet::new());
    let mut misread = 0;
    let mut missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut uncoloured: BTreeMap<String, usize> = BTreeMap::new();
    let (mut uncoloured_models, mut nameless_models) = (0, 0);
    let mut materials: BTreeMap<String, Option<XmlMaterial>> = BTreeMap::new();
    for path in vfs.list("", ".wsmodel") {
        let Ok(ws) = WsModel::parse(read(path)?) else { continue };
        models += 1;
        let mut own = vec![];
        let mut without = BTreeSet::new();
        let mut nameless = false;
        for m in &ws.materials {
            let material =
                materials.entry(m.path.clone()).or_insert_with(|| read(&m.path).ok().and_then(|bytes| XmlMaterial::parse(bytes).ok()));
            let Some(material) = material else { continue };
            if let Some(row) = material_shader(&material.shader) {
                own.push((m, row, material.clone().or_defaults(&drawn[row].defaults)));
            } else if material.shader.is_empty() {
                nameless = true;
            } else if !material.textures.iter().any(|(slot, _)| matches!(slot.as_str(), "s_xml_base_colour" | "s_xml_diffuse")) {
                without.insert(material.shader.clone());
            }
        }

        nameless_models += usize::from(nameless);
        uncoloured_models += usize::from(!without.is_empty());
        for shader in without {
            *uncoloured.entry(shader).or_default() += 1;
        }

        if own.is_empty() {
            continue;
        }

        with_own += 1;
        let model = wce_formats::rigid_model::decode(&read(&ws.geometry)?).map_err(|e| format!("{}: {e}", ws.geometry))?;
        for (m, row, material) in own {
            let block = model.lods().get(m.lod).and_then(|l| l.mesh_blocks().get(m.part));
            let kind = block.map(|b| (*b.mesh().material_type(), *b.material().vertex_format()));
            g.check(matches!(kind, Some((MaterialType::DefaultMaterial | MaterialType::TerrainBlend, VertexFormat::Static))), || {
                format!("{path}: part {} of LOD {} is {kind:?}", m.part, m.lod)
            });
            if let Some((mesh, pivot)) = block.map(|b| (b.mesh(), b.material().v_pivot())) {
                // From the pivot, inside its box and not vanishingly small in it (a part's box can be larger than the part).
                let (min, max) = (mesh.min_bb(), mesh.max_bb());
                let boxes = [(min.x - pivot.x, max.x - pivot.x), (min.y - pivot.y, max.y - pivot.y), (min.z - pivot.z, max.z - pivot.z)];
                let size = boxes.iter().map(|(min, max)| max - min).fold(0.0, f32::max);
                let mut extents = [(f32::MAX, f32::MIN); 3];
                for p in mesh.vertices().iter().map(|v| v.position()) {
                    for (e, x) in extents.iter_mut().zip([p.x, p.y, p.z]) {
                        *e = (e.0.min(x), e.1.max(x));
                    }
                }

                let inside = extents.iter().zip(boxes).all(|(e, b)| e.0 >= b.0 - 0.05 * size && e.1 <= b.1 + 0.05 * size);
                let right = inside && extents.iter().any(|e| e.1 - e.0 > 0.1 * size);
                g.check(right || *mesh.material_type() == MaterialType::TerrainBlend, || {
                    format!("{path}: the vertices of part {} of LOD {} are not in its box: {extents:?}, {boxes:?}", m.part, m.lod)
                });
                misread += usize::from(!right);
            }

            meshes += 1;
            for name in &drawn[row].textures {
                if let Some((_, file)) = material.textures.iter().find(|(slot, _)| texture_name(slot) == *name) {
                    if vfs.owner(file).is_some() {
                        textures.insert(file.clone());
                    } else {
                        g.check(NOT_IN_THE_GAME.contains(&file.as_str()), || format!("{}: {name}: {file} is in no pack", m.path));
                        missing.entry(file.clone()).or_default().insert(m.path.clone());
                    }
                } else if let Some((_, key)) = material.assets.iter().find(|(slot, _)| texture_name(slot) == *name) {
                    for climate in climates.iter().map(String::as_str).chain([""]) {
                        let file = asset_file(&db, key, climate);
                        g.check(file.as_ref().is_some_and(|f| vfs.owner(f).is_some()), || {
                            format!("{}: {name}: {key} in climate {climate:?}: {file:?}", m.path)
                        });
                        textures.extend(file);
                    }
                } else {
                    g.check(false, || format!("{}: no {name}", m.path));
                }
            }

            for name in &drawn[row].params {
                let value = material.params.iter().find(|(n, ..)| format!("sp_{n}") == *name);
                g.check(value.is_some_and(|(.., v)| !v.is_empty()), || format!("{}: no {name}", m.path));
            }
        }
    }

    println!("{models} models, {with_own} with a shader of their own: {meshes} meshes, {} textures", textures.len());
    println!("{} textures in no pack, drawn with a stand-in:", missing.len());
    for (file, materials) in &missing {
        println!("  {file} (materials: {})", materials.len());
    }

    println!("{misread} TerrainBlend meshes whose vertices are not read right: not seen");
    println!("{nameless_models} models with a material file that names no shader: not read");
    println!("{uncoloured_models} models with a material without a colour, by shader:");
    let mut uncoloured: Vec<_> = uncoloured.into_iter().collect();
    uncoloured.sort_by_key(|(name, n)| (std::cmp::Reverse(*n), name.clone()));
    for (shader, n) in uncoloured {
        println!("  {n} {shader}");
    }

    g.check(with_own > 0, || "no model has a material shader that is drawn (not Three Kingdoms?)".to_owned());
    Ok(())
}

fn main() {
    let mut g = Gate::default();
    if let Err(e) = run(&mut g) {
        println!("error: {e}");
        std::process::exit(if e == "no Direct3D 11 device" { 2 } else { 1 });
    }

    for failure in &g.failures {
        println!("FAIL: {failure}");
    }

    println!("{}", if g.failures.is_empty() { "all passed" } else { "FAILED" });
    std::process::exit(i32::from(!g.failures.is_empty()));
}
