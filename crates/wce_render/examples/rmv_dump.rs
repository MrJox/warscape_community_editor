//! Prints what rpfm_lib decodes of a rigid model: per LOD-0 mesh the material type, vertex format, pivot, header bounds and the bounds of the decoded vertices.
//! With `--profile`, also LOD 0's shape across z (the model's own frame, the pivot added): per 2-unit band of z, the lowest and
//! highest vertex and how many vertices; which side a cliff piece's face is on (its top runs back from the face's edge).
//!
//!   cargo run --release -p wce_render --example rmv_dump -- <file.rigid_model_v2> [--profile]

use std::io::Cursor;

use rpfm_lib::files::rigidmodel::RigidModel;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let bytes = std::fs::read(args.first().expect("a file")).expect("readable");
    let profile = args.iter().any(|a| a == "--profile");
    let extra = DecodeableExtraData::default();
    let model = RigidModel::decode(&mut Cursor::new(&bytes), &Some(extra)).expect("decodes");
    let mut bands = std::collections::BTreeMap::<i32, (f32, f32, usize)>::new();
    for (l, lod) in model.lods().iter().enumerate() {
        for block in lod.mesh_blocks() {
            let (mesh, material) = (block.mesh(), block.material());
            let (mut lo, mut hi) = ([1e30f32; 3], [-1e30f32; 3]);
            let pv = material.v_pivot();
            for v in mesh.vertices() {
                let p = v.position();
                for (a, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[a] = lo[a].min(c);
                    hi[a] = hi[a].max(c);
                }

                if profile && l == 0 {
                    let (y, z) = (p.y + pv.y, p.z + pv.z);
                    let band = bands.entry((z / 2.0).floor() as i32).or_insert((f32::MAX, f32::MIN, 0));
                    band.0 = band.0.min(y);
                    band.1 = band.1.max(y);
                    band.2 += 1;
                }
            }

            println!(
                "lod {l} type {:?} format {:?} verts {} pivot {} {} {} decoded bounds {lo:?} {hi:?}",
                mesh.material_type(),
                material.vertex_format(),
                mesh.vertices().len(),
                pv.x,
                pv.y,
                pv.z
            );
        }
    }

    for (band, (lo, hi, n)) in bands {
        println!("z {:6.1} .. {:6.1}: y {lo:6.1} .. {hi:6.1} ({n} vertices)", band as f32 * 2.0, band as f32 * 2.0 + 2.0);
    }
}
