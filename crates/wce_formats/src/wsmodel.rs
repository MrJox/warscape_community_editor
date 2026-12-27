//! Three Kingdoms' model files that are XML: a `.wsmodel` (a rigid model and the materials its meshes are drawn with) and the
//! `.xml.material` files it names (a shader's textures and parameters), with the shader's node graph, which has the defaults of both.
//! Paths come out as the packs have them: `/`, lower case.

use crate::xml_doc::{XmlDoc, decode_entities};

/// A `.wsmodel`: the rigid model of its `<geometry>` and its `<materials>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WsModel {
    pub geometry: String,
    pub materials: Vec<WsMaterial>,
}

/// A `<material part_index lod_index>`: the `.xml.material` file that takes the place of the material of the rigid model's mesh `part`
/// of LOD `lod`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WsMaterial {
    pub part: usize,
    pub lod: usize,
    pub path: String,
}

/// An `.xml.material`'s shader, textures and parameters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XmlMaterial {
    /// The shader's name: `rigid_rgb_mask` for `shaders/rigid_rgb_mask.xml.shader`. Empty for none.
    pub shader: String,

    /// (slot, path), as `s_xml_base_colour`.
    pub textures: Vec<(String, String)>,

    /// (slot, key): the textures given by a key of the asset variation database (`<asset>`), which has a file for each climate.
    pub assets: Vec<(String, String)>,

    /// (name, type, values); a `bool` is 1 or 0.
    pub params: Vec<(String, String, Vec<f32>)>,
}

impl WsModel {
    /// Whether a model file's bytes are a `.wsmodel`'s, not a rigid model's.
    pub fn is(bytes: &[u8]) -> bool {
        bytes.starts_with(b"<")
    }

    /// # Errors
    ///
    /// Returns what is wrong with the file: not XML, or no `<geometry>`.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let doc = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
        let geometry = named(&doc, "geometry").next().map(|e| path(&doc, e)).filter(|p| !p.is_empty());
        let index = |e: usize, name: &str| doc.get(e, name)?.trim().parse().ok();
        let materials = named(&doc, "material")
            .filter_map(|e| Some(WsMaterial { part: index(e, "part_index")?, lod: index(e, "lod_index")?, path: path(&doc, e) }))
            .collect();
        Ok(Self { geometry: geometry.ok_or("no <geometry>")?, materials })
    }
}

impl XmlMaterial {
    /// # Errors
    ///
    /// Returns what is wrong with a file that is not XML.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let doc = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
        let child = |e: usize, name: &str| doc.elements()[e].children.iter().copied().find(|&c| doc.elements()[c].name == name);
        let shader = named(&doc, "shader").next().map(|e| path(&doc, e)).unwrap_or_default();
        let shader = shader.rsplit('/').next().unwrap_or_default().trim_end_matches(".xml.shader").to_owned();
        let textures =
            named(&doc, "texture").filter_map(|e| Some((text(&doc, child(e, "slot")?), path(&doc, child(e, "source")?)))).collect();
        let assets = named(&doc, "texture").filter_map(|e| Some((text(&doc, child(e, "slot")?), text(&doc, child(e, "asset")?)))).collect();
        let params = named(&doc, "param")
            .filter_map(|e| {
                let kind = text(&doc, child(e, "type")?);
                let value = text(&doc, child(e, "value")?);
                let values = values(&kind, &value, ",");
                Some((text(&doc, child(e, "name")?), kind, values))
            })
            .collect();
        Ok(Self { shader, textures, assets, params })
    }

    /// The defaults of a shader's textures and parameters: the named constants of its node graph (`shaders/<shader>.xml`), under the
    /// names a material gives them.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with a file that is not XML.
    pub fn parse_graph(bytes: Vec<u8>) -> Result<Self, String> {
        let doc = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
        let child = |e: usize, name: &str| doc.elements()[e].children.iter().copied().find(|&c| doc.elements()[c].name == name);
        let mut out = Self::default();
        for e in named(&doc, "Node") {
            let of = |name: &str| child(e, name).map(|c| text(&doc, c)).unwrap_or_default();
            let (kind, name) = (of("TypeName"), of("CustomName"));
            // `MODEL_VIEWER::SHADER_GRAPH::...::NODE_CONSTANT_FLOAT2`
            let Some((_, kind)) = kind.rsplit_once("NODE_CONSTANT_").filter(|_| !name.is_empty()) else { continue };
            match kind {
                "TEXTURE" => out.textures.push((format!("s_xml_{name}"), of("Value").replace('\\', "/").to_lowercase())),
                "TEXTURE_ASSET_DB" => out.assets.push((format!("s_xml_{name}"), of("Value"))),
                _ => {
                    let kind = kind.to_lowercase();
                    let values = values(&kind, &of("Value"), ";;");
                    out.params.push((name, kind, values));
                }
            }
        }

        Ok(out)
    }

    /// The material with what it leaves out taken from its shader's defaults ([`Self::parse_graph`]).
    #[must_use]
    pub fn or_defaults(mut self, defaults: &Self) -> Self {
        let has = |m: &Self, slot: &str| m.textures.iter().chain(&m.assets).any(|(s, _)| s == slot);
        let given = self.clone();
        self.textures.extend(defaults.textures.iter().filter(|(s, _)| !has(&given, s)).cloned());
        self.assets.extend(defaults.assets.iter().filter(|(s, _)| !has(&given, s)).cloned());
        self.params.extend(defaults.params.iter().filter(|(n, ..)| !given.params.iter().any(|(g, ..)| g == n)).cloned());
        self
    }
}

/// A parameter's numbers: a `bool` is 1 or 0.
fn values(kind: &str, value: &str, separator: &str) -> Vec<f32> {
    if kind == "bool" {
        return vec![if value.eq_ignore_ascii_case("true") { 1.0 } else { 0.0 }];
    }

    value.split(separator).filter_map(|v| v.trim().parse().ok()).collect()
}

/// The elements of a name, in the file's order.
fn named<'a>(doc: &'a XmlDoc, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    doc.elements().iter().enumerate().filter(move |(_, e)| e.name == name).map(|(i, _)| i)
}

/// An element's text; empty for one that has elements in it.
fn text(doc: &XmlDoc, element: usize) -> String {
    let raw = doc.inner_text(element).unwrap_or_default();
    String::from_utf8_lossy(&decode_entities(&raw)).trim().to_owned()
}

fn path(doc: &XmlDoc, element: usize) -> String {
    text(doc, element).replace('\\', "/").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wsmodel_names_its_geometry_and_materials() {
        let xml = r#"<model version="1">
  <geometry> RigidModels\campaign\wall_3.rigid_model_v2 </geometry>
  <materials>
    <material part_index="1" lod_index="0">RigidModels/campaign/M.xml.material</material>
    <material lod_index="2" part_index="0">a&amp;b.xml.material</material>
    <material lod_index="2">no_part.xml.material</material>
  </materials>
</model>"#;
        assert!(WsModel::is(xml.as_bytes()) && !WsModel::is(b"RMV2"));
        let model = WsModel::parse(xml.as_bytes().to_vec()).unwrap();
        assert_eq!(model.geometry, "rigidmodels/campaign/wall_3.rigid_model_v2");
        let materials: Vec<_> = model.materials.iter().map(|m| (m.part, m.lod, m.path.as_str())).collect();
        assert_eq!(materials, [(1, 0, "rigidmodels/campaign/m.xml.material"), (0, 2, "a&b.xml.material")]);
        assert_eq!(WsModel::parse(b"<model><materials/></model>".to_vec()), Err("no <geometry>".to_owned()));
        assert!(WsModel::parse(b"<model><geometry>".to_vec()).is_err());
    }

    #[test]
    fn a_material_gives_its_textures_and_parameters() {
        let m = XmlMaterial::parse(
            br"<material><name>m</name><textures><texture><slot version='2'>s_xml_far_normal_1</slot>
            <source>Sea\wave_01_normal.dds</source></texture><texture><slot version='2'>s_xml_empty</slot><source/></texture>
            <texture><slot version='2'>s_xml_none</slot></texture></textures>
            <params><param><name>is_river</name><type>bool</type><value>True</value></param>
            <param><name>direction_1</name><type>float2</type><value>0.2, 0</value></param></params></material>"
                .to_vec(),
        )
        .unwrap();
        let slot = |s: &str, p: &str| (s.to_owned(), p.to_owned());
        assert_eq!(m.textures, [slot("s_xml_far_normal_1", "sea/wave_01_normal.dds"), slot("s_xml_empty", "")]);
        assert_eq!(m.params[0], ("is_river".to_owned(), "bool".to_owned(), vec![1.0]));
        assert_eq!(m.params[1], ("direction_1".to_owned(), "float2".to_owned(), vec![0.2, 0.0]));
        assert_eq!(XmlMaterial::parse(b"<material/>".to_vec()), Ok(XmlMaterial::default()));
    }

    #[test]
    fn a_material_takes_what_it_leaves_out_from_its_shaders_graph() {
        let m = XmlMaterial::parse(
            br"<material><shader>Shaders\rigid_rgb_mask_assetdb.xml.shader</shader><textures><texture><slot version='2'>s_xml_mask</slot>
            <source>a/mask.dds</source></texture><texture><slot version='2'>s_xml_tiling_normal_1</slot><asset>glb_rock_normal_1</asset>
            </texture></textures><params><param><name>tiling_scale</name><type>float</type><value>4</value></param></params></material>"
                .to_vec(),
        )
        .unwrap();
        let node = |kind: &str, name: &str, value: &str| {
            format!(
                "<Node><TypeName>MODEL_VIEWER::SHADER_GRAPH::NODE_{kind}</TypeName><CustomName>{name}</CustomName><Value>{value}</Value></Node>"
            )
        };
        let nodes = [
            node("CONSTANT_TEXTURE", "mask", "commontextures/default_white.dds"),
            node("CONSTANT_TEXTURE", "occlusion_map", r"CommonTextures\default_white.dds"),
            node("CONSTANT_TEXTURE_ASSET_DB", "tiling_normal_1", "medium_detail_map_normal"),
            node("CONSTANT_TEXTURE_ASSET_DB", "tiling_normal_2", "medium_detail_map_normal"),
            node("CONSTANT_FLOAT", "tiling_scale", "1"),
            node("CONSTANT_FLOAT2", "speed", "0.5;;-2"),
            node("CONSTANT_BOOL", "is_river", "true"),
            node("CONSTANT_FLOAT", "", "3"),
            node("OPERATOR_MULTIPLY", "product", ""),
        ];
        let graph = format!("<NodeGraph><Nodes>{}</Nodes></NodeGraph>", nodes.concat());
        let m = m.or_defaults(&XmlMaterial::parse_graph(graph.into_bytes()).unwrap());
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(m.shader, "rigid_rgb_mask_assetdb");
        assert_eq!(m.textures, [pair("s_xml_mask", "a/mask.dds"), pair("s_xml_occlusion_map", "commontextures/default_white.dds")]);
        assert_eq!(
            m.assets,
            [pair("s_xml_tiling_normal_1", "glb_rock_normal_1"), pair("s_xml_tiling_normal_2", "medium_detail_map_normal")]
        );
        let param = |name: &str, kind: &str, values: &[f32]| (name.to_owned(), kind.to_owned(), values.to_vec());
        assert_eq!(
            m.params,
            [param("tiling_scale", "float", &[4.0]), param("speed", "float2", &[0.5, -2.0]), param("is_river", "bool", &[1.0])]
        );
    }
}
