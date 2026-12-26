//! A rigid model (RMV2, version 6) from the meshes of a CS2 (docs/re/bob_assets.md, "Meshes" and "Building models").
//!
//! Each material of a mesh is a mesh of the model. Vertices that are the same to four decimals are one, triangles without area are left
//! out, and the triangles are in an order that is cheap to draw. The vertices are stored from the middle of their source mesh (its
//! pivot), as half floats: near it they are precise.

use std::collections::{BTreeMap, HashMap};

use nalgebra::{Matrix3x4, Vector2, Vector3, Vector4};
use rpfm_lib::files::Encodeable;
use rpfm_lib::files::rigidmodel::materials::{AttachmentPointEntry, Material as RmvMaterial, MaterialType, Texture};
use rpfm_lib::files::rigidmodel::vertices::{Vertex, VertexFormat};
use rpfm_lib::files::rigidmodel::{Lod, Mesh, MeshBlock, RigidModel, ShaderParams};
use wce_formats::cas2::{Cas2Material, Cas2Mesh, Cas2Skin};

use crate::geometry::{self, Bounds, Matrix, cross, dot, minus, unit};
use crate::material::{Family, Material, material};
use crate::problem::Problem;
use crate::vertex_order;
use crate::wanted::Stored;

/// Indices are 16 bits.
const MOST_VERTICES: usize = 65_535;

/// Room for a mesh's name in the file, with the zero that ends it.
const NAME: usize = 32;

/// The lighting every material of the kit has.
const LIGHTING: &[u8] = b"default_dry";

/// How far each level of detail is drawn, by its number.
pub const DISTANCES: [f32; 5] = [100.0, 200.0, 400.0, 500.0, 1000.0];

/// The distance of a level of detail by its number, from 1 on.
pub fn distance(distances: &[f32], number: u32) -> f32 {
    let at = (number.max(1) as usize - 1).min(distances.len().max(1) - 1);
    distances.get(at).copied().unwrap_or(DISTANCES[0])
}

/// The bones a mesh's vertices move with.
#[derive(Clone, Copy)]
pub struct Skin<'a> {
    pub vertices: &'a [Cas2Skin],

    /// The skeleton's bone for each node of the scene.
    pub bones: &'a [Option<u8>],

    /// The most bones a vertex may have: 2 or 4.
    pub most: usize,
}

/// A mesh of the scene and how the model has it.
pub struct Part<'a> {
    pub mesh: &'a Cas2Mesh,
    pub name: &'a str,

    /// Where its vertices are moved.
    pub place: Matrix,

    /// The bone it moves with; -1: none.
    pub bone: i32,

    /// None: it is rigid, and stored from its middle.
    pub skin: Option<Skin<'a>>,
}

/// A place on a model that others are put on: a crest on a helmet, a weapon in a hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub name: String,

    /// The bone it moves with; -1: none.
    pub bone: i32,

    /// Its transform from the bone's, or the model's.
    pub place: Matrix,
}

/// What a model is made of: each level of detail, drawn up to a distance.
pub struct Model<'a> {
    pub skeleton: &'a str,
    pub lods: Vec<(f32, Vec<Part<'a>>)>,
    pub points: Vec<Point>,
}

struct Merged {
    position: [f32; 3],
    normal: [f32; 3],
    colour: [f32; 4],
    uvs: [[f32; 2]; 2],
    tangent: [f32; 3],
    binormal: [f32; 3],
    bones: Bones,
}

/// The bones of a vertex and their shares, in 255ths.
type Bones = ([u8; 4], [u8; 4]);

/// To four decimals.
fn rounded(v: f32) -> i64 {
    (f64::from(v) * 1e4).round() as i64
}

impl Skin<'_> {
    /// The strongest bones of a vertex. Where some are left out, the others take over their share: BOB leaves it to the weakest one kept
    /// when there are two.
    fn of(&self, vertex: usize) -> Bones {
        let mut all: Vec<(u8, f32)> = vec![];
        for &(node, weight) in self.vertices.get(vertex).map(|v| v.bones.as_slice()).unwrap_or_default() {
            let Some(bone) = self.bones.get(node as usize).copied().flatten().filter(|_| weight > 0.0) else { continue };
            match all.iter_mut().find(|b| b.0 == bone) {
                Some(b) => b.1 += weight,
                None => all.push((bone, weight)),
            }
        }

        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        all.truncate(self.most);
        let whole: f32 = all.iter().map(|b| b.1).sum();
        let first = all.first().map_or(0, |b| b.0);
        let mut out = ([first; 4], [0; 4]);
        for (i, (bone, weight)) in all.iter().enumerate() {
            out.0[i] = *bone;

            // Cut down as BOB does. Of two, the game works out the second.
            if i == 0 || self.most > 2 {
                out.1[i] = (weight / whole * 255.0 + 1e-3) as u8;
            }
        }

        out
    }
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
            let bones = part.skin.map(|s| s.of(i)).unwrap_or_default();

            // Skinned ones have one set of texture coordinates.
            let uvs = if part.skin.is_some() { &uvs[..uvs.len().min(1)] } else { uvs };
            let numbers = position.iter().chain(&normal).chain(uvs.as_flattened()).map(|&v| rounded(v));
            let key = numbers.chain(bones.0.into_iter().chain(bones.1).map(i64::from)).collect();
            *known.entry(key).or_insert_with(|| {
                vertices.push(Merged {
                    position: geometry::point(&part.place, position),
                    normal: geometry::direction(&part.place, normal),
                    colour: mesh.colours.get(i).copied().unwrap_or_default(),
                    uvs: [0, 1].map(|c| uvs.get(c).map_or([0.0; 2], |&[u, v, _]| [u, v])),
                    tangent: [0.0; 3],
                    binormal: [0.0; 3],
                    bones,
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

/// A direction as the game's vertices have it: z, y, x, each cut down to its byte; of a mesh with bones x, y, z, rounded (as BOB does).
fn stored(d: [f32; 3], skinned: bool) -> Vector4<f32> {
    let byte = |v: f32| (v.clamp(-1.0, 1.0) + 1.0) * 127.5;
    let [x, y, z] = d.map(|v| if skinned { byte(v).round() } else { byte(v).floor() } / 127.5 - 1.0);
    if skinned { Vector4::new(x, y, z, -1.0) } else { Vector4::new(z, y, x, -1.0) }
}

fn vertex(v: &Merged, pivot: [f32; 3], skinned: bool) -> Vertex {
    let [x, y, z] = minus(v.position, pivot);
    let mut out = Vertex::default();
    out.set_position(Vector4::new(x, y, z, 1.0));
    out.set_texture_coordinate(Vector2::new(v.uvs[0][0], v.uvs[0][1]));
    out.set_texture_coordinate2(Vector2::new(v.uvs[1][0], v.uvs[1][1]));
    out.set_normal(stored(v.normal, skinned));

    // With bones, the direction v grows in comes first.
    let (first, second) = if skinned { (v.binormal, v.tangent) } else { (v.tangent, v.binormal) };
    out.set_tangent(stored(first, skinned));
    out.set_bitangent(stored(second, skinned));
    let [r, g, b, a] = v.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8);
    out.set_uk_1(Vector4::new(b, g, r, a));
    out.set_bone_indices(v.bones.0.into());
    out.set_weights(v.bones.1.map(|w| f32::from(w) / 255.0).into());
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

fn attachment(point: &Point) -> AttachmentPointEntry {
    let mut out = AttachmentPointEntry::default();
    out.set_name(cut(&point.name));
    out.set_matrix(Matrix3x4::from_fn(|r, c| point.place[c][r] as f32));
    out.set_bone_id(point.bone as u32);
    out
}

/// The name as the file has room for it.
fn cut(name: &str) -> String {
    name.chars().filter(char::is_ascii).take(NAME - 1).collect()
}

/// One mesh of the model: the triangles of a part that have one material.
fn block(
    part: &Part<'_>,
    faces: &[[u32; 3]],
    material: &Material,
    folder: &str,
    whole: &Bounds,
    points: &[Point],
) -> Result<Option<MeshBlock>, Problem> {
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

    let skinned = part.skin.is_some();
    let pivot = if skinned { [0.0; 3] } else { whole.centre() };
    let mut mesh = mesh_of(&name, material.kind, whole);
    mesh.set_vertices(order.iter().map(|&v| vertex(&vertices[v as usize], pivot, skinned)).collect());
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
    out.set_vertex_format(match part.skin {
        None => VertexFormat::Static,
        Some(s) if s.most > 2 => VertexFormat::Cinematic,
        Some(_) => VertexFormat::Weighted,
    });
    out.set_attachment_points(points.iter().map(attachment).collect());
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
    family: Family,
    made: BTreeMap<i32, Material>,
}

impl<'a> Materials<'a> {
    /// `folder` is the game's, for their textures.
    pub fn new(sources: &'a [Cas2Material], folder: &'a str, family: Family) -> Self {
        Self { sources, folder, family, made: BTreeMap::new() }
    }

    fn get(&mut self, index: i32, problems: &mut Vec<Problem>) -> Option<&Material> {
        let source = self.sources.get(usize::try_from(index).ok()?)?;
        Some(self.made.entry(index).or_insert_with(|| material(source, self.folder, self.family, problems)))
    }

    /// The textures used so far, each once, by their names.
    pub fn textures(&self) -> Vec<Stored> {
        let mut out: Vec<Stored> = self.made.values().flat_map(|m| m.stored.iter().cloned()).collect();
        out.sort_by(|a, b| a.game.cmp(&b.game));
        out.dedup_by(|a, b| a.game == b.game);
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
                if material.ignored {
                    continue;
                }

                match block(part, faces, material, folder, &whole, &model.points) {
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
