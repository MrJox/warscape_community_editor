//! How the map is shown, as chips over the viewport: at the top left, where the Tile tool has the tile's look, a campaign map's season,
//! climate stage, weather and borders; at the top right, what is drawn and how far, and what the map has. They edit nothing.

use wce_editor::chips::{chip, end_chip_popup};
use wce_tool_ui::pills::{ChipValue, pill, popup_chip, top_left, value_chip};

use super::campaign::BATTLE_WEATHERS;
use super::*;
use crate::layout_view::LayoutView;
use crate::rows;

const SEASONS: [(&str, &str); 4] = [("sp", "spring"), ("su", "summer"), ("au", "autumn"), ("wi", "winter")];

/// The popups' width: their rows are a label and a control over the rest.
const POPUP_WIDTH: f32 = 340.0;

/// A popup's title, and its width.
fn title(name: &str) {
    gui::text_disabled(name);
    gui::dummy(gui::v2(POPUP_WIDTH, 0.0));
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The number at the end of a season's file of a climate stage (`europe_su3.lighting`, `snow_mask_su3.dds`): the season and the stage.
fn stage_of(path: &str) -> Option<(&'static str, u32)> {
    let stem = file_name(path).rsplit_once('.')?.0;
    let name = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let season = SEASONS.iter().find(|s| name.ends_with(&format!("_{}", s.0)))?.0;
    Some((season, stem[name.len()..].parse().ok()?))
}

impl TerrainTool {
    pub(super) fn draw_view_chips(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        if self.shown == 0 || e.docs.find_as::<MapDocument>(self.shown).is_none() {
            self.view_chips_width = 0.0;
            return;
        }

        if self.campaign_shown(e) {
            let mut width = self.look_chips_width;
            pill("##lookchips", top_left(e, origin, size, width), &mut width, || {
                self.season_chip(e);
                self.stage_chip(e);
                self.weather_chip(e);
                self.borders_chip(e);
                gui::new_line();
            });
            self.look_chips_width = width;
        } else {
            let mut width = self.look_chips_width;
            pill("##lookchips", top_left(e, origin, size, width), &mut width, || {
                self.weather_chip(e);
                gui::new_line();
            });
            self.look_chips_width = width;
        }

        let mut width = self.view_chips_width;
        e.viewport.tool_chips_width = width;
        let at = gui::v2(origin.x + size.x - e.viewport.chips_width - 12.0 - width, origin.y + e.viewport.chips_top);
        pill("##mapviewchips", at, &mut width, || {
            self.ground_chip(e);
            self.marks_chip(e);
            self.distance_chip(e);
            if popup_chip(false, icons::INFO, "mapinfo", "The map: what it has, and what of it is drawn and in memory") {
                title("The map");
                self.draw_status(e);
                end_chip_popup();
            }
            gui::new_line();
        });
        self.view_chips_width = width;
    }

    fn season_chip(&mut self, e: &mut Editor) {
        let name = SEASONS.iter().find(|s| s.0 == self.season).map_or("", |s| s.1);
        let tip = format!(
            "Season: {name}\nThe campaign map's season in the view: the ground's textures, the snow, the trees and the lighting. The view \
             only.\nClick: change it."
        );
        let values = || {
            let value = |s: &(&str, &str)| ChipValue { label: s.1.to_owned(), current: s.0 == self.season, enabled: true, tip: "" };
            SEASONS.iter().map(value).collect()
        };
        if let Some(k) = value_chip(false, icons::LEAF, "season", &tip, "Season", values) {
            self.set_season(e, SEASONS[k].0);
        }
    }

    /// The climate stages a map has files of, by season: the lighting's and the snow masks'.
    fn stages(e: &Editor, d: &MapDocument) -> Vec<(&'static str, u32)> {
        let (MapKind::Campaign, name) = map_kind(&d.name) else { return vec![] };
        let Some(files) = e.files() else { return vec![] };
        let dir = format!("terrain/campaigns/{name}/");
        let snow = files.list(&format!("{dir}snow_mask_"), ".dds");
        let mut v: Vec<_> = files.list(&format!("{dir}lighting/"), ".lighting").iter().chain(&snow).filter_map(|f| stage_of(f)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn stage_chip(&mut self, e: &mut Editor) {
        let now = self.stage(e);
        let tip = format!(
            "Climate change: stage {now}\nThe campaign's climate stage (0 at its start; Attila's darkening world raises it): the snow and the \
             lighting have files of each. The view only.\nClick: change it."
        );
        let values = || {
            let stages = e.docs.find_as::<MapDocument>(self.shown).map(|d| Self::stages(e, d)).unwrap_or_default();
            let most = stages.iter().map(|s| s.1).max().unwrap_or(0).max(now);
            (0..=most)
                .map(|n| {
                    let enabled = n == 0 || stages.contains(&(self.season.as_str(), n));
                    let tip = if enabled { "" } else { "The map has no snow and no lighting of its own for this stage in this season." };
                    let label = if n == 0 { "stage 0 (as a campaign starts)".to_owned() } else { format!("stage {n}") };
                    ChipValue { label, current: n == now, enabled, tip }
                })
                .collect()
        };
        if let Some(k) = value_chip(self.climate_stage.is_some(), icons::CLOUD_FOG, "cc", &tip, "Climate change", values) {
            self.set_climate_stage(e, Some(k as u32));
        }
    }

    fn weather_chip(&mut self, e: &mut Editor) {
        let file = self.weather.clone();
        let campaign = self.campaign_shown(e);
        let (tip, automatic) = if campaign {
            let tip = format!(
                "Lit by {}\nClick: the map's lighting files, or the map's own way (each of its lighting areas over its global lighting, \
                 blended at the camera, as the game does). The view only.",
                file.as_deref().map_or("the map's lighting areas", file_name)
            );
            (tip, "Automatic: the map's lighting areas")
        } else {
            let lit = e.weather_preview().map_or("the default light", file_name);
            let tip = format!(
                "Weather: {lit}\nClick: the game's battle weathers. The view's, and Launch in game's unless its setup names another; the map's \
                 files have none."
            );
            (tip, "Automatic: a dry day of the map's climate")
        };
        let mut pick = None;
        if popup_chip(file.is_some(), icons::CLOUD_SUN, "campaignweather", &tip) {
            title("Weather");
            if gui::selectable(automatic, file.is_none(), 0) {
                pick = Some(None);
            }

            // The files at the camera, with their weights.
            if file.is_none()
                && let Some(l) = &self.lighting
            {
                for (name, w) in l.readout(e) {
                    gui::text_disabled(&format!("{:>3.0} %  {name}", w * 100.0));
                }
            }

            let mut weathers = e.docs.find_as::<MapDocument>(self.shown).map(|d| Self::view_weathers(e, d)).unwrap_or_default();
            if !campaign {
                // As the game's fog is: from high up it is all there is to see.
                let mut fog = e.viewport.fog > 0.0;
                let tip = "The weather's fog, as the game has it. Off: a wide view of the map isn't lost in it. The view only; the Camera \
                           chip has how much of it is drawn";
                if rows::switch("Fog", tip, &mut fog) {
                    e.viewport.fog = if fog { 1.0 } else { 0.0 };
                }

                let filter = self.view_filters.get_mut("battle_weather");
                gui::set_next_item_width(POPUP_WIDTH);
                gui::input_text("##battle_weather", Some("filter: a climate, au, night, rain..."), filter, 128, 0);
                let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
                weathers.retain(|w| wce_editor::pickers::matches(w, &words));
            }

            gui::begin_child("weathers", gui::v2(POPUP_WIDTH, 260.0), gui::CHILD_BORDERS, 0);
            for f in &weathers {
                let name = if campaign { file_name(f) } else { f.trim_start_matches(BATTLE_WEATHERS).trim_end_matches(".environment") };
                if gui::selectable(&format!("{name}##{f}"), file.as_deref() == Some(f), 0) {
                    pick = Some(Some(f.clone()));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(f);
                }
            }

            gui::end_child();
            end_chip_popup();
        }

        if let Some(f) = file.filter(|f| e.can_open(f)) {
            let tip = "Edit it in the Weather tool: the map follows the edits; Save writes the file into the project.";
            if chip(false, icons::PENCIL, "editcampaignweather", tip) {
                let opened = e.open_path(&f, true, true);
                let failed = opened.is_err();
                e.status(&opened.unwrap_or_else(|m| m), failed);
            }

            gui::same_line_touching();
        }

        if let Some(weather) = pick {
            self.set_weather(e, weather);
        }
    }

    /// The borders' faction (their colours are the diplomacy's towards it: own, allied, at war, neutral, rebels), and its fog of war.
    fn borders_chip(&mut self, e: &mut Editor) {
        if self.lines.factions.is_empty() {
            return;
        }

        let lists = self.armies.lists.clone();
        let name = |key: &str| {
            let name = lists.game.faction_name(key);
            if name == key { name } else { format!("{name}  {key}") }
        };
        let now = self.lines.faction.clone().unwrap_or_default();
        let fogged = self.lines.fog_on;
        let tip = format!(
            "Borders as {} sees them{}\nClick: the faction the borders are drawn for, and its fog of war. The view only.",
            name(&now),
            if fogged { ", with its fog of war" } else { "" }
        );
        if !popup_chip(fogged, icons::FLAG, "borders", &tip) {
            return;
        }

        title("Borders");
        let row = styled::row(
            "Seen by",
            "The borders are drawn for this faction, as the game draws the player's: its own orange, allies blue, at war red, neutral grey, \
             rebels black (the diplomacy at the start)",
        );
        let items = || {
            let item =
                |f: &wce_terrain_io::attila::diplomacy::FactionInfo| wce_editor::pickers::Item { key: f.key.clone(), name: name(&f.key) };
            let mut items: Vec<_> = self.lines.factions.iter().map(item).collect();
            items.sort_by_key(|i| i.name.to_lowercase());
            items
        };
        let picked = crate::armies_ui::picker(&mut self.view_filters, "borders_faction", &name(&now), items, row.width);
        let mut fog = fogged;
        rows::switch(
            "Fog of war",
            "What the faction sees on the campaign's first turn: hidden land dark, explored land darkened, the rest lit. Off: all revealed",
            &mut fog,
        );
        end_chip_popup();
        let picked = picked.filter(|p| *p != now);
        if picked.is_none() && fog == fogged {
            return;
        }

        self.lines.fog_on = fog;
        self.lines.faction = Some(picked.unwrap_or(now));
        if let Some(map) = e.docs.find_as::<MapDocument>(self.shown).map(|d| map_kind(&d.name).1.to_owned()) {
            let faction = self.lines.faction.clone();
            self.lines.start(e, self.shown, &map, faction);
        }
    }

    /// What of the ground is shown: the start's roads and farmland, the painted trees, the layout guide.
    fn ground_chip(&mut self, e: &mut Editor) {
        let roads = e.docs.find_as::<MapDocument>(self.shown).filter(|d| d.view_roads.is_some()).map(|d| d.roads_at_start);
        let layout = LayoutView::has(e, self.shown);
        let forest = e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.forest().is_some());
        if roads.is_none() && !layout && !forest {
            return;
        }

        let tip = "Ground: the roads and farmland, the painted trees, the layout guide";
        if !popup_chip(layout && self.layout.on || !self.props.forest_shown, icons::LAYERS, "mapground", tip) {
            return;
        }

        title("Ground");
        let mut again = false;
        if let Some(mut on) = roads {
            let tip = "The road and farmland tiles as a new campaign starts: each road at the level its regions' buildings give it. The farmland \
                       is one possible start: the game sows it by chance in every new campaign. Off: the kit's tiles. The view only: the map's \
                       files keep the kit's tiles";
            again = rows::switch("Roads and farmland at the start", tip, &mut on);
            if again && let Some(d) = e.docs.find_as_mut::<MapDocument>(self.shown) {
                d.roads_at_start = on;
            }
        }

        if forest {
            let tip = "The woods of the Trees layer. The view only: the map keeps them";
            rows::switch("Painted trees", tip, &mut self.props.forest_shown);
        }

        if layout {
            self.layout.draw_controls();
        }

        end_chip_popup();
        if again {
            self.start_view(e, self.shown);
        }
    }

    fn marks_chip(&mut self, e: &Editor) {
        let marked = e.docs.find_as::<MapDocument>(self.shown).filter(|d| d.project().is_some());
        let campaign = marked.map(|d| d.terry_frame.y_from_lf);
        if campaign.is_none() && !self.has_battle_towns() {
            return;
        }

        if popup_chip(false, icons::MAP_PIN, "mapmarks", "Marks: which of the things placed have one on the ground") {
            title("Marks");
            if let Some(campaign) = campaign {
                self.terry.draw_marks(campaign);
            }

            self.draw_battle_town_switch();
            end_chip_popup();
        }
    }

    fn distance_chip(&mut self, e: &Editor) {
        let tip = format!(
            "Distances: how far from the camera things are drawn{}",
            if self.rings.follow { "" } else { "\nWhat is drawn stays where it is" }
        );
        if !popup_chip(!self.rings.follow, icons::TELESCOPE, "mapdistances", &tip) {
            return;
        }

        title("Distances, in map cells");
        let mut rings = false;
        for (label, tip, value, most) in [
            ("Full detail", "Everything the tiles hold", &mut self.rings.near, 128),
            ("Buildings", "The tiles' ground and buildings", &mut self.rings.mid, 512),
            ("Tile ground", "The tiles' ground alone", &mut self.rings.ground, 1024),
            ("Far ground", "The map's heights without its tiles", &mut self.rings.far, 1024),
        ] {
            rings |= rows::int(label, tip, value, 1, most);
        }

        if rings {
            self.rings_edited[usize::from(self.rings_campaign)] = true;
            self.view.set_rings(&self.rings);
        }

        if self.view.far_view() > self.rings.far {
            gui::text_disabled(&format!("far ground to the camera's view: {} cells", self.view.far_view()));
        }

        let whole = e
            .docs
            .find_as::<MapDocument>(self.shown)
            .map_or(GAME_FAR_PLANE * 4.0, |d| (d.placed.width.max(d.placed.height) as f32 * CELL as f32).max(GAME_FAR_PLANE));
        rows::float("View distance", "How far the camera sees", &mut self.rings.view_distance, GAME_FAR_PLANE, whole, "%.0f");
        rows::switch("Follow the camera", "Off: what is drawn stays where it is", &mut self.rings.follow);
        end_chip_popup();
    }
}

#[cfg(test)]
mod tests {
    use super::stage_of;

    #[test]
    fn a_stages_files_are_told_by_their_names() {
        assert_eq!(stage_of("terrain/campaigns/m/lighting/europe_su3.lighting"), Some(("su", 3)));
        assert_eq!(stage_of("terrain/campaigns/m/snow_mask_wi12.dds"), Some(("wi", 12)));
        assert_eq!(stage_of("terrain/campaigns/m/snow_mask_wi.dds"), None);
        assert_eq!(stage_of("terrain/campaigns/m/lighting/area2.lighting"), None);
    }
}
