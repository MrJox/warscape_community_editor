//! The maps there are to open, by where they come from: the projects, each Assembly Kit, the game's packs (as the Tile tool's Tiles panel
//! lists its tiles). The list starts at the projects' when they have any map.

use super::*;

/// Where a map is opened from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MapOrigin {
    /// The projects folder: a kit-layout map (`raw_data`), or a built map's saved copy (`working_data`).
    Project,

    /// An Assembly Kit, by its `raw_data`.
    Kit(PathBuf),

    /// The game's packs, the chosen mods' among them.
    Game,
}

/// The maps of one place.
struct Place {
    origin: MapOrigin,
    label: String,

    /// By their names in the tool (`campaigns/<map>`, `<map> (game files)`), and as they are shown.
    maps: Vec<String>,
    shown: Vec<String>,
    chosen: i32,
}

#[derive(Default)]
pub(super) struct MapList {
    places: Vec<Place>,
    place: usize,

    /// The packs' maps, for the packs mounted.
    game: Option<(u64, Vec<String>)>,

    /// When the folders were last looked at (a save makes a project; a kit is added in the settings).
    read: Option<std::time::Instant>,

    /// The shown map the list was last set to.
    followed: DocumentId,
}

/// How long the list stands before the folders are looked at again.
const FRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// A map as the list shows it: without the mark of the packs' maps, the game's own campaign by its folder.
pub(super) fn map_shown(name: &str, game_dir: &str) -> String {
    if name == wce_map_view::maps::GAME_MAP {
        return game_dir.rsplit('/').next().unwrap_or(game_dir).to_owned();
    }

    name.strip_suffix(wce_map_view::maps::GAME_FILES).unwrap_or(name).to_owned()
}

/// The built maps the projects have a copy of (`working_data/terrain/battles|campaigns/<map>`), as the packs' maps are named. `battles`: a
/// game without kit maps, whose battle maps are edited so.
fn built_projects(working: &Path, battles: bool) -> Vec<String> {
    let mut out = vec![];
    for (kind, prefix) in [("battles", ""), ("campaigns", CAMPAIGN)].into_iter().filter(|k| battles || k.0 == "campaigns") {
        let maps = std::fs::read_dir(working.join("terrain").join(kind)).into_iter().flatten().flatten();
        out.extend(
            maps.filter(|m| m.path().join(BUILT_LF).is_file())
                .map(|m| format!("{prefix}{}{}", m.file_name().to_string_lossy(), wce_map_view::maps::GAME_FILES)),
        );
    }

    out.sort();
    out
}

impl MapList {
    /// Looks at the folders and the packs again, when that is some time ago (`now`: in any case).
    pub(super) fn refresh(&mut self, e: &Editor, now: bool) {
        let mount = e.files().map_or(0, |f| f.mount_id());
        let stands = self.game.as_ref().is_some_and(|g| g.0 == mount) && self.read.is_some_and(|t| t.elapsed() < FRESH);
        if stands && !now {
            return;
        }

        self.read = Some(std::time::Instant::now());
        if self.game.as_ref().is_none_or(|g| g.0 != mount) {
            let maps = e.files().map(|f| {
                let mut maps = game_maps(f.as_ref(), e.game().campaign_battle_map, !e.game().features.kit_tiles);
                maps.extend(wce_map_view::maps::game_campaign_maps(f.as_ref()));
                maps
            });
            self.game = Some((mount, maps.unwrap_or_default()));
        }

        let projects = e.settings_ref().kit_projects_dir();
        let raw = projects.join("raw_data");
        let kit = |r: &Path| -> Vec<String> { kit_maps(r).into_iter().chain(kit_campaign_maps(r)).collect() };
        let own: Vec<String> =
            kit(&raw).into_iter().chain(built_projects(&projects.join("working_data"), !e.game().features.kit_tiles)).collect();
        let mut found = vec![(MapOrigin::Project, "projects".to_owned(), own)];
        for r in kit_roots(e).into_iter().filter(|r| *r != raw) {
            let maps = kit(&r);
            found.push((MapOrigin::Kit(r.clone()), format!("kit: {}", kit_name(&r)), maps));
        }

        found.push((MapOrigin::Game, "game packs".to_owned(), self.game.as_ref().map(|g| g.1.clone()).unwrap_or_default()));

        let was = self.places.get(self.place).map(|p| p.origin.clone());
        let game_dir = e.game().campaign_battle_map;
        let old = std::mem::take(&mut self.places);
        for (origin, label, maps) in found {
            let before = old.iter().find(|p| p.origin == origin).and_then(|p| p.maps.get(p.chosen as usize));
            let chosen = before.and_then(|b| maps.iter().position(|m| m == b)).unwrap_or(0) as i32;
            let shown = maps.iter().map(|m| map_shown(m, game_dir)).collect();
            self.places.push(Place { origin, label, maps, shown, chosen });
        }

        // The place chosen stays; at first, and when it is gone: the first with a map, the projects before all.
        let kept = was.and_then(|o| self.places.iter().position(|p| p.origin == o));
        self.place = kept.or_else(|| self.places.iter().position(|p| !p.maps.is_empty())).unwrap_or(0);
    }

    /// The maps with where each is from (`<map>  [project]`), for the scripts.
    pub(super) fn labels(&self) -> Vec<String> {
        let source = |p: &Place| match p.origin {
            MapOrigin::Project => "project".to_owned(),
            MapOrigin::Kit(_) => p.label.clone(),
            MapOrigin::Game => "game files".to_owned(),
        };
        self.places.iter().flat_map(|p| p.shown.iter().map(move |m| format!("{m}  [{}]", source(p)))).collect()
    }

    /// The combos' choice.
    pub(super) fn chosen(&self) -> Option<(String, MapOrigin)> {
        let p = self.places.get(self.place)?;
        Some((p.maps.get(p.chosen as usize)?.clone(), p.origin.clone()))
    }

    /// A map by the name a script gives (with or without the packs' mark), in a place, or in the first that has it.
    pub(super) fn find(&self, name: &str, place: Option<&str>) -> Option<(String, MapOrigin)> {
        let packs = format!("{name}{}", wce_map_view::maps::GAME_FILES);
        self.places
            .iter()
            .filter(|p| match place {
                Some("project") => p.origin == MapOrigin::Project,
                Some("kit") => matches!(p.origin, MapOrigin::Kit(_)),
                Some("game") => p.origin == MapOrigin::Game,
                _ => true,
            })
            .find_map(|p| {
                let at = p.maps.iter().position(|m| m == name || *m == packs).or_else(|| p.shown.iter().position(|m| m == name))?;
                Some((p.maps[at].clone(), p.origin.clone()))
            })
    }

    /// The first Assembly Kit with a kit-layout map.
    pub(super) fn kit_with(&self, name: &str) -> Option<PathBuf> {
        self.places.iter().find_map(|p| match &p.origin {
            MapOrigin::Kit(raw) if p.maps.iter().any(|m| m == name) => Some(raw.clone()),
            _ => None,
        })
    }

    /// The combos show the map opened (and where it is from) until another is chosen in them.
    pub(super) fn follow(&mut self, id: DocumentId, d: Option<&MapDocument>) {
        if self.followed == id {
            return;
        }

        self.followed = id;
        let Some(d) = d else { return };
        let origin = origin_of(d);
        if let Some(i) = self.places.iter().position(|p| p.origin == origin)
            && let Some(at) = self.places[i].maps.iter().position(|m| *m == d.name)
        {
            self.place = i;
            self.places[i].chosen = at as i32;
        }
    }

    /// Another place chosen: the same map is chosen there when it has it, else the one chosen there before.
    fn go_to(&mut self, place: usize) {
        let map = self.places.get(self.place).and_then(|p| p.shown.get(p.chosen as usize)).cloned();
        self.place = place;
        if let (Some(p), Some(map)) = (self.places.get_mut(place), map)
            && let Some(at) = p.shown.iter().position(|m| *m == map)
        {
            p.chosen = at as i32;
        }
    }

    /// The two combos: where from, then which map. `width`: the second one's.
    pub(super) fn draw(&mut self, width: f32) {
        let labels: Vec<String> = self.places.iter().map(|p| format!("{} ({})", p.label, p.maps.len())).collect();
        let mut place = self.place as i32;
        gui::set_next_item_width(-1.0);
        if gui::combo("##mapsource", &mut place, &labels.iter().map(String::as_str).collect::<Vec<_>>()) {
            self.go_to(place.max(0) as usize);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Where the maps listed come from: the projects, an Assembly Kit, or the game's packs (the chosen mods' too).");
        }

        gui::set_next_item_width(width);
        if let Some(p) = self.places.get_mut(self.place) {
            gui::combo("##map", &mut p.chosen, &p.shown.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }

    /// Why the chosen place lists nothing.
    pub(super) fn empty_note(&self) -> Option<&'static str> {
        let p = self.places.get(self.place).filter(|p| p.maps.is_empty())?;
        Some(match p.origin {
            MapOrigin::Project => "No map in the projects yet: open one of an Assembly Kit's or of the game's packs, and save it.",
            MapOrigin::Kit(_) => "This Assembly Kit has no maps.",
            MapOrigin::Game => "The game's packs have no maps, or are not mounted (Settings > Game).",
        })
    }
}

/// Where a document's map was opened from, the projects' once it is saved.
pub(super) fn origin_of(d: &MapDocument) -> MapOrigin {
    match &d.source {
        _ if d.from_project => MapOrigin::Project,
        // `<raw_data>/terrain/battles/<map>`.
        MapSource::Kit(dir) => dir.ancestors().nth(3).map_or(MapOrigin::Project, |raw| MapOrigin::Kit(raw.to_path_buf())),
        MapSource::Packs(_) => MapOrigin::Game,
    }
}
