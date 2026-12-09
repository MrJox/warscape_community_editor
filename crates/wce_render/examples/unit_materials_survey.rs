//! Every model the game's variant mesh definitions name (units, characters, ships' crews, props), and every other `.rigid_model_v2`
//! (buildings, vegetation), by material type and vertex format; the texture types each material type carries, the textures no pack
//! has, and the decals: what a renderer has to draw, without a unit key to start from.
//!
//!   cargo run --release -p wce_render --example unit_materials_survey -- <game folder> [mod pack...]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use wce_formats::variant_mesh::VariantMeshFile;
use wce_vfs::{Config, GameProfile, Vfs};

fn norm(p: &str) -> String {
    p.replace('\\', "/").trim_start_matches('/').to_lowercase()
}

#[derive(Default)]
struct Tally {
    /// (material type, vertex format) -> meshes, models, an example.
    kinds: BTreeMap<(String, String), (usize, BTreeSet<String>)>,
    /// material type -> texture type -> meshes.
    textures: BTreeMap<String, BTreeMap<String, usize>>,
    /// material type -> params (floats, vectors, ints, strings ids) seen.
    params: BTreeMap<String, BTreeSet<String>>,
    /// texture type -> missing files.
    missing: BTreeMap<String, BTreeSet<String>>,
    failed: Vec<String>,
}

fn survey(vfs: &Vfs, models: &BTreeSet<String>, t: &mut Tally) {
    let exists: HashSet<String> = vfs.list("", ".dds").into_iter().map(norm).collect();
    for path in models {
        let Ok(bytes) = vfs.read(path) else {
            t.failed.push(format!("{path}: in no pack"));
            continue;
        };
        let model = match wce_formats::rigid_model::decode(&bytes) {
            Ok(m) => m,
            Err(e) => {
                t.failed.push(format!("{path}: {e}"));
                continue;
            }
        };
        let Some(lod) = model.lods().first() else { continue };
        for block in lod.mesh_blocks() {
            let (mesh, material) = (block.mesh(), block.material());
            let mt = format!("{:?}", mesh.material_type());
            let vf = format!("{:?}", material.vertex_format());
            let e = t.kinds.entry((mt.clone(), vf)).or_default();
            e.0 += 1;
            if e.1.len() < 3 {
                e.1.insert(path.clone());
            }
            for tex in material.textures() {
                let tt = format!("{:?}", tex.tex_type());
                *t.textures.entry(mt.clone()).or_default().entry(tt.clone()).or_default() += 1;
                let p = norm(tex.path());
                let dds =
                    if p.ends_with(".dds") { p.clone() } else { format!("{}.dds", p.rsplit_once('.').map_or(p.as_str(), |(s, _)| s)) };
                if !p.is_empty() && !exists.contains(&dds) && !exists.contains(&p) {
                    // An Assembly Kit path (`.../working_data/variantmeshes/...`): is it in the packs below `working_data`?
                    let kit = p.split_once("/working_data/").map(|(_, rest)| rest.to_owned());
                    let tag = match kit {
                        Some(k) if exists.contains(&k) => format!("{tt} (kit path, in the packs as {k})"),
                        Some(_) => format!("{tt} (kit path, not in the packs)"),
                        None => tt,
                    };
                    t.missing.entry(tag).or_default().insert(p);
                }
            }
            let ps = t.params.entry(mt).or_default();
            for (id, _) in material.params_f32() {
                ps.insert(format!("f{id}"));
            }
            for (id, _) in material.params_vector4df32() {
                ps.insert(format!("v{id}"));
            }
            for (id, _) in material.params_i32() {
                ps.insert(format!("i{id}"));
            }
            for (id, s) in material.params_string() {
                ps.insert(format!("s{id}={}", s.chars().take(40).collect::<String>()));
            }
        }
    }
}

fn report(name: &str, t: &Tally) {
    println!("\n==== {name}: {} meshes", t.kinds.values().map(|v| v.0).sum::<usize>());
    for ((mt, vf), (n, ex)) in &t.kinds {
        println!("  {mt:28} {vf:12} {n:7}  e.g. {}", ex.iter().next().cloned().unwrap_or_default());
    }
    println!("  -- texture types per material type");
    for (mt, tt) in &t.textures {
        println!("  {mt}: {}", tt.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));
    }
    println!("  -- params per material type");
    for (mt, ps) in &t.params {
        let short: Vec<&String> = ps.iter().take(12).collect();
        println!("  {mt}: {short:?}{}", if ps.len() > 12 { format!(" (+{})", ps.len() - 12) } else { String::new() });
    }
    println!("  -- textures in no pack, by type");
    for (tt, ps) in &t.missing {
        println!("  {tt}: {} (e.g. {})", ps.len(), ps.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
    }
    println!("  -- failed: {}", t.failed.len());
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for f in &t.failed {
        *why.entry(f.rsplit_once(": ").map_or(f.clone(), |(_, w)| w.to_owned())).or_default() += 1;
    }
    println!("    by reason: {why:?}");
    for f in t.failed.iter().filter(|f| !f.ends_with("in no pack")).take(12) {
        println!("    {f}");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("unit_materials_survey <game folder> [mod pack...]");
        std::process::exit(2);
    };
    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.use_mods = true;
    config.mod_packs = Some(args.collect());
    let vfs = Vfs::mount(&config).expect("the game's packs");
    println!("{} packs, {} missing mods", vfs.packs().len(), vfs.missing_mods().len());

    // The definitions: their models, decals, masks and tints.
    let mut unit_models = BTreeSet::new();
    let (mut decal_meshes, mut decal_missing, mut tints, mut masks, mut with_mesh) = (0, BTreeSet::new(), 0usize, 0usize, 0usize);
    let mut attrs: BTreeMap<String, usize> = BTreeMap::new();
    let mut mask_values: BTreeMap<String, usize> = BTreeMap::new();
    let mut tinted: BTreeSet<String> = BTreeSet::new();
    let exists: HashSet<String> = vfs.list("", "").into_iter().map(norm).collect();
    for path in vfs.list("", ".variantmeshdefinition") {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(f) = VariantMeshFile::parse(bytes) else { continue };
        for (i, e) in f.doc.elements().iter().enumerate() {
            for a in &e.attrs {
                *attrs.entry(format!("{}@{}", e.name, a.name)).or_default() += 1;
            }
            if e.name != "VARIANT_MESH" {
                continue;
            }
            let attr = |n: &str| f.doc.get(i, n).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
            if let Some(m) = attr("model") {
                with_mesh += 1;
                unit_models.insert(norm(&m));
            }
            for d in [attr("decal_diffuse"), attr("decal_normal")].into_iter().flatten() {
                decal_meshes += 1;
                // As the assembly finds them: a `.texture_array` of alternatives, else the name as a `.dds`.
                let read = |p: &str| vfs.read(p).ok();
                for alt in wce_render::unit_assembly::decals(&read, &d) {
                    if !exists.contains(&norm(&alt)) {
                        decal_missing.insert(norm(&alt));
                    }
                }
            }
            masks += usize::from(attr("mask0").is_some() || attr("mask1").is_some() || attr("mask2").is_some());
            let n_tints = f.doc.elements()[i].children.iter().filter(|c| f.doc.elements()[**c].name == "TINT").count();
            tints += n_tints;
            // The masks' values, with and without a tint on the mesh.
            let key = format!(
                "tint {} masks {}/{}/{}/{}",
                n_tints.min(2),
                attr("mask0").unwrap_or_else(|| "-".into()),
                attr("mask1").unwrap_or_else(|| "-".into()),
                attr("mask2").unwrap_or_else(|| "-".into()),
                attr("mask3").unwrap_or_else(|| "-".into())
            );
            if let Some(m) = attr("model") {
                *mask_values.entry(key).or_default() += 1;
                if n_tints > 0 {
                    tinted.insert(norm(&m));
                }
            }
        }
    }
    println!(
        "definitions: {with_mesh} meshes, {} models, {decal_meshes} decal textures named ({} in no pack), {masks} with masks, {tints} tints",
        unit_models.len(),
        decal_missing.len()
    );
    for d in decal_missing.iter().take(10) {
        println!("  decal in no pack: {d}");
    }
    println!("attributes: {}", attrs.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));

    for (k, v) in &mask_values {
        println!("  {k}: {v}");
    }
    // Tinted models' meshes by material type: with a colour mask texture, without one, and with one no pack has.
    let mut no_mask: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let all_dds: HashSet<String> = vfs.list("", ".dds").into_iter().map(norm).collect();
    for path in &tinted {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(model) = wce_formats::rigid_model::decode(&bytes) else { continue };
        let Some(lod) = model.lods().first() else { continue };
        for b in lod.mesh_blocks() {
            let mask = b.material().textures().iter().find(|t| format!("{:?}", t.tex_type()) == "Mask").map(|t| norm(t.path()));
            let e = no_mask.entry(format!("{:?}", b.mesh().material_type())).or_default();
            match mask {
                None => e[1] += 1,
                Some(m) if all_dds.contains(&m) || m.contains("test_") => e[0] += 1,
                Some(_) => e[2] += 1,
            }
        }
    }
    println!("tinted models {}: meshes with mask / without / mask in no pack: {no_mask:?}", tinted.len());
    let mut units = Tally::default();
    survey(&vfs, &unit_models, &mut units);
    report("models of the variant mesh definitions", &units);

    let others: BTreeSet<String> = vfs.list("", ".rigid_model_v2").into_iter().map(norm).filter(|p| !unit_models.contains(p)).collect();
    let mut rest = Tally::default();
    survey(&vfs, &others, &mut rest);
    report("every other rigid_model_v2", &rest);
}
