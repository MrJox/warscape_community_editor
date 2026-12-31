//! The Terrain tool's checks of a map (docs/plans/terrain_editor.md, "Validation"; terrain_battle_finish.md, Phase 4): what BOB's fill
//! would not take or the game would not find, and on a battle map what the battles fought there lack (`battle_checks`). Each finding says
//! where (a cell, for the camera to go to) when it is a place. They run on a worker, against the Assembly Kit's own copy of the map too:
//! what that has as well was there before the project (`Finding::own`), and is told apart.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use wce_terrain::bca::one::Rules;
use wce_terrain::bca::plan::centre;
use wce_terrain::map_hex::MapHex;
use wce_terrain::terry::EntityKind;
use wce_terrain::{LayerRole, LfRole, MapModel};
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::battle_checks::{Area, Battles, Field, Found};
use wce_terrain_io::attila::bedding::{Beds, Kind};
use wce_terrain_io::attila::map_source::zone;
use wce_terrain_io::attila::movement::Movement;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_vfs::files::Files;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The fill or the game will not do what the map says.
    Error,

    /// Works, but likely not as meant.
    Warning,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub severity: Severity,
    pub text: String,
    pub cell: Option<(i32, i32)>,

    /// What it is about, without counts: a finding of the map as it was with the same is this one.
    pub key: String,

    /// The Assembly Kit's own map has it too.
    pub own: bool,

    /// Of the ground under a tile: its kind, and by how much it is off (metres).
    pub bed: Option<(Kind, f64)>,
}

impl Finding {
    /// One whose text says nothing that an edit elsewhere changes.
    pub fn new(severity: Severity, text: String, cell: Option<(i32, i32)>) -> Self {
        Self { severity, key: text.clone(), text, cell, own: false, bed: None }
    }

    fn about(mut self, key: String) -> Self {
        self.key = key;
        self
    }
}

impl From<Found> for Finding {
    fn from(f: Found) -> Self {
        let severity = if f.error { Severity::Error } else { Severity::Warning };
        Self { severity, text: f.text, cell: f.cell, key: f.key, own: false, bed: None }
    }
}

/// A map as it is at a moment, to check away from the UI.
pub(crate) struct Subject {
    pub model: Option<MapModel>,
    pub placed: Arc<PlacedMap>,
    pub db: Arc<TileDatabase>,
    pub fill_messages: Vec<String>,
    pub movement: Option<Arc<Movement>>,
    pub rules: Option<Arc<Rules>>,

    /// A campaign map's hexes.
    pub hexes: Option<Arc<MapHex>>,

    /// A battle map: the campaign's battles are fought on it.
    pub battle: bool,
}

impl Subject {
    pub fn of(d: &MapDocument) -> Self {
        Self {
            model: d.model().cloned(),
            placed: d.placed.clone(),
            db: d.db.clone(),
            fill_messages: d.fill_messages.clone(),
            movement: d.movement.clone(),
            rules: d.area_rules.clone(),
            hexes: d.hexes().cloned(),
            battle: !d.terry_frame.y_from_lf,
        }
    }

    /// The battle catchment areas of its scene.
    fn areas(&self) -> Vec<Area> {
        let Some(p) = self.model.as_ref().and_then(|m| m.project.as_ref()).map(|p| p.get()) else { return vec![] };
        p.with_component("ECBattleCatchmentArea")
            .filter_map(|e| {
                let EntityKind::Bca(kind) = p.kind(e) else { return None };
                let (x, y) = centre(p, e.id, self.placed.width, self.placed.height);
                Some(Area { name: e.name.clone(), kind: kind.to_owned(), cell: (x.round() as i32, y.round() as i32) })
            })
            .collect()
    }
}

/// What the checks read besides the map.
pub(crate) struct Sources {
    /// The kits a placement's tile is looked for in, in their order.
    pub roots: Vec<PathBuf>,
    pub files: Option<Arc<dyn Files>>,

    /// The battles fought on the map; or why they can't be read.
    pub battles: Result<Arc<Battles>, String>,

    /// The projects' own `tile_upgrades.xml`.
    pub upgrades: Option<Vec<u8>>,
}

/// Marks the findings the map had before.
pub(crate) fn mark_own(findings: &mut [Finding], before: &HashSet<String>) {
    for f in findings {
        f.own = before.contains(&f.key);
    }
}

/// The findings of the ground under the tiles, one for each: together by their kind, the kit's own apart, with the worst's place.
pub(crate) fn fold_beds(findings: Vec<Finding>) -> Vec<Finding> {
    let (beds, mut out): (Vec<Finding>, Vec<Finding>) = findings.into_iter().partition(|f| f.bed.is_some());
    for (kind, own) in Kind::ALL.into_iter().flat_map(|k| [(k, false), (k, true)]) {
        let of = || beds.iter().filter(|f| f.own == own && f.bed.is_some_and(|b| b.0 == kind));
        let off = |f: &Finding| f.bed.map_or(0.0, |b| b.1);
        let Some(worst) = of().max_by(|a, b| off(a).total_cmp(&off(b))) else { continue };
        let (n, at) = (of().count(), worst.cell.unwrap_or_default());
        let first = if n == 1 { "" } else { "the worst " };
        let what = crate::tool::beds::words(kind).1[usize::from(n > 1)];
        let then = if kind == Kind::River { "lists them" } else { "puts it right" };
        let text = format!("{n} {what} ({first}by {:.1} m at {}, {}): Bed the tiles... {then}", off(worst), at.0, at.1);
        out.push(Finding { text, key: format!("ground {kind:?}"), ..worst.clone() });
    }

    out
}

fn eq(k: [f32; 3], c: [u8; 4]) -> bool {
    k[0] == f32::from(c[0]) && k[1] == f32::from(c[1]) && k[2] == f32::from(c[2])
}

/// A layer's colours that `known` does not take: (colour, cells, first cell).
fn unknown_colours(l: &wce_terrain::cells::CellLayer, known: impl Fn([u8; 4]) -> bool) -> Vec<([u8; 4], usize, (i32, i32))> {
    let mut out = vec![];
    for (i, n) in l.histogram() {
        let c = l.palette()[usize::from(i)];
        if known(c) {
            continue;
        }

        let first = l.cells().iter().position(|&k| k == i).unwrap_or(0) as u32;
        out.push((c, n, ((first % l.width()) as i32, (first / l.width()) as i32)));
    }

    out
}

/// A campaign map's tiles the armies' movement does not follow.
fn movement(d: &Subject, out: &mut Vec<Finding>) {
    use wce_terrain_io::attila::movement::Kind;
    let (Some(movement), Some(l)) = (&d.movement, d.model.as_ref().and_then(|m| m.layer(&LayerRole::TileMap)).map(|l| l.get())) else {
        return;
    };
    let db = &d.db;
    let kinds: Vec<Kind> = l
        .palette()
        .iter()
        .map(|c| {
            let id = db.id_of_colour([c[0], c[1], c[2]]);
            let tile = if id & wce_tile::battle_map::tile_db::SET_BIT == 0 { db.tile_from_id(id).filter(|_| id != 0) } else { None };
            let set = tile.map_or_else(|| db.set_from_id(id), |t| db.tiles[t].set);
            set.map_or(Kind::Either, |s| Kind::of_set(&db.sets[s].name))
        })
        .collect();
    let cells: Vec<Kind> = l.cells().iter().map(|&i| kinds[usize::from(i)]).collect();
    for f in movement.disagreements(l.width(), l.height(), &cells) {
        let what = match f.kind {
            Kind::Ground => "ground painted where the armies' map has sea: ships sail over it",
            Kind::Sea | Kind::Coast => "sea or coast painted where the armies' map has land: armies walk on it",
            Kind::Road | Kind::Either => "road painted where the armies' map has none: it gives no speed",
        };
        let text = format!("{what} ({} cells, the first at {}, {})", f.cells, f.at.0, f.at.1);
        out.push(Finding::new(Severity::Warning, text, Some((f.at.0 as i32, f.at.1 as i32))));
    }

    for (hexes, at) in movement.bare_roads(l.width(), l.height(), &cells) {
        let text = format!("a road of the armies' map with no road painted ({hexes} hexes, one at {}, {})", at.0, at.1);
        out.push(Finding::new(Severity::Warning, text, Some((at.0 as i32, at.1 as i32))));
    }
}

/// The checks of a map.
pub(crate) fn check(d: &Subject, from: &Sources) -> Vec<Finding> {
    let mut out = vec![];
    let (db, roots) = (&*d.db, &from.roots[..]);
    let packs = from.files.as_deref().map(crate::game_tiles::GameTiles::read);
    let Some(m) = &d.model else {
        out.push(Finding::new(Severity::Warning, "a map of the game's packs: only a kit map is checked".to_owned(), None));
        return out;
    };

    // Colours that name nothing: the fill leaves those cells empty.
    if let Some(l) = m.layer(&LayerRole::TileMap) {
        let known = |c: [u8; 4]| {
            c[..3] == [0, 0, 0]
                || db.sets.iter().any(|s| eq(s.colour, c))
                || db.tiles.iter().any(|t| eq(t.colour, c) || t.variations.iter().any(|v| eq(v.colour, c)))
        };

        for (c, n, at) in unknown_colours(l.get(), known) {
            let text = format!(
                "tile map: colour {}, {}, {} is no tile set, tile or variation of the database ({n} cells, the first at {}, {})",
                c[0], c[1], c[2], at.0, at.1
            );
            out.push(Finding::new(Severity::Error, text, Some(at)).about(format!("tile map colour {c:?}")));
        }
    }

    movement(d, &mut out);
    for (region, fault) in d.hexes.iter().flat_map(|h| zone::faults(h)) {
        let text = format!("the town of {region}: {}. In the game the cards of its buildings stay blank", fault.reason());
        out.push(Finding::new(Severity::Error, text, None));
    }

    // (A pack map's empty cells have none.)
    if let Some(l) = m.layer(&LayerRole::Climate) {
        for (c, n, at) in unknown_colours(l.get(), |c| (m.built && c[..3] == [0; 3]) || db.climates.iter().any(|k| eq(k.colour, c))) {
            let text = format!(
                "climates: colour {}, {}, {} is no climate of the database ({n} cells, the first at {}, {}): its tiles take the first",
                c[0], c[1], c[2], at.0, at.1
            );
            out.push(Finding::new(Severity::Warning, text, Some(at)).about(format!("climate colour {c:?}")));
        }
    }

    // Cells the fill found no tile for.
    for msg in &d.fill_messages {
        let at = msg.rsplit(' ').next().and_then(|p| p.split_once('x')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
        out.push(Finding::new(Severity::Error, format!("the fill: {msg} (no tile of the painted set fits there)"), at));
    }

    // Explicit tiles the database does not know, or off the map; lines BOB does not read.
    if let Some(x) = &m.explicit {
        for n in x.get().bad_lines() {
            let text = format!("explicit_tiles.txt line {n} is no x,y,tile,rotation (an empty last line too): BOB's Tilemap fails on it");
            out.push(Finding::new(Severity::Error, text, None));
        }

        for t in x.get().tiles() {
            let wrong = match crate::explicit_tiles::tile_size(db, &t.path) {
                None => "not in the tile database (BOB skips it)",
                Some(s) => {
                    let r = crate::explicit_tiles::rect(t, s);
                    let inside = r[0] >= 0 && r[1] >= 0 && r[2] <= i64::from(d.placed.width) && r[3] <= i64::from(d.placed.height);
                    if inside {
                        continue;
                    }
                    "reaches off the map"
                }
            };
            let text = format!("explicit tile {} at {}, {}: {wrong}", t.path, t.x, t.y);
            out.push(Finding::new(Severity::Error, text, Some((t.x, t.y))));
        }
    }

    // Deployment zones of no BCA.
    if let Some(p) = m.project.as_ref().map(|p| p.get()) {
        for z in p.with_component("ECDeploymentZone") {
            let under_bca = p.parent_of(z.id).and_then(|b| p.entity(b)).is_some_and(|b| p.component(b, "ECBattleCatchmentArea").is_some());
            if !under_bca {
                let text =
                    format!("deployment zone {} ({:x}) belongs to no battle catchment area: BOB writes no deployment of it", z.name, z.id);
                out.push(Finding::new(Severity::Warning, text, None));
            }
        }
    }

    // The ground under the tiles.
    if let Some(field) = m.lf(LfRole::Land).filter(|_| d.battle && !m.built) {
        for b in Beds::find(db, &d.placed, field.get(), roots).list {
            let mut f = Finding::new(Severity::Warning, format!("ground {:?} {:?}", b.kind, b.cells), Some(b.centre()));
            f.bed = Some((b.kind, b.off));
            out.push(f);
        }
    }

    // The battles fought here.
    if let Some(files) = from.files.as_deref().filter(|_| d.battle) {
        let none = Battles::default();
        let battles = match &from.battles {
            Ok(b) => &**b,
            Err(e) => {
                let text = format!("the campaign's settlements and the custom battles are not checked: {e}");
                out.push(Finding::new(Severity::Warning, text, None));
                &none
            }
        };
        let nogo = m.layer(&LayerRole::NoGo).map(|l| l.get());
        if nogo.is_none() && !m.built && !battles.settlements.is_empty() {
            let text = "no no-go map (nogo.dds): the game has no place for the campaign's open field and sea battles (the No-go map chip, on the viewport's left)";
            out.push(Finding::new(Severity::Warning, text.to_owned(), None).about("no nogo".to_owned()));
        }
        let field =
            Field { db, placed: &d.placed, areas: &d.areas(), rules: d.rules.as_deref(), nogo, files, upgrades: from.upgrades.as_deref() };
        out.extend(field.check(battles).into_iter().map(Finding::from));
    }

    // Tiles in no pack: a hole in game. Tiles in no kit: the packs' copy is drawn (a pack map's own are its packs').
    let mut used: BTreeMap<(std::sync::Arc<str>, std::sync::Arc<str>), (usize, (i32, i32))> = BTreeMap::new();
    for p in d.placed.placements.iter().filter(|_| !m.built) {
        used.entry((p.location.clone(), p.variation.clone())).or_insert((0, (p.x, p.y))).0 += 1;
    }

    for ((loc, var), (n, at)) in used {
        if packs.as_ref().is_some_and(|p| !p.has(&loc, &var)) {
            let text = format!(
                "{loc}\\{var} ({n} placements, the first at {}, {}): not in the packs, so the game shows a hole: export the tile to a mod \
                 pack and choose that pack",
                at.0, at.1
            );
            out.push(Finding::new(Severity::Warning, text, Some(at)).about(format!("no pack {loc} {var}")));
        } else if !wce_tile::sources::serves(roots, &loc, &var) {
            let text = format!(
                "{loc}\\{var} ({n} placements, the first at {}, {}): its folder is in no kit (the packs' copy is drawn, if a pack has it)",
                at.0, at.1
            );
            out.push(Finding::new(Severity::Warning, text, Some(at)).about(format!("no kit {loc} {var}")));
        }
    }

    out.sort_by_key(|f| f.severity);
    out
}

#[cfg(test)]
#[path = "validate_test.rs"]
mod tests;
