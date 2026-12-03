//! Exploration: a rigid model's first mesh's first vertices as rpfm_lib decodes them (every field), its index count and material.
//!
//!   cargo run --release -p wce_render --example rmv_vertex0 -- <file.rigid_model_v2> [count]

use std::io::Cursor;

use rpfm_lib::files::rigidmodel::RigidModel;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).expect("readable");
    let n: usize = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(2);
    let model = RigidModel::decode(&mut Cursor::new(&bytes), &Some(DecodeableExtraData::default())).expect("decodes");
    let block = &model.lods()[0].mesh_blocks()[0];
    let (mesh, material) = (block.mesh(), block.material());
    println!(
        "material {:?} format {:?} vertices {} indices {} pivot {:?}",
        mesh.material_type(),
        material.vertex_format(),
        mesh.vertices().len(),
        mesh.indices().len(),
        material.v_pivot()
    );
    for v in mesh.vertices().iter().take(n) {
        println!("{v:?}");
    }
}
