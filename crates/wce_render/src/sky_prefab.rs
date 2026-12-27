//! Three Kingdoms' sky picture: an environment names a prefab (`environment_prefab`, `prefabs\3k_sky_blue_1.bmd`), a BMD 35 whose one
//! prop is the sky model (`skyboxes/3k_sky_blue_1.wsmodel`), and that model's material names the panorama the sky pass draws.

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};
use wce_formats::wsmodel::{WsModel, XmlMaterial};

/// The path of a prefab's sky panorama; `None` when a file of the chain is missing or names no next one.
pub fn panorama(read: &dyn Fn(&str) -> Option<Vec<u8>>, prefab: &str) -> Option<String> {
    let bytes = read(&prefab.replace('\\', "/").to_lowercase())?;
    let file = Bmd::decode(&mut std::io::Cursor::new(bytes), &None).ok()?;
    panorama_of(read, file.tree().as_ref()?)
}

/// [`panorama`] of a prefab's tree: the model of its first prop, that model's first material, the texture in `s_xml_diffuse`.
fn panorama_of(read: &dyn Fn(&str) -> Option<Vec<u8>>, prefab: &BmdNode) -> Option<String> {
    let list = prefab.child("PROP_LIST")?;
    let key = match list.child("PROPS")?.children().first()?.attribute("key_index") {
        Some(BmdValue::I32(i)) => usize::try_from(*i).ok()?,
        _ => 0,
    };
    let model = match list.child("KEYS")?.children().get(key)?.text() {
        Some(BmdValue::Str(path)) => path.replace('\\', "/").to_lowercase(),
        _ => return None,
    };
    let material = WsModel::parse(read(&model)?).ok()?.materials.into_iter().next()?;
    let textures = XmlMaterial::parse(read(&material.path)?).ok()?.textures;
    textures.into_iter().find(|(slot, _)| slot == "s_xml_diffuse").map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::{BmdNode, BmdValue};

    fn node(tag: &str, children: Vec<BmdNode>) -> BmdNode {
        let mut n = BmdNode::default();
        n.set_tag(tag.to_owned());
        n.set_children(children);
        n
    }

    #[test]
    fn the_panorama_is_found_from_the_prefab_through_its_model_and_material() {
        let key = |path: &str| {
            let mut n = node("KEY", vec![]);
            n.set_text(Some(BmdValue::Str(path.to_owned())));
            n
        };
        let mut prop = node("PROP", vec![]);
        prop.set_attributes(vec![("key_index".to_owned(), BmdValue::I32(1))]);
        let list = node("PROP_LIST", vec![node("KEYS", vec![key("other.wsmodel"), key(r"Skyboxes\S.wsmodel")]), node("PROPS", vec![prop])]);
        let prefab = node("WORLD_FRAGMENT", vec![list]);

        let texture = |slot: &str, path: &str| format!("<texture><slot version='2'>{slot}</slot><source>{path}</source></texture>");
        let wsmodel = "<model><geometry>skyboxes/dome.rigid_model_v2</geometry><materials>\
                       <material lod_index='0' part_index='0'>Materials/S.material</material></materials></model>";
        let material = format!(
            "<material><textures>{}{}</textures></material>",
            texture("s_xml_clouds", "c.dds"),
            texture("s_xml_diffuse", "Skyboxes/Tex/P.dds")
        );
        let files = |with_material: bool| {
            let (wsmodel, material) = (wsmodel.to_owned(), material.clone());
            move |path: &str| match path {
                "skyboxes/s.wsmodel" => Some(wsmodel.clone().into_bytes()),
                "materials/s.material" if with_material => Some(material.clone().into_bytes()),
                _ => None,
            }
        };
        assert_eq!(super::panorama_of(&files(true), &prefab).as_deref(), Some("skyboxes/tex/p.dds"));
        assert_eq!(super::panorama_of(&files(false), &prefab), None);
        assert_eq!(super::panorama_of(&files(true), &node("WORLD_FRAGMENT", vec![])), None);
    }
}
