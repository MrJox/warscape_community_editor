//! Three Kingdoms' sky: an environment names a prefab (`environment_prefab`, `prefabs\3k_sky_blue_1.bmd`), a BMD 35 whose one prop is
//! the sky model (`skyboxes/3k_sky_blue_1.wsmodel`: `skyboxes/skydome_base.rigid_model_v2` with a `rigid_skydome_01` material) at the
//! origin, scaled 900. `renderer/sky_3k.rs` draws it.

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};
use wce_formats::wsmodel::WsModel;

/// The sky a prefab places: its rigid model, the `.xml.material` it is drawn with and the scale of its transform.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyModel {
    pub geometry: String,
    pub material: String,
    pub scale: f32,
}

/// The sky model of a prefab; `None` when a file of the chain is missing or names no next one.
pub fn sky_model(read: &dyn Fn(&str) -> Option<Vec<u8>>, prefab: &str) -> Option<SkyModel> {
    let bytes = read(&prefab.replace('\\', "/").to_lowercase())?;
    let file = Bmd::decode(&mut std::io::Cursor::new(bytes), &None).ok()?;
    sky_model_of(read, file.tree().as_ref()?)
}

/// [`sky_model`] of a prefab's tree: the model of its first prop with that model's first material.
fn sky_model_of(read: &dyn Fn(&str) -> Option<Vec<u8>>, prefab: &BmdNode) -> Option<SkyModel> {
    let list = prefab.child("PROP_LIST")?;
    let prop = list.child("PROPS")?.children().first()?;
    let key = match prop.attribute("key_index") {
        Some(BmdValue::I32(i)) => usize::try_from(*i).ok()?,
        _ => 0,
    };
    let path = match list.child("KEYS")?.children().get(key)?.text() {
        Some(BmdValue::Str(path)) => path.replace('\\', "/").to_lowercase(),
        _ => return None,
    };
    let scale = prop.child("transform").and_then(|t| t.attribute("m00")).and_then(BmdValue::as_f32).unwrap_or(1.0);
    let model = WsModel::parse(read(&path)?).ok()?;
    Some(SkyModel { geometry: model.geometry, material: model.materials.into_iter().next()?.path, scale })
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
    fn the_sky_model_is_found_from_the_prefab_with_its_material_and_scale() {
        let key = |path: &str| {
            let mut n = node("KEY", vec![]);
            n.set_text(Some(BmdValue::Str(path.to_owned())));
            n
        };
        let mut transform = node("transform", vec![]);
        transform.set_attributes(vec![("m00".to_owned(), BmdValue::F32(900.0))]);
        let mut prop = node("PROP", vec![transform]);
        prop.set_attributes(vec![("key_index".to_owned(), BmdValue::I32(1))]);
        let list = node("PROP_LIST", vec![node("KEYS", vec![key("other.wsmodel"), key(r"Skyboxes\S.wsmodel")]), node("PROPS", vec![prop])]);
        let prefab = node("WORLD_FRAGMENT", vec![list]);

        let wsmodel = r"<model><geometry>Skyboxes\Dome.rigid_model_v2</geometry><materials>
            <material lod_index='0' part_index='0'>Materials/S.xml.material</material>
            <material lod_index='1' part_index='0'>other.xml.material</material></materials></model>";
        let read = |path: &str| (path == "skyboxes/s.wsmodel").then(|| wsmodel.as_bytes().to_vec());
        let sky = super::SkyModel {
            geometry: "skyboxes/dome.rigid_model_v2".to_owned(),
            material: "materials/s.xml.material".to_owned(),
            scale: 900.0,
        };
        assert_eq!(super::sky_model_of(&read, &prefab), Some(sky));
        assert_eq!(super::sky_model_of(&|_| None, &prefab), None);
        assert_eq!(super::sky_model_of(&read, &node("WORLD_FRAGMENT", vec![])), None);
    }
}
