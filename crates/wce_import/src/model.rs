//! A rigid model (RMV2, version 6) from the meshes of a CS2 (docs/re/bob_assets.md, "Meshes" and "Building models").
//!
//! Each material of a mesh is a mesh of the model. Vertices that are the same to four decimals are one, triangles without area are left
//! out, and the triangles are in an order that is cheap to draw. The vertices are stored from the middle of their source mesh (its
//! pivot), as half floats: near it they are precise.

use std::collections::{BTreeMap, HashMap};

use nalgebra::{Matrix3x4, Vector2, Vector3, Vector4};
use rpfm_lib::files::Encodeable;
use rpfm_lib::files::rigidmodel::materials::{Material as RmvMaterial, MaterialType, Texture};
use rpfm_lib::files::rigidmodel::vertices::Vertex;
use rpfm_lib::files::rigidmodel::{Lod, Mesh, MeshBlock, RigidModel, ShaderParams};
use wce_formats::cas2::{Cas2Material, Cas2Mesh};

use crate::geometry::{self, Bounds, Matrix, cross, dot, minus, unit};
use crate::material::{Material, material};
use crate::problem::Problem;
use crate::vertex_order;

/// Indices are 16 bits.
const MOST_VERTICES: usize = 65_535;

/// Room for a mesh's name in the file, with the zero that ends it.
const NAME: usize = 32;

/// The lighting every material of the kit has.
const LIGHTING: &[u8] = b"default_dry";

/// A mesh of the scene and how the model has it.
pub struct Part<'a> {
    pub mesh: &'a Cas2Mesh,
    pub name: &'a str,

    /// Where its vertices are moved.
    pub place: Matrix,

    /// The bone it moves with; -1: none.
    pub bone: i32,
}

/// What a model is made of: each level of detail, drawn up to a distance.
pub struct Model<'a> {
    pub skeleton: &'a str,
    pub lods: Vec<(f32, Vec<Part<'a>>)>,
}

struct Merged {
    position: [f32; 3],
    normal: [f32; 3],
    colour: [f32; 4],
    uvs: [[f32; 2]; 2],
    tangent: [f32; 3],
    binormal: [f32; 3],
}

/// To four decimals.
fn rounded(v: f32) -> i64 {
    (f64::from(v) * 1e4).round() as i64
}

/// The vertices of some triangles of a mesh, each once, and the triangles.
fn merge(part: &Part<'_>, faces: &[[u32; 3]]) -> (Vec<Merged>, Vec<[u32; 3]>) {
    let mesh = part.mesh;
    let mut known: HashMap<Vec<i64>, u32> = HashMap::new();
    let mut vertices: Vec<Merged> = vec![];
    let mut out = vec![];
    for face in faces {
        let face = face.map(|i| {
            let i = i as usize;
            let (position, normal) = (mesh.positions[i], mesh.normals[i]);
            let uvs = mesh.uvs.get(i).map(Vec::as_slice).unwrap_or_default();
            let key = position.iter().chain(&normal).chain(uvs.as_flattened()).map(|&v| rounded(v)).collect();
            *known.entry(key).or_insert_with(|| {
                vertices.push(Merged {
                    position: geometry::point(&part.place, position),
                    normal: geometry::direction(&part.place, normal),
                    colour: mesh.colours.get(i).copied().unwrap_or_default(),
                    uvs: [0, 1].map(|c| uvs.get(c).map_or([0.0; 2], |&[u, v, _]| [u, v])),
                    tangent: [0.0; 3],
                    binormal: [0.0; 3],
                });
                vertices.len() as u32 - 1
            })
        });
        let [a, b, c] = face.map(|v| vertices[v as usize].position);
        if cross(minus(b, a), minus(c, a)) != [0.0; 3] {
            out.push(face);
        }
    }

    (vertices, out)
}

/// The directions the texture's u and v grow in, at each vertex: the sum of its triangles'.
fn tangents(vertices: &mut [Merged], faces: &[[u32; 3]]) {
    for face in faces {
        let [a, b, c] = face.map(|v| &vertices[v as usize]);
        let (e1, e2) = (minus(b.position, a.position), minus(c.position, a.position));
        let d = |m: &Merged| [m.uvs[0][0] - a.uvs[0][0], m.uvs[0][1] - a.uvs[0][1]];
        let (d1, d2) = (d(b), d(c));
        let area = d1[0] * d2[1] - d2[0] * d1[1];
        if area.abs() <= 1e-12 {
            continue;
        }

        let tangent: [f32; 3] = std::array::from_fn(|i| (e1[i] * d2[1] - e2[i] * d1[1]) / area);
        let binormal: [f32; 3] = std::array::from_fn(|i| (e2[i] * d1[0] - e1[i] * d2[0]) / area);
        for &v in face {
            for i in 0..3 {
                vertices[v as usize].tangent[i] += tangent[i];
                vertices[v as usize].binormal[i] += binormal[i];
            }
        }
    }

    for v in vertices {
        (v.tangent, v.binormal) = (unit(v.tangent), unit(v.binormal));

        // Where the texture has no area, any two directions across the normal.
        if v.tangent == [0.0; 3] || v.binormal == [0.0; 3] {
            let across = if v.normal[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
            let along = dot(across, v.normal);
            v.tangent = unit(std::array::from_fn(|i| across[i] - along * v.normal[i]));
            v.binormal = cross(v.normal, v.tangent);
        }
    }
}

/// A direction as the game's vertices have it: z, y, x, each cut down to its byte (BOB doesn't round).
fn stored(d: [f32; 3]) -> Vector4<f32> {
    let [x, y, z] = d.map(|v| ((v.clamp(-1.0, 1.0) + 1.0) * 127.5).floor() / 127.5 - 1.0);
    Vector4::new(z, y, x, -1.0)
}

fn vertex(v: &Merged, pivot: [f32; 3]) -> Vertex {
    let [x, y, z] = minus(v.position, pivot);
    let mut out = Vertex::default();
    out.set_position(Vector4::new(x, y, z, 1.0));
    out.set_texture_coordinate(Vector2::new(v.uvs[0][0], v.uvs[0][1]));
    out.set_texture_coordinate2(Vector2::new(v.uvs[1][0], v.uvs[1][1]));
    out.set_normal(stored(v.normal));
    out.set_tangent(stored(v.tangent));
    out.set_bitangent(stored(v.binormal));
    let [r, g, b, a] = v.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8);
    out.set_uk_1(Vector4::new(b, g, r, a));
    out
}

fn vector(v: [f32; 3]) -> Vector3<f32> {
    Vector3::new(v[0], v[1], v[2])
}

/// What a mesh has before its material.
fn mesh_of(name: &str, kind: MaterialType, bounds: &Bounds) -> Mesh {
    let mut params = LIGHTING.to_vec();
    params.resize(32, 0);
    let mut shader = ShaderParams::default();
    shader.set_data(params);
    let mut mesh = Mesh::default();
    mesh.set_name(name.to_owned());
    mesh.set_material_type(kind);
    mesh.set_shader_params(shader);
    mesh.set_min_bb(vector(bounds.min));
    mesh.set_max_bb(vector(bounds.max));
    mesh
}

/// The box a decal is thrown in: the plane's own, as high as it is wide, open below.
fn decal(name: &str, texture: &str, bounds: &Bounds) -> MeshBlock {
    let (centre, [x, _, z]) = (bounds.centre(), bounds.size());
    let size = [x, x.max(z), z];
    let corner = |i: usize| {
        let sign = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]][i % 4];
        let y = if i < 4 { 0.5 } else { -0.5 };
        let mut v = Vertex::default();
        v.set_position(Vector4::new(
            centre[0] + sign[0] * size[0] / 2.0,
            centre[1] + y * size[1],
            centre[2] + sign[1] * size[2] / 2.0,
            1.0,
        ));
        v
    };
    let mut mesh = mesh_of(name, MaterialType::ProjectedDecalV3, bounds);
    mesh.set_vertices((0..8).map(corner).collect());
    mesh.set_indices(vec![0, 1, 2, 0, 2, 3, 2, 7, 3, 2, 6, 7, 3, 4, 0, 3, 7, 4, 0, 5, 1, 0, 4, 5, 1, 6, 2, 1, 5, 6]);
    let mut material = RmvMaterial::default();
    material.set_name(texture.to_owned());
    material.set_decal_center(vector(centre));
    material.set_decal_size(vector(size));
    material.set_decal_type(1);
    let mut block = MeshBlock::default();
    block.set_mesh(mesh);
    block.set_material(material);
    block
}

/// The name as the file has room for it.
fn cut(name: &str) -> String {
    name.chars().filter(char::is_ascii).take(NAME - 1).collect()
}

/// One mesh of the model: the triangles of a part that have one material.
fn block(part: &Part<'_>, faces: &[[u32; 3]], material: &Material, folder: &str, whole: &Bounds) -> Result<Option<MeshBlock>, Problem> {
    let name = cut(part.name);
    if material.kind == MaterialType::ProjectedDecalV3 {
        return Ok(Some(decal(&name, &material.decal, whole)));
    }

    let (mut vertices, faces) = merge(part, faces);
    if faces.is_empty() {
        return Ok(None);
    }

    tangents(&mut vertices, &faces);
    let (faces, order) = vertex_order::by_first_use(&vertex_order::triangles(&faces, vertices.len()), vertices.len());
    if order.len() > MOST_VERTICES {
        return Err(Problem::error(format!(
            "`{}` has {} vertices with one material, more than the game can draw at once ({MOST_VERTICES}). Split it in two, or give it \
             fewer triangles.",
            part.name,
            order.len()
        )));
    }

    let pivot = whole.centre();
    let bounds = whole;
    let mut mesh = mesh_of(&name, material.kind, bounds);
    mesh.set_vertices(order.iter().map(|&v| vertex(&vertices[v as usize], pivot)).collect());
    mesh.set_indices(faces.iter().flatten().map(|&v| v as u16).collect());

    let same = Matrix3x4::identity();
    let mut out = RmvMaterial::default();
    out.set_name(name);
    out.set_texture_directory(format!("{folder}/"));
    out.set_v_pivot(vector(pivot));
    out.set_matrix1(same);
    out.set_matrix2(same);
    out.set_matrix3(same);
    out.set_i_matrix_index(part.bone);
    out.set_i_parent_matrix_index(-1);
    out.set_sz_padding(vec![0; 124]);
    let texture = |(kind, path): &(_, String)| {
        let mut t = Texture::default();
        t.set_tex_type(*kind);
        t.set_path(path.clone());
        t
    };
    out.set_textures(material.textures.iter().map(texture).collect());
    out.set_params_f32(material.floats.clone());
    out.set_params_i32(material.ints.clone());
    out.set_params_vector4df32(material.vec4s.clone());
    let mut block = MeshBlock::default();
    block.set_mesh(mesh);
    block.set_material(out);
    Ok(Some(block))
}

/// The materials of a scene as its models store them, each made once however many models have it.
pub struct Materials<'a> {
    sources: &'a [Cas2Material],
    folder: &'a str,
    made: BTreeMap<i32, Material>,
}

impl<'a> Materials<'a> {
    /// `folder` is the game's, for their textures.
    pub fn new(sources: &'a [Cas2Material], folder: &'a str) -> Self {
        Self { sources, folder, made: BTreeMap::new() }
    }

    fn get(&mut self, index: i32, problems: &mut Vec<Problem>) -> Option<&Material> {
        let source = self.sources.get(usize::try_from(index).ok()?)?;
        Some(self.made.entry(index).or_insert_with(|| material(source, self.folder, problems)))
    }

    /// The files of the textures used so far.
    pub fn textures(&self) -> Vec<String> {
        let decals = self.made.values().filter(|m| !m.decal.is_empty()).map(|m| format!("{}_diffuse.dds", m.decal));
        let mut out: Vec<String> = self.made.values().flat_map(|m| &m.textures).map(|t| t.1.clone()).chain(decals).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The file of a model. None: something in it is wrong (`problems` says what), or there is nothing to draw.
pub fn file(model: &Model<'_>, materials: &mut Materials<'_>, problems: &mut Vec<Problem>) -> Option<Vec<u8>> {
    let mut lods = vec![];
    for (distance, parts) in &model.lods {
        let mut blocks = vec![];
        for part in parts {
            let mesh = part.mesh;
            let whole = Bounds::of(mesh.positions.iter().map(|&p| geometry::point(&part.place, p)));

            // The triangles by their material, in the order the materials come in.
            let mut groups: Vec<(i32, Vec<[u32; 3]>)> = vec![];
            let mut at = 0;
            for &(count, material) in &mesh.groups {
                let end = (at + count).min(mesh.faces.len());
                match groups.iter_mut().find(|g| g.0 == material) {
                    Some(g) => g.1.extend(&mesh.faces[at..end]),
                    None => groups.push((material, mesh.faces[at..end].to_vec())),
                }

                at = end;
            }

            for (index, faces) in groups.iter().filter(|g| !g.1.is_empty()) {
                let folder = materials.folder;
                let Some(material) = materials.get(*index, problems) else {
                    problems.push(Problem::error(format!("`{}` has triangles without a material. Give them one.", part.name)));
                    continue;
                };
                match block(part, faces, material, folder, &whole) {
                    Ok(b) => blocks.extend(b),
                    Err(e) => problems.push(e),
                }
            }
        }

        let mut lod = Lod::default();
        lod.set_visibility_distance(*distance);
        lod.set_mesh_blocks(blocks);
        lods.push(lod);
    }

    if lods.iter().all(|l| l.mesh_blocks().is_empty()) {
        return None;
    }

    let mut out = RigidModel::default();
    out.set_version(6);
    out.set_skeleton_id(model.skeleton.to_owned());
    out.set_lods(lods);
    let mut bytes = vec![];
    match out.encode(&mut bytes, &None) {
        Ok(()) => Some(bytes),
        Err(e) => {
            problems.push(Problem::error(format!("a model can't be written: {e}")));
            None
        }
    }
}
