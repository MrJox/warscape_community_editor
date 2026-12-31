//! What the Units panel lists: the units with the definitions they wear, and every definition of the packs by what it is of (a unit's own, a
//! part, a character or a mount, a ship), each with how many units wear it. Made from the unit tables and from what the definitions name.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use wce_formats::variant_mesh::{Alternative, VariantMesh, VariantMeshFile};
use wce_render::unit_catalog::{UnitCatalog, variant_path};
use wce_vfs::normalize;

/// Where the units' definitions are; the parts' own (what references name) are in the rest of `variantmeshes/`.
pub const DEFINITIONS: &str = "variantmeshes/variantmeshdefinitions/";
pub const ENDING: &str = ".variantmeshdefinition";
const SHIPS: &str = "variantmeshes/_variantmodels/ships/";

/// What the panel lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Units,
    Parts,
    Characters,
    Fauna,
    Ships,
    All,
}

impl Scope {
    pub const EVERY: [Self; 6] = [Self::Units, Self::Parts, Self::Characters, Self::Fauna, Self::Ships, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::Units => "Units",
            Self::Parts => "Parts",
            Self::Characters => "Characters",
            Self::Fauna => "Fauna",
            Self::Ships => "Ships",
            Self::All => "All",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::Units => "Every unit, with the definition it wears.",
            Self::Parts => "What other definitions are put together from: heads, armour, weapons, hair.",
            Self::Characters => "Generals, officers and other characters.",
            Self::Fauna => "The mounts and all other animals.",
            Self::Ships => "The ships and their parts.",
            Self::All => "Every definition file of the packs and the project.",
        }
    }
}

/// The files a definition names itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub definitions: Vec<String>,
    pub models: Vec<String>,
}

impl Named {
    pub fn of(file: &VariantMeshFile) -> Self {
        fn walk(mesh: &VariantMesh, out: &mut Named) {
            out.models.extend(mesh.model.as_deref().filter(|m| !m.trim().is_empty()).map(normalize));
            for a in mesh.slots.iter().flat_map(|s| &s.alternatives) {
                match a {
                    Alternative::Mesh(m) => walk(m, out),
                    Alternative::Reference { definition, .. } => out.definitions.push(normalize(definition)),
                }
            }
        }

        let mut out = Self::default();
        walk(&file.root, &mut out);
        for list in [&mut out.definitions, &mut out.models] {
            list.sort();
            list.dedup();
        }

        out
    }
}

/// Every definition of the packs, by its path, and what it names.
pub type Links = BTreeMap<String, Named>;

/// A definition and all it is put together from, at any depth.
fn within<'a>(links: &'a Links, path: &'a str) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    let mut pending = vec![path];
    while let Some(p) = pending.pop() {
        if seen.insert(p)
            && let Some(named) = links.get(p)
        {
            pending.extend(named.definitions.iter().map(String::as_str));
        }
    }

    seen
}

/// The first of a definition's models of which something is found, its own models before those of what it references.
fn first_of<T>(links: &Links, path: &str, find: &dyn Fn(&str) -> Option<T>) -> Option<T> {
    let mut seen = HashSet::new();
    let mut pending = std::collections::VecDeque::from([path]);
    while let Some(named) = pending.pop_front().filter(|_| seen.len() < 64) {
        if seen.insert(named)
            && let Some(named) = links.get(named)
        {
            if let Some(found) = named.models.iter().find_map(|m| find(m)) {
                return Some(found);
            }

            pending.extend(named.definitions.iter().map(String::as_str));
        }
    }

    None
}

/// Whose pose and colours a definition is pictured in: a unit that wears it, as a faction has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Wearer {
    pub unit: String,
    pub faction: String,

    /// Its mount wears it, not its men.
    pub mount: bool,
}

/// One line of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,

    /// A unit's name on the screen; a definition's file name.
    pub name: String,

    /// The unit and one of the factions that have it so (empty: any); none for a definition listed by itself.
    pub unit: Option<(String, String)>,

    /// All the factions with a row of the unit's for this definition (empty: any).
    pub factions: Vec<String>,

    /// `ui/units/icons/<card>.png`; empty: none.
    pub card: String,

    /// How many units wear it, on the men or the mount, whole or as a part.
    pub worn_by: usize,

    /// No such file in the packs.
    pub missing: bool,
    pub scope: Scope,
    pub wearer: Option<Wearer>,

    /// What the filter looks through, in lower case.
    text: String,
}

impl Entry {
    pub fn file(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        name.strip_suffix(ENDING).unwrap_or(name)
    }
}

/// The project's own files among `variantmeshes/`, by their paths in the game.
pub fn project_files(loose: &std::path::Path) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut pending = vec![loose.join("variantmeshes")];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(inside) = path.strip_prefix(loose) {
                out.insert(normalize(&inside.to_string_lossy()));
            }
        }
    }

    out
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    units: Vec<Entry>,
    definitions: Vec<Entry>,
    links: Links,

    /// The files of the project's own among `variantmeshes/`.
    project: HashSet<String>,
}

impl Library {
    /// `names`: the units' names on the screen, by their key; `project`: the project's own files; `animal`: whether a skeleton is an
    /// animal's, and `skeleton`: the one a model is made for.
    pub fn new(
        catalog: &UnitCatalog,
        links: Links,
        names: &HashMap<String, String>,
        project: HashSet<String>,
        animal: &dyn Fn(&str) -> bool,
        skeleton: &dyn Fn(&str) -> Option<String>,
    ) -> Self {
        // The units by the definitions they wear themselves, on the men and on the mount.
        let mut wearers: BTreeMap<(String, bool), Vec<usize>> = BTreeMap::new();
        for (k, u) in catalog.entries.iter().enumerate() {
            wearers.entry((normalize(&variant_path(&u.variant)), false)).or_default().push(k);
            if let Some(m) = catalog.mount_of(u) {
                wearers.entry((normalize(&variant_path(&m.variant)), true)).or_default().push(k);
            }
        }

        // Whoever wears a definition wears its parts. Shown on the first of those whose men wear it, else on one whose mount does.
        let mut worn: HashMap<&str, HashSet<&str>> = HashMap::new();
        let mut shown_on: HashMap<&str, (bool, usize)> = HashMap::new();
        for ((path, mount), rows) in &wearers {
            for part in within(&links, path) {
                worn.entry(part).or_default().extend(rows.iter().map(|&k| catalog.entries[k].unit.as_str()));
                let first = rows.iter().copied().find(|&k| catalog.has_man(&catalog.entries[k]));
                if let Some(k) = first {
                    let best = shown_on.entry(part).or_insert((*mount, k));
                    *best = (*best).min((*mount, k));
                }
            }
        }

        let wearer = |path: &str| {
            shown_on.get(path).map(|&(mount, k)| {
                let u = &catalog.entries[k];
                Wearer { unit: u.unit.clone(), faction: u.faction.clone(), mount }
            })
        };
        let worn_by = |path: &str| worn.get(path).map_or(0, HashSet::len);

        // A unit once for each definition it wears.
        let mut units: BTreeMap<(&str, String), Entry> = BTreeMap::new();
        for u in &catalog.entries {
            let path = normalize(&variant_path(&u.variant));
            let entry = units.entry((u.unit.as_str(), path.clone())).or_insert_with(|| Entry {
                name: names.get(&u.unit).map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(&u.unit).to_owned(),
                unit: Some((u.unit.clone(), u.faction.clone())),
                factions: vec![],
                card: String::new(),
                worn_by: worn_by(&path),
                missing: !links.contains_key(&path),
                scope: Scope::Units,
                wearer: None,
                text: String::new(),
                path,
            });
            entry.factions.push(u.faction.clone());
            if entry.card.is_empty() && !u.card.is_empty() && u.card != "placeholder" {
                entry.card = format!("ui/units/icons/{}.png", u.card.to_lowercase());
            }
        }

        let mut units: Vec<Entry> = units.into_values().collect();
        for u in &mut units {
            let key = u.unit.as_ref().map_or("", |(k, _)| k.as_str());
            u.text = format!("{} {key} {} {}", u.name, u.factions.join(" "), u.file()).to_lowercase();
        }

        units.sort_by_cached_key(|u| (u.name.to_lowercase(), u.unit.clone(), u.path.clone()));

        // The definitions by themselves.
        let own: HashSet<&str> = wearers.keys().filter(|(_, mount)| !mount).map(|(p, _)| p.as_str()).collect();
        // Three Kingdoms' mounts are its men's own; the other games' are the table's.
        let own_mounts = catalog.entries.iter().filter_map(|u| u.man.as_ref()?.mount.as_ref());
        let all_mounts: Vec<_> = catalog.mounts.values().chain(own_mounts).collect();
        let mounts: HashSet<String> = all_mounts.iter().map(|m| normalize(&variant_path(&m.variant))).collect();
        let people = catalog.personalities.values().map(|p| &p.variant).chain(&catalog.uniforms);
        let people: HashSet<String> = people.map(|v| normalize(&variant_path(v))).collect();
        let ships: Vec<String> = catalog.ships.iter().map(|s| normalize(&variant_path(&s.variant))).collect();
        let ships: HashSet<&str> = ships.iter().flat_map(|s| within(&links, s)).collect();
        let referenced: HashSet<&str> = links.values().flat_map(|n| n.definitions.iter().map(String::as_str)).collect();

        // A mount's table says its skeleton; what nothing names is known by its models only.
        let mut animals: HashMap<String, bool> = HashMap::new();
        let mut is_animal = |skeleton: String| *animals.entry(skeleton).or_insert_with_key(|s| animal(s));
        let mut beasts: HashSet<String> = HashSet::new();
        let mut mounted: HashMap<&str, &str> = HashMap::new();
        for m in &all_mounts {
            let path = normalize(&variant_path(&m.variant));
            let table = catalog.tables.get(&m.animation).map(|t| t.skeleton.as_str());
            if let Some(table) = table {
                let models = within(&links, &path).into_iter().filter_map(|p| links.get(p)).flat_map(|n| &n.models);
                mounted.extend(models.map(|m| (m.as_str(), table)));
            }

            if table.map(str::to_owned).or_else(|| first_of(&links, &path, skeleton)).is_some_and(&mut is_animal) {
                beasts.insert(path);
            }
        }

        let mut hulls: HashSet<String> = HashSet::new();
        let unnamed = |p: &&String| p.starts_with(DEFINITIONS) && !own.contains(p.as_str()) && !referenced.contains(p.as_str());
        for path in links.keys().filter(unnamed).filter(|p| !mounts.contains(*p) && !people.contains(*p) && !ships.contains(p.as_str())) {
            // A copy of a ship the tables don't have, a ship of the campaign map: made of ships' models.
            let of_ships = |n: &Named| n.models.iter().chain(&n.definitions).any(|p| p.starts_with(SHIPS));
            if within(&links, path).into_iter().filter_map(|p| links.get(p)).any(of_ships) {
                hulls.insert(path.clone());
                continue;
            }

            // Some of a mod's animals name no skeleton in their files: they have that of the mounts with the same model.
            let made_for = first_of(&links, path, skeleton);
            let made_for = made_for.or_else(|| first_of(&links, path, &|m| mounted.get(m).map(|s| (*s).to_owned())));
            if made_for.is_some_and(&mut is_animal) {
                beasts.insert(path.clone());
            }
        }

        let scope = |path: &str| {
            if own.contains(path) {
                Scope::Units
            } else if ships.contains(path) || hulls.contains(path) || path.starts_with(SHIPS) {
                Scope::Ships
            } else if beasts.contains(path) {
                Scope::Fauna
            } else if mounts.contains(path) || people.contains(path) || (path.starts_with(DEFINITIONS) && !referenced.contains(path)) {
                Scope::Characters
            } else {
                Scope::Parts
            }
        };
        let definitions: Vec<Entry> = links
            .keys()
            .map(|path| {
                let mut entry = Entry {
                    path: path.clone(),
                    name: String::new(),
                    unit: None,
                    factions: vec![],
                    card: String::new(),
                    worn_by: worn_by(path),
                    missing: false,
                    scope: scope(path),
                    wearer: wearer(path),
                    text: path.clone(),
                };
                entry.name = entry.file().to_owned();
                entry
            })
            .collect();
        Self { units, definitions, links, project }
    }

    /// The entries of a scope that have every word (in lower case).
    pub fn listed<'a>(&'a self, scope: Scope, words: &'a [String], project_only: bool) -> impl Iterator<Item = &'a Entry> {
        let of = if scope == Scope::Units { &self.units } else { &self.definitions };
        of.iter()
            .filter(move |e| matches!(scope, Scope::Units | Scope::All) || e.scope == scope)
            .filter(move |e| !project_only || self.project.contains(&e.path))
            .filter(move |e| words.iter().all(|w| e.text.contains(w.as_str())))
    }

    pub fn is_ours(&self, path: &str) -> bool {
        self.project.contains(path)
    }

    /// The first unit that has the definition as its own.
    pub fn unit_in(&self, path: &str) -> Option<&Entry> {
        self.units.iter().find(|e| e.path == path)
    }

    pub fn definition(&self, path: &str) -> Option<&Entry> {
        self.definitions.binary_search_by(|e| e.path.as_str().cmp(path)).ok().map(|k| &self.definitions[k])
    }

    /// The project's own files that a definition is put together from: itself, the ones it references, and their models.
    pub fn project_files_of<'a>(&'a self, path: &'a str) -> Vec<&'a str> {
        if self.project.is_empty() {
            return vec![];
        }

        let mut out: Vec<&str> = vec![];
        for p in within(&self.links, path) {
            let models = self.links.get(p).into_iter().flat_map(|n| &n.models).map(String::as_str);
            out.extend(std::iter::once(p).chain(models).filter(|f| self.project.contains(*f)));
        }

        out.sort_unstable();
        out.dedup();
        out
    }

    /// The folders that hold definitions, the units' own first.
    pub fn folders(&self) -> Vec<String> {
        let mut out: Vec<String> = self.links.keys().filter_map(|p| p.rsplit_once('/').map(|(f, _)| format!("{f}/"))).collect();
        out.sort_by_key(|f| (f != DEFINITIONS, f.clone()));
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_formats::anim_tables::AnimationTable;
    use wce_render::unit_catalog::{LandUnit, Mount, UnitEntry};

    fn own(name: &str) -> String {
        format!("{DEFINITIONS}{name}{ENDING}")
    }

    fn library() -> Library {
        let mut c = UnitCatalog::default();
        let row = |unit: &str, faction: &str, variant: &str, card: &str| UnitEntry {
            unit: unit.into(),
            faction: faction.into(),
            variant: variant.into(),
            card: card.into(),
            ..UnitEntry::default()
        };
        c.entries = vec![
            row("spears", "", "Spears", "placeholder"),
            row("spears", "rome", "spears", "Spears_Card"),
            row("guards", "", "spears", ""),
            row("riders", "", "riders", "riders"),
            row("lost", "", "gone", ""),
        ];
        for u in ["spears", "guards", "riders", "lost"] {
            let mount = if u == "riders" { "horse" } else { "" };
            c.land_units.insert(u.into(), LandUnit { mount: mount.into(), ..LandUnit::default() });
        }

        c.mounts.insert("horse".into(), Mount { variant: "horse".into(), animation: "horse".into(), ..Mount::default() });
        c.mounts.insert("troll".into(), Mount { variant: "troll".into(), animation: "troll".into(), ..Mount::default() });
        let named = |d: &[&str], m: &[&str]| Named {
            definitions: d.iter().map(ToString::to_string).collect(),
            models: m.iter().map(ToString::to_string).collect(),
        };
        let links = Links::from([
            (own("spears"), named(&["variantmeshes/helmet.variantmeshdefinition"], &[])),
            (own("riders"), named(&["variantmeshes/helmet.variantmeshdefinition"], &[])),
            (own("troll"), named(&[], &[])),
            (own("horse"), named(&["variantmeshes/saddle.variantmeshdefinition"], &["variantmeshes/warg.rigid_model_v2"])),
            (own("a_general"), named(&[], &[])),
            (own("warg"), named(&[], &["variantmeshes/warg.rigid_model_v2"])),
            (own("trireme"), named(&[], &["variantmeshes/shield.rigid_model_v2", &format!("{SHIPS}hull.rigid_model_v2")])),
            (own("fauna_boar"), named(&[], &["variantmeshes/boar.rigid_model_v2"])),
            ("variantmeshes/helmet.variantmeshdefinition".into(), named(&[], &["variantmeshes/helmet.rigid_model_v2"])),
            ("variantmeshes/saddle.variantmeshdefinition".into(), named(&[], &[])),
            (format!("{SHIPS}sail{ENDING}"), named(&[], &[])),
        ]);
        let names = HashMap::from([("spears".to_owned(), "Levy Spears".to_owned())]);
        let project = HashSet::from(["variantmeshes/helmet.rigid_model_v2".to_owned(), own("a_general")]);
        let tables = [("horse", "horse_r2"), ("troll", "troll")];
        c.tables = tables.map(|(k, s)| (k.to_owned(), AnimationTable { skeleton: s.into(), ..AnimationTable::default() })).into();
        let animal = |s: &str| s == "horse_r2" || s == "boar";
        Library::new(&c, links, &names, project, &animal, &|m| m.contains("boar").then(|| "boar".to_owned()))
    }

    #[test]
    fn a_unit_is_listed_once_for_each_definition_with_its_name_and_card() {
        let l = library();
        let units: Vec<&Entry> = l.listed(Scope::Units, &[], false).collect();
        let shown: Vec<(&str, &str, usize, bool)> = units.iter().map(|u| (u.name.as_str(), u.file(), u.worn_by, u.missing)).collect();
        let expected = [
            ("guards", "spears", 2, false),
            ("Levy Spears", "spears", 2, false),
            ("lost", "gone", 1, true),
            ("riders", "riders", 1, false),
        ];
        assert_eq!(shown, expected);
        assert_eq!((units[1].card.as_str(), units[1].factions.len()), ("ui/units/icons/spears_card.png", 2));
        let words = ["levy".to_owned(), "rome".to_owned()];
        assert_eq!(l.listed(Scope::Units, &words, false).count(), 1, "by its name and a faction");
    }

    #[test]
    fn definitions_are_told_apart_and_count_who_wears_them() {
        let l = library();
        let of = |s: Scope| l.listed(s, &[], false).map(|e| (e.file().to_owned(), e.worn_by)).collect::<Vec<_>>();
        assert_eq!(of(Scope::Parts), [("helmet".to_owned(), 3), ("saddle".to_owned(), 1)]);
        assert_eq!(of(Scope::Characters), [("a_general".to_owned(), 0), ("troll".to_owned(), 0)]);
        assert_eq!(of(Scope::Fauna), [("fauna_boar".to_owned(), 0), ("horse".to_owned(), 1), ("warg".to_owned(), 0)]);
        assert_eq!(of(Scope::Ships), [("sail".to_owned(), 0), ("trireme".to_owned(), 0)]);
        assert_eq!(of(Scope::All).len(), 11);
        let saddle = l.definition("variantmeshes/saddle.variantmeshdefinition").unwrap();
        assert_eq!(saddle.wearer, Some(Wearer { unit: "riders".into(), faction: String::new(), mount: true }));
    }

    #[test]
    fn a_changed_model_of_a_part_is_a_change_of_what_wears_it() {
        let l = library();
        assert_eq!(l.project_files_of(&own("spears")), ["variantmeshes/helmet.rigid_model_v2"]);
        assert!(l.project_files_of(&own("horse")).is_empty());
        assert_eq!(l.listed(Scope::All, &[], true).count(), 1);
        assert_eq!(l.folders()[0], DEFINITIONS);
    }
}
