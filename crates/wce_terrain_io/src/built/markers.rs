//! A built campaign map's props, effects and environment volumes (`prop_marker.markers`, `particle_emitter_marker.markers`,
//! `environment_collection.xml`: what BOB makes of a kit map's `.terry`, `attila::campaign`) as a `.terry` scene, so that they are
//! edited as a kit map's are, and back.
//!
//! What was not edited keeps its bytes: a file none of whose entities changed is written as it was; in one that did change, the records
//! of the others are copied, and an edited record keeps every field but those whose text in the scene is another (moving a prop east
//! changes its x alone). An entity's id is 1 + its record's number, the props first, then the effects, then the volumes. Its name is
//! only the editor's: the files have none.
//!
//! Only version 9 markers (Attila's and Thrones') are read so.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::Arc;

use wce_formats::markers::{KeyPart, MarkerGroup, MarkersFile, Value, record_from_fields};
use wce_formats::xml_doc::XmlDoc;
use wce_terrain::map::CampaignMarkers;
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject, number_text};
use wce_terrain::{MapKind, MapModel};
use wce_tile_model::Blob;

use crate::attila::campaign;
use crate::{Result, file_error};

const PROPS: &str = "prop_marker.markers";
const EFFECTS: &str = "particle_emitter_marker.markers";
const VOLUMES: &str = "environment_collection.xml";

/// The scene's name (no file: the markers are its files).
pub const CAMPAIGN_SCENE: &str = "prop_marker.markers (scene)";

const VISIBLE: [&str; 4] =
    ["visible_inside_snow_zone", "visible_outside_snow_zone", "visible_inside_destruction_zone", "visible_outside_destruction_zone"];
const SEASONS: [&str; 4] = ["spring", "summer", "autumn", "winter"];

type Fields = Vec<(&'static str, Value)>;

fn get<'a>(f: &'a Fields, name: &str) -> Option<&'a Value> {
    f.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
}

fn set(f: &mut Fields, name: &str, value: Value) {
    if let Some(v) = f.iter_mut().find(|(n, _)| *n == name) {
        v.1 = value;
    }
}

fn matrix(f: &Fields) -> [f32; 16] {
    match get(f, "transform") {
        Some(Value::Matrix(m)) => *m,
        _ => [0.0; 16],
    }
}

fn byte(f: &Fields, name: &str) -> u8 {
    match get(f, name) {
        Some(Value::U8(v)) => *v,
        _ => 0,
    }
}

fn seasons(f: &Fields) -> u32 {
    match get(f, "seasons") {
        Some(Value::U32(v)) => *v,
        _ => 15,
    }
}

/// The `ECTransform` rotation (degrees) and scale a marker's matrix is of (`campaign::matrix`, backwards). A mirrored one has a negative
/// z scale.
#[must_use]
pub fn turn_and_scale(m: &[f32; 16]) -> ([f64; 3], [f64; 3]) {
    let col = |i: usize| [f64::from(m[i * 4]), f64::from(m[i * 4 + 1]), f64::from(m[i * 4 + 2])];
    let (a, b, c) = (col(0), col(1), col(2));
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    let s = [length(a), length(b), if det < 0.0 { -length(c) } else { length(c) }];
    let unit = |v: [f64; 3], s: f64| if s == 0.0 { [0.0; 3] } else { v.map(|x| x / s) };
    let (a, b, c) = (unit(a, s[0]), unit(b, s[1]), unit(c, s[2]));
    // R = Rz Ry Rx.
    let y = (-a[2]).clamp(-1.0, 1.0).asin();
    let (x, z) = if a[2].abs() < 0.999_999 { (b[2].atan2(c[2]), a[1].atan2(a[0])) } else { ((-c[1]).atan2(b[1]), 0.0) };
    ([x, y, z].map(|v| (v.to_degrees() * 1e4).round() / 1e4 + 0.0), s.map(|v| (v * 1e6).round() / 1e6))
}

fn vector(v: [f64; 3]) -> String {
    v.map(number_text).join(" ")
}

/// What the scene says of a record: the texts compared after an edit.
#[derive(Clone, Debug, PartialEq)]
struct Text {
    key: String,
    position: [String; 3],
    rotation: String,
    scale: String,
    seasons: [bool; 4],
    visible: [bool; 4],

    /// An effect's own.
    autoplay: bool,
    size: String,
}

impl Text {
    fn of_record(key: &str, f: &Fields) -> Self {
        let m = matrix(f);
        let (r, s) = turn_and_scale(&m);
        Self {
            key: key.to_owned(),
            position: [12, 13, 14].map(|i| number_text(f64::from(m[i]))),
            rotation: vector(r),
            scale: vector(s),
            seasons: [0, 1, 2, 3].map(|i| seasons(f) & 1 << i != 0),
            visible: VISIBLE.map(|n| byte(f, n) != 0),
            autoplay: byte(f, "autoplay") != 0,
            size: match get(f, "scale") {
                Some(Value::F32(v)) => number_text(f64::from(*v)),
                _ => String::new(),
            },
        }
    }

    fn of_entity(p: &TerryProject, e: &TerryEntity, key: &str, component: &str) -> Self {
        let attr = |c: &str, a: &str| p.component(e, c).and_then(|c| p.doc.get(c, a)).unwrap_or_default();
        let on = |c: &str, a: &str| attr(c, a) == "true";
        let position = attr("ECTransform", "position");
        let mut at = position.split_whitespace();
        let mask = campaign::seasons(p, e);
        Self {
            key: key.to_owned(),
            position: [0, 1, 2].map(|_| at.next().unwrap_or("0").to_owned()),
            rotation: attr("ECTransform", "rotation"),
            scale: attr("ECTransform", "scale"),
            seasons: [0, 1, 2, 3].map(|i| mask & 1 << i != 0),
            visible: VISIBLE.map(|n| on(component, n)),
            autoplay: on(component, "autoplay"),
            size: if component == "ECVFX" { attr(component, "scale") } else { String::new() },
        }
    }

    /// The fields whose text is another in `self` than in `was`.
    fn put(&self, was: &Self, f: &mut Fields, p: &TerryProject, e: &TerryEntity) {
        let made = campaign::matrix(p, e);
        let mut m = matrix(f);
        for i in 0..3 {
            if self.position[i] != was.position[i] {
                m[12 + i] = made[12 + i];
            }
        }
        if (&self.rotation, &self.scale) != (&was.rotation, &was.scale) {
            m[..12].copy_from_slice(&made[..12]);
        }
        set(f, "transform", Value::Matrix(m));
        if self.seasons != was.seasons {
            let bits: u32 = (0..4).filter(|&i| self.seasons[i]).map(|i| 1 << i).sum();
            let rest = seasons(f) & !15;
            set(f, "seasons", Value::U32(rest | bits));
        }
        for (i, name) in VISIBLE.iter().enumerate() {
            if self.visible[i] != was.visible[i] {
                set(f, name, Value::U8(u8::from(self.visible[i])));
            }
        }
        if self.autoplay != was.autoplay {
            set(f, "autoplay", Value::U8(u8::from(self.autoplay)));
        }
        if self.size != was.size {
            set(f, "scale", Value::F32(self.size.trim().parse().unwrap_or(1.0)));
        }
        // The fauna bit is the model's.
        let fauna = |k: &str| k.contains("/fauna/");
        if fauna(&self.key) != fauna(&was.key) {
            set(f, "unknown_74", Value::U8(u8::from(fauna(&self.key))));
        }
    }
}

/// A markers file and its records' keys (models, effects).
fn keyed(bytes: &[u8], class: &str) -> Option<(MarkersFile, Vec<String>)> {
    let file = MarkersFile::parse(bytes).ok()?;
    // An unknown profile stays as it is, and is not edited.
    if file.class_name != class || file.version != 9 || file.write() != bytes {
        return None;
    }
    // A key can be empty: TDD's map has an effect without a name.
    let mut keys: Vec<Option<String>> = vec![None; file.records.len()];
    for g in file.groups.iter().flatten() {
        let [KeyPart::Wide(k)] = g.key.as_slice() else { return None };
        let k = String::from_utf16(k).ok()?;
        for &i in &g.indices {
            let slot = keys.get_mut(i as usize)?;
            if slot.replace(k.clone()).is_some() {
                return None;
            }
        }
    }
    let keys = keys.into_iter().collect::<Option<Vec<String>>>()?;
    Some((file, keys))
}

fn escaped(v: &str) -> String {
    v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The last name of a path, without its extension.
fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

fn flags(names: [&str; 4], on: [bool; 4]) -> String {
    names.iter().zip(on).map(|(n, on)| format!(" {n}=\"{on}\"")).collect()
}

fn entity(xml: &mut String, id: usize, name: &str, components: &str) {
    let name = escaped(name);
    let _ = write!(
        xml,
        "        <entity id=\"{id:x}\" name=\"{name}\">\n            <components>\n{components}            </components>\n            <children/>\n        </entity>\n"
    );
}

/// The markers of a built campaign map as a scene, and their bytes as they were read; none for another map, or with no file read so.
///
/// # Errors
///
/// A file can't be read.
pub(super) fn load(m: &MapModel) -> Result<Option<(TerryProject, Arc<CampaignMarkers>)>> {
    if m.kind != MapKind::Campaign {
        return Ok(None);
    }
    let mut read: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    for name in [PROPS, EFFECTS, VOLUMES] {
        let mut same = m.carried.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name));
        if let (Some((key, blob)), None) = (same.next(), same.next()) {
            read.insert(key.clone(), blob.bytes()?);
        }
    }
    let of = |name: &str| read.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, b)| b);
    let Some(props) = of(PROPS).and_then(|b| keyed(b, "PROP_MARKER")) else { return Ok(None) };
    let effects = match of(EFFECTS) {
        Some(b) => match keyed(b, "PARTICLE_EMITTER_MARKER") {
            Some(k) => Some(k),
            None => return Ok(None),
        },
        None => None,
    };

    let mut xml = String::from("<project version=\"3\">\n    <scene version=\"10\">\n");
    let mut id = 0;
    let fields = |f: &MarkersFile, i: usize, path: &str| f.fields(i).map_err(|e| file_error(path, e.0));
    for (i, model) in props.1.iter().enumerate() {
        id += 1;
        let t = Text::of_record(model, &fields(&props.0, i, PROPS)?);
        let c = format!(
            "                <ECMesh model_path=\"{}\" opacity=\"1\" glow_amount=\"0\" active=\"true\" burn=\"false\" burn_amount=\"0\"/>\n                <ECTransform rotation=\"{}\" scale=\"{}\" active=\"true\" position=\"{}\"/>\n                <ECPropMesh active=\"true\"{}/>\n                <ECSeasonMask active=\"true\"{}/>\n",
            escaped(model),
            t.rotation,
            t.scale,
            t.position.join(" "),
            flags(VISIBLE, t.visible),
            flags(SEASONS, t.seasons)
        );
        entity(&mut xml, id, stem(model), &c);
    }
    if let Some((file, keys)) = &effects {
        for (i, effect) in keys.iter().enumerate() {
            id += 1;
            let t = Text::of_record(effect, &fields(file, i, EFFECTS)?);
            let c = format!(
                "                <ECVFX vfx=\"{}\" instance_name=\"\" scale=\"{}\" active=\"true\" export_in_tile_marker_file=\"false\" autoplay=\"{}\"{}/>\n                <ECTransform rotation=\"{}\" scale=\"{}\" active=\"true\" position=\"{}\"/>\n                <ECSeasonMask active=\"true\"{}/>\n",
                escaped(effect),
                t.size,
                t.autoplay,
                flags(VISIBLE, t.visible),
                t.rotation,
                t.scale,
                t.position.join(" "),
                flags(SEASONS, t.seasons)
            );
            entity(&mut xml, id, effect, &c);
        }
    }
    for (n, v) in of(VOLUMES).map(|b| volumes(b)).unwrap_or_default().iter().enumerate() {
        id += 1;
        let c = format!(
            "                <ECTransform rotation=\"0 0 0\" scale=\"1 1 1\" active=\"true\" position=\"{}\"/>\n                <ECEnvironmentVolume outer_radius=\"{}\" lighting_file=\"{}\" active=\"true\" inner_radius=\"{}\"/>\n",
            v.position.join(" "),
            v.radii[1],
            escaped(&v.lighting),
            v.radii[0]
        );
        entity(&mut xml, id, &format!("EV {}", n + 1), &c);
    }
    xml += "    </scene>\n</project>\n";
    let project = TerryProject::parse(xml.into_bytes()).map_err(|e| file_error(PROPS, e))?;
    Ok(Some((project, Arc::new(CampaignMarkers { files: read }))))
}

/// An environment volume's texts, as its file and the scene have them.
#[derive(Clone, Debug, PartialEq)]
struct Volume {
    lighting: String,
    position: [String; 3],
    radii: [String; 2],
}

/// A number's text without the zeros `%f` ends with.
fn short(v: &str) -> String {
    v.trim().parse::<f64>().map_or_else(|_| v.to_owned(), number_text)
}

/// The volumes of `environment_collection.xml`: the global lighting (one of no radius), then the spheres.
fn volumes(bytes: &[u8]) -> Vec<Volume> {
    let Ok(doc) = XmlDoc::parse(bytes.to_vec()) else { return vec![] };
    let mut out = vec![];
    for (i, e) in doc.elements().iter().enumerate() {
        let attr = |a: &str| doc.get(i, a).unwrap_or_default();
        if e.name == "ENVIRONMENT_COLLECTION" {
            let zero = || "0".to_owned();
            out.push(Volume { lighting: attr("global_lighting"), position: [zero(), zero(), zero()], radii: [zero(), zero()] });
        } else if e.name == "SPHERE" {
            out.push(Volume {
                lighting: attr("lighting"),
                position: ["x", "y", "z"].map(|a| short(&attr(a))),
                radii: ["inner_radius", "outer_radius"].map(|a| short(&attr(a))),
            });
        }
    }
    out
}

fn scene_volumes(p: &TerryProject) -> Vec<Volume> {
    let volume = |e: &TerryEntity| {
        let c = p.component(e, "ECEnvironmentVolume")?;
        let attr = |a: &str| p.doc.get(c, a).unwrap_or_default();
        let position = p.component(e, "ECTransform").and_then(|c| p.doc.get(c, "position")).unwrap_or_default();
        let mut at = position.split_whitespace();
        Some(Volume {
            lighting: attr("lighting_file"),
            position: [0, 1, 2].map(|_| at.next().unwrap_or("0").to_owned()),
            radii: [attr("inner_radius"), attr("outer_radius")],
        })
    };
    p.entities.iter().filter_map(volume).collect()
}

/// The groups of the records' keys: in the file's order while its keys are the same ones; else in the engine's marker table's, as BOB
/// writes them, when the file was in it, or the new keys after the file's.
fn groups(old: Option<&(MarkersFile, Vec<String>)>, keys: &[String]) -> Vec<MarkerGroup> {
    let mut first: Vec<String> = vec![];
    let mut indices: HashMap<&str, Vec<u32>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        let of = indices.entry(k).or_default();
        if of.is_empty() {
            first.push(k.clone());
        }
        of.push(i as u32);
    }
    let table = |keys: &[String]| -> Vec<String> {
        wce_tile_io::attila::compile::text_key_group_order(keys).into_iter().map(|i| keys[i].clone()).collect()
    };
    let order = match old {
        None => table(&first),
        Some((file, was)) => {
            let text = |g: &MarkerGroup| match g.key.as_slice() {
                [KeyPart::Wide(k)] => String::from_utf16_lossy(k),
                _ => String::new(),
            };
            let had: Vec<String> = file.groups.iter().flatten().map(text).collect();
            let mut was_first: Vec<String> = vec![];
            let mut seen = std::collections::HashSet::new();
            for k in was {
                if seen.insert(k.as_str()) {
                    was_first.push(k.clone());
                }
            }
            if first.iter().any(|k| !seen.contains(k.as_str())) && table(&was_first) == had {
                table(&first)
            } else {
                let new = first.iter().filter(|k| !had.contains(k)).cloned();
                // One the file had without records stays; one an edit emptied goes.
                let stays = |k: &&String| indices.contains_key(k.as_str()) || !seen.contains(k.as_str());
                had.iter().filter(stays).cloned().chain(new).collect()
            }
        }
    };
    order
        .into_iter()
        .map(|k| MarkerGroup {
            indices: indices.get(k.as_str()).cloned().unwrap_or_default(),
            key: vec![KeyPart::Wide(k.encode_utf16().collect())],
        })
        .collect()
}

/// A markers file from the scene's entities of one kind; `first`: the id of its first record's entity. None: as it was.
fn markers(
    p: &TerryProject,
    old: Option<(MarkersFile, Vec<String>)>,
    first: u64,
    component: &str,
    key_of: impl Fn(&EntityKind) -> Option<String>,
    whole: impl Fn(&TerryProject) -> std::result::Result<Vec<u8>, String>,
) -> std::result::Result<Option<Vec<u8>>, String> {
    // The records BOB would make of the entities: those of the new ones.
    let made = MarkersFile::parse(&whole(p)?).map_err(|e| e.0)?;
    let Some(old) = old else { return Ok((!made.records.is_empty()).then(|| made.write())) };
    let (mut records, mut keys) = (vec![], vec![]);
    for e in &p.entities {
        let Some(key) = key_of(&p.kind(e)) else { continue };
        let at = e.id.checked_sub(first).map(|i| i as usize).filter(|&i| i < old.0.records.len());
        records.push(match at {
            None => made.records[records.len()].clone(),
            Some(i) => {
                let mut f = old.0.fields(i).map_err(|e| e.0)?;
                let (was, now) = (Text::of_record(&old.1[i], &f), Text::of_entity(p, e, &key, component));
                if was == now {
                    old.0.records[i].clone()
                } else {
                    now.put(&was, &mut f, p, e);
                    let f: Vec<(&str, Value)> = f;
                    record_from_fields(&old.0.class_name, old.0.version, &f).map_err(|e| e.0)?
                }
            }
        });
        keys.push(key);
    }
    if records == old.0.records && keys == old.1 {
        return Ok(None);
    }
    let groups = groups(Some(&old), &keys);
    Ok(Some(MarkersFile { records, groups: Some(groups), ..old.0 }.write()))
}

/// The scene's files into the map's folder: as they were read, but for those its edits change.
///
/// # Errors
///
/// A record can't be made.
pub(super) fn write(m: &MapModel, folder: &mut BTreeMap<String, Blob>) -> Result<()> {
    let (Some(source), Some(scene)) = (&m.campaign_markers, m.project.as_ref().filter(|p| p.edited())) else { return Ok(()) };
    let p = scene.get();
    // The files as they were read: a save has since put the edited ones in their place.
    let of = |name: &str| source.files.iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
    let key = |name: &str| of(name).map_or_else(|| name.to_owned(), |(k, _)| k.clone());
    let old = |name: &str, class: &str| of(name).and_then(|(_, b)| keyed(b, class));
    let (props, effects) = (old(PROPS, "PROP_MARKER"), old(EFFECTS, "PARTICLE_EMITTER_MARKER"));
    let first = 1 + props.as_ref().map_or(0, |p| p.1.len() as u64);

    let prop = |k: &EntityKind| if let EntityKind::Prop(m) = k { Some(m.clone()) } else { None };
    let effect = |k: &EntityKind| if let EntityKind::Vfx(v) = k { Some(v.clone()) } else { None };
    let made = [
        (PROPS, markers(p, props, 1, "ECPropMesh", prop, campaign::prop_markers)),
        (EFFECTS, markers(p, effects, first, "ECVFX", effect, campaign::particle_markers)),
        (VOLUMES, {
            let was = of(VOLUMES).map(|(_, b)| volumes(b)).unwrap_or_default();
            Ok((scene_volumes(p) != was).then(|| campaign::environment_collection(p)))
        }),
    ];
    for (name, bytes) in made {
        let bytes = bytes.map_err(|e| file_error(name, e))?;
        let blob = bytes.map(|b| Blob::Bytes(Arc::from(b))).or_else(|| of(name).map(|(_, b)| Blob::Bytes(b.clone())));
        folder.extend(blob.map(|b| (key(name), b)));
    }
    Ok(())
}

#[cfg(test)]
#[path = "markers_test.rs"]
mod tests;
