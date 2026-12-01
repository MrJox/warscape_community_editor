//! The wardrobe: per slot name, every part the game's definitions put in a slot of that name (a model, or a definition a slot references),
//! with how many of their slots hold it and the kind of thing it is, so a slot's parts can be tried on from what the whole game wears.
//!
//! Learnt from the same read of every definition as [`crate::slot_kinds`]. A part is its file: the first alternative found with it is the
//! one worn when it is tried on and written when it is kept (its tints, decals and own slots with it), as that definition has it. A mesh
//! without a model (a group of slots) is not a part.
//!
//! The kind comes from the part's file name and folder (the slot names don't tell: 1212AD's horses keep their bodies in `top_crests`).
//! Words in the names, not any one mod's conventions: unknown names are `Other`.

use std::collections::HashMap;

use wce_formats::variant_mesh::{Alternative, VariantMesh, VariantMeshFile};
use wce_vfs::normalize;

/// What a part is, by its file's name and folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Helmet,
    NeckFace,
    Head,
    Body,
    Coat,
    Shoulders,
    Arms,
    Belt,
    Legs,
    Boots,
    Cloak,
    Quiver,
    Weapon,
    Shield,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 15] = [
        Kind::Helmet,
        Kind::NeckFace,
        Kind::Head,
        Kind::Body,
        Kind::Coat,
        Kind::Shoulders,
        Kind::Arms,
        Kind::Belt,
        Kind::Legs,
        Kind::Boots,
        Kind::Cloak,
        Kind::Quiver,
        Kind::Weapon,
        Kind::Shield,
        Kind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Helmet => "Helmets",
            Kind::NeckFace => "Neck & face",
            Kind::Head => "Heads & hair",
            Kind::Body => "Body armour",
            Kind::Coat => "Clothes",
            Kind::Shoulders => "Shoulders",
            Kind::Arms => "Arms & hands",
            Kind::Belt => "Belts",
            Kind::Legs => "Legs",
            Kind::Boots => "Boots",
            Kind::Cloak => "Cloaks",
            Kind::Quiver => "Quivers & cases",
            Kind::Weapon => "Weapons",
            Kind::Shield => "Shields",
            Kind::Other => "Other",
        }
    }
}

/// Whether `name` has one of `words` in it.
fn has(name: &str, words: &[&str]) -> bool {
    words.iter().any(|w| name.contains(w))
}

/// The kind of a part, by its path: the folders say weapons, shields and heads; the file name the rest.
pub fn kind_of(path: &str) -> Kind {
    let p = normalize(path);
    let (folder, file) = p.rsplit_once('/').unwrap_or(("", p.as_str()));
    let folders: Vec<&str> = folder.split('/').collect();
    let in_folder = |words: &[&str]| folders.iter().any(|f| words.contains(f));
    let name = file.rsplit_once('.').map_or(file, |(n, _)| n);
    if in_folder(&["shields", "shield"]) || has(name, &["shield", "pavise", "buckler"]) {
        return Kind::Shield;
    }

    if has(name, &["quiver", "bow_case", "bowcase", "kolchan", "saadak", "goryt"]) {
        return Kind::Quiver;
    }

    if in_folder(&["weapons", "weapon", "_weapons"])
        || has(
            name,
            &["sword", "spear", "axe", "mace", "lance", "javelin", "dagger", "bow", "arrow", "club", "pike", "flail", "hammer", "sling"],
        )
    {
        return Kind::Weapon;
    }

    if in_folder(&["skin", "heads", "head", "hair", "beards"]) || has(name, &["beard", "hair", "moustache", "_head", "head_", "face_"]) {
        return Kind::Head;
    }

    if has(name, &["belt", "sash", "buckle", "girdle"]) {
        Kind::Belt
    } else if has(name, &["boot", "shoe", "sandal"]) {
        Kind::Boots
    } else if has(name, &["shoulder", "pauldron", "spaulder"]) {
        Kind::Shoulders
    } else if has(name, &["aventail", "ventail", "coif", "mask", "neck", "camail", "veil", "hood", "gorget", "throat", "visor"]) {
        Kind::NeckFace
    } else if in_folder(&["helmets", "helmet"])
        || has(name, &["helm", "_hat", "hat_", "_cap_", "cap_", "turban", "plume", "crest"])
        || name.ends_with("_cap")
    {
        Kind::Helmet
    } else if has(name, &["cloak", "cape", "mantle", "pelt", "fur_"]) {
        Kind::Cloak
    } else if has(name, &["torso", "lamellar", "laminar", "mail", "hauberk", "cuirass", "brigandine", "scale", "plate", "armour", "armor"])
        && !has(name, &["legs", "trouser", "greave"])
    {
        Kind::Body
    } else if has(name, &["trouser", "legs", "leg_", "greave", "chausse", "gaiter", "thigh", "knee", "shin", "skirt"]) {
        Kind::Legs
    } else if has(name, &["vambrace", "bracer", "glove", "gauntlet", "mitten", "hand", "forearm", "arm_", "arms"]) {
        Kind::Arms
    } else if has(name, &["tunic", "kaftan", "caftan", "robe", "coat", "cloth", "shirt", "gambeson", "padded", "dress", "jacket", "deel"]) {
        Kind::Coat
    } else {
        Kind::Other
    }
}

/// One part a slot name holds somewhere in the game.
#[derive(Clone, Debug)]
pub struct Part {
    /// The model or definition, normalized.
    pub file: String,

    /// The alternative as the first definition found with it has it: what is worn when it is tried on.
    pub alternative: Alternative,

    /// That alternative's element as its definition's text: what keeping it writes.
    pub raw: String,

    /// How many slots of the name hold it, over every definition.
    pub count: usize,
    pub kind: Kind,
}

/// Every slot name's parts, most worn first once [`Wardrobe::finish`]ed.
#[derive(Clone, Debug, Default)]
pub struct Wardrobe {
    slots: HashMap<String, Vec<Part>>,
    index: HashMap<(String, String), usize>,
}

impl Wardrobe {
    /// Adds a definition's parts.
    pub fn add(&mut self, file: &VariantMeshFile) {
        self.mesh(file, &file.root);
    }

    fn mesh(&mut self, file: &VariantMeshFile, mesh: &VariantMesh) {
        for slot in &mesh.slots {
            let name = slot.name.to_lowercase();
            for a in &slot.alternatives {
                let (element, path) = match a {
                    Alternative::Mesh(m) => (m.element, m.model.as_deref().map(str::trim).filter(|m| !m.is_empty())),
                    Alternative::Reference { element, definition } => (*element, Some(definition.trim()).filter(|d| !d.is_empty())),
                };

                if let Some(path) = path {
                    let key = (name.clone(), normalize(path));
                    if let Some(&k) = self.index.get(&key) {
                        if let Some(part) = self.slots.get_mut(&name).and_then(|parts| parts.get_mut(k)) {
                            part.count += 1;
                        }
                    } else if let Some(e) = file.doc.elements().get(element) {
                        let raw = String::from_utf8_lossy(&file.doc.text_of_range(e.start_off, e.end_off)).into_owned();
                        let parts = self.slots.entry(name.clone()).or_default();
                        self.index.insert(key.clone(), parts.len());
                        parts.push(Part { kind: kind_of(&key.1), file: key.1, alternative: a.clone(), raw, count: 1 });
                    }
                }

                if let Alternative::Mesh(m) = a {
                    self.mesh(file, m);
                }
            }
        }
    }

    /// Sorts every slot name's parts, most worn first, then by name. The index goes: nothing more is added.
    pub fn finish(&mut self) {
        for parts in self.slots.values_mut() {
            parts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.file.cmp(&b.file)));
        }

        self.index = HashMap::new();
    }

    /// The parts slots named so hold (any case), most worn first.
    pub fn parts(&self, slot: &str) -> &[Part] {
        self.slots.get(&slot.to_lowercase()).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use wce_formats::variant_mesh::{Alternative, VariantMeshFile};

    use super::{Kind, Wardrobe, kind_of};

    fn parse(text: &str) -> VariantMeshFile {
        VariantMeshFile::parse(text.as_bytes().to_vec()).expect("parses")
    }

    #[test]
    fn kinds_from_names_and_folders() {
        for (path, kind) in [
            ("VariantMeshes/_VariantModels/man/helmets/att_ger_helmet_01.rigid_model_v2", Kind::Helmet),
            ("variantmeshes/_variantmodels/man/armour/sal_ltd_new_lamellar_2.rigid_model_v2", Kind::Body),
            ("variantmeshes/_variantmodels/man/armour/mail_aventail_3.rigid_model_v2", Kind::NeckFace),
            ("variantmeshes/_variantmodels/man/shields/round_01.rigid_model_v2", Kind::Shield),
            ("variantmeshes/_variantmodels/man/weapons/celtic_axe_02.rigid_model_v2", Kind::Weapon),
            ("variantmeshes/_variantmodels/man/skin/att_roman_01_cut_2.rigid_model_v2", Kind::Head),
            ("variantmeshes/_variantmodels/man/props/steppe_quiver_01.rigid_model_v2", Kind::Quiver),
            ("variantmeshes/_variantmodels/man/tunics/ban_tatar_deel_06.rigid_model_v2", Kind::Coat),
            ("variantmeshes/_variantmodels/man/trousers/rom_greaves_1.rigid_model_v2", Kind::Legs),
            ("variantmeshes/_variantmodels/man/cloaks/rom_cape_1.rigid_model_v2", Kind::Cloak),
            ("variantmeshes/_variantmodels/man/armour/fur_cap.rigid_model_v2", Kind::Helmet),
            ("variantmeshes/_variantmodels/man/accessories/thing.rigid_model_v2", Kind::Other),
        ] {
            assert_eq!(kind_of(path), kind, "{path}");
        }
    }

    #[test]
    fn every_slot_names_parts_with_their_text_most_worn_first() {
        let mut w = Wardrobe::default();
        w.add(&parse(
            r#"<VARIANT_MESH><SLOT name="Helmets"><VARIANT_MESH model="m/helmets/a.rigid_model_v2"><TINT red="1" green="0" blue="0" /></VARIANT_MESH><VARIANT_MESH model="m/helmets/b.rigid_model_v2"/></SLOT></VARIANT_MESH>"#,
        ));
        w.add(&parse(
            r#"<VARIANT_MESH><SLOT name="helmets"><VARIANT_MESH model="M/Helmets/B.rigid_model_v2"/><VARIANT_MESH><SLOT name="inner"/></VARIANT_MESH></SLOT>
               <SLOT name="shield"><VARIANT_MESH_REFERENCE definition="s/x.variantmeshdefinition"/></SLOT></VARIANT_MESH>"#,
        ));
        w.finish();
        let helmets = w.parts("HELMETS");
        assert_eq!(
            helmets.iter().map(|p| (p.file.as_str(), p.count)).collect::<Vec<_>>(),
            [("m/helmets/b.rigid_model_v2", 2), ("m/helmets/a.rigid_model_v2", 1)]
        );
        assert_eq!(
            helmets[1].raw,
            r#"<VARIANT_MESH model="m/helmets/a.rigid_model_v2"><TINT red="1" green="0" blue="0" /></VARIANT_MESH>"#
        );
        assert!(matches!(&helmets[1].alternative, Alternative::Mesh(m) if m.tints.len() == 1), "its tints come with it");
        assert_eq!(helmets[0].kind, Kind::Helmet);
        let shield = w.parts("shield");
        assert_eq!((shield.len(), shield[0].raw.as_str()), (1, r#"<VARIANT_MESH_REFERENCE definition="s/x.variantmeshdefinition"/>"#));
        assert!(w.parts("inner").is_empty() && w.parts("nothing").is_empty(), "a group of slots is no part");
    }
}
