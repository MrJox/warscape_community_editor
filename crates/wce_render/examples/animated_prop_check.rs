//! Exploration: an animated prop (`wce_render::animated_prop`) as the editor poses it: its clip's skeleton, the palette at a few times
//! (its size and largest entry), and per mesh of every LOD its bone indices and weights, its first vertices as the renderer writes them,
//! and its box at the bind pose and posed on the CPU (the two-bone weights as the game's shader takes them).
//!
//!   WCE_GAME_KEY=rome_2 cargo run --release -p wce_render --example animated_prop_check -- <game dir> <model.rigid_model_v2>

use std::io::Cursor;
use std::sync::Arc;

use rpfm_lib::files::rigidmodel::RigidModel;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::new(&a[0], GameProfile::from_env().clone());
    let vfs: Arc<Vfs> = Arc::new(Vfs::mount(&config).expect("vfs"));
    let files: Arc<dyn Files> = vfs;
    let read = |p: &str| files.read(p).ok().map(|b| b.to_vec());
    let model = &a[1];
    let clip = wce_render::animated_prop::clip_path(model).expect("a model path");
    let head = wce_formats::anim::Animation::decode(&read(&clip).expect("the clip"), 1).expect("decodes");
    println!("clip {clip}: skeleton {} ({} bones in the clip)", head.skeleton, head.bones.len());
    let prop = wce_render::animated_prop::AnimatedProp::load(&read, model).expect("loads");
    for t in [0.0f32, 0.5, 1.0, 2.0] {
        let inst = prop.pose(t, true);
        let big = inst.palette.iter().flatten().fold(0.0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { f32::INFINITY });
        println!("t {t}: palette {} matrices, largest entry {big}", inst.palette.len());
    }

    let bytes = read(model).expect("the model");
    let rm = RigidModel::decode(&mut Cursor::new(&bytes), &Some(DecodeableExtraData::default())).expect("decodes");
    for (l, lod) in rm.lods().iter().enumerate() {
        for (k, block) in lod.mesh_blocks().iter().enumerate() {
            let mesh = block.mesh();
            let mut top = 0u32;
            let mut sums = (f32::MAX, f32::MIN);
            for v in mesh.vertices() {
                let idx: Vec<u32> = v.bone_indices().iter().map(|&b| u32::from(b)).collect();
                let w: f32 = v.weights().iter().sum();
                top = top.max(idx.iter().copied().max().unwrap_or(0));
                sums = (sums.0.min(w), sums.1.max(w));
            }
            // Skinned on the CPU with the palette at t 0.5 (rows of 3 x 4), the two-bone weights as the game's shader takes them.
            let inst = prop.pose(0.5, true);
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            let (mut blo, mut bhi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in mesh.vertices() {
                let p = v.position();
                let p = [p.x, p.y, p.z];
                let two = *block.material().vertex_format() == rpfm_lib::files::rigidmodel::vertices::VertexFormat::Weighted;
                let w = wce_render::anim_pose::vertex_weights(two, (*v.weights()).into());
                let mut q = [0.0f32; 3];
                for (b, wk) in v.bone_indices().iter().zip(w) {
                    let Some(m) = inst.palette.get(usize::from(*b)) else { continue };
                    for r in 0..3 {
                        q[r] += wk * (m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3]);
                    }
                }
                for r in 0..3 {
                    (lo[r], hi[r]) = (lo[r].min(q[r]), hi[r].max(q[r]));
                    (blo[r], bhi[r]) = (blo[r].min(p[r]), bhi[r].max(p[r]));
                }
            }
            if k == 0 {
                for v in mesh.vertices().iter().take(3) {
                    let mut buf = vec![];
                    v.write(&mut buf, 6, *block.material().vertex_format(), *mesh.material_type()).expect("writes");
                    println!("    vertex: indices {:?} weights {:?} bytes {:?}", v.bone_indices(), v.weights(), buf);
                }
            }
            println!("    bind box {blo:.2?} .. {bhi:.2?}; posed {lo:.2?} .. {hi:.2?}");
            println!(
                "lod {l} mesh {k}: {:?} format {:?}, {} vertices, highest bone index {top}, weight sums {:.3} .. {:.3}",
                mesh.material_type(),
                block.material().vertex_format(),
                mesh.vertices().len(),
                sums.0,
                sums.1
            );
        }
    }
}
