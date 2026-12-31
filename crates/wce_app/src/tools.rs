//! The registered tools: each one behind its Cargo feature (see Cargo.toml).

use wce_editor::Tool;

/// Every tool built in, in the switcher's order (Ctrl+1 is the first).
#[allow(clippy::vec_init_then_push, reason = "each push is behind its tool's feature: vec![] can't hold them")]
pub fn all_tools() -> Vec<Box<dyn Tool>> {
    #[allow(unused_mut, reason = "a build without any editor feature")]
    let mut tools: Vec<Box<dyn Tool>> = vec![];

    #[cfg(feature = "weather")]
    tools.push(Box::new(wce_weather_tool::WeatherTool::default()));

    #[cfg(feature = "vfx")]
    tools.push(Box::new(wce_vfx_tool::VfxTool::default()));

    #[cfg(feature = "prefab")]
    tools.push(Box::new(wce_tile_tool::PrefabTool::default()));

    #[cfg(feature = "tile")]
    tools.push(Box::new(wce_tile_tool::TileTool::default()));

    #[cfg(feature = "terrain")]
    tools.push(Box::new(wce_terrain_tool::TerrainTool::default()));

    #[cfg(feature = "ui")]
    tools.push(Box::new(wce_ui_tool::UiTool::default()));

    #[cfg(feature = "audio")]
    tools.push(Box::new(wce_audio_tool::AudioTool::default()));

    #[cfg(feature = "unit")]
    tools.push(Box::new(wce_unit_tool::UnitTool::default()));

    #[cfg(feature = "cinematic")]
    tools.push(Box::new(wce_cinematic_tool::CinematicTool::default()));

    #[cfg(feature = "placeholders")]
    tools.extend(placeholders());

    tools
}

/// The future tools: none at present (every editor is a feature of its own).
#[cfg(feature = "placeholders")]
fn placeholders() -> Vec<Box<dyn Tool>> {
    vec![]
}

#[cfg(test)]
mod tests {
    use wce_foundation::game::GameProfile;

    /// The features a feature of Cargo.toml turns on: an editor's feature has its tool's id.
    fn features(name: &str) -> Vec<&'static str> {
        let start = format!("{name} = [");
        let line = include_str!("../Cargo.toml").lines().find_map(|l| l.strip_prefix(&start)).expect("the feature");
        line.trim_end_matches(']').split(',').map(|f| f.trim().trim_matches('"')).collect()
    }

    #[test]
    fn a_release_shows_only_finished_editors() {
        // What ships, game by game: changed here only on purpose.
        let shipped: [(&str, &[&str]); 3] = [
            ("attila", &["weather", "prefab", "tile", "ui", "audio", "cinematic", "unit"]),
            ("rome_2", &["weather", "prefab", "tile", "ui", "audio", "cinematic", "unit"]),
            ("thrones_of_britannia", &["weather", "prefab", "tile", "ui", "audio", "cinematic", "unit"]),
        ];
        let release = features("release");
        assert!(!release.contains(&"unfinished"), "a release hides the unfinished editors");
        let shown = GameProfile::offered(release.iter().copied(), false)
            .into_iter()
            .map(|game| (game.key, release.iter().copied().filter(|id| game.shows_tool(id, false)).collect::<Vec<_>>()))
            .collect::<Vec<_>>();
        assert_eq!(shown, shipped.map(|(game, tools)| (game, tools.to_vec())));
    }

    #[test]
    fn the_three_kingdoms_unit_viewer_is_available_in_development_builds_only() {
        let game = GameProfile::THREE_KINGDOMS;
        assert!(game.shows_tool("unit", true));
        assert!(!game.shows_tool("unit", false));
    }

    #[test]
    fn a_development_build_offers_every_game() {
        let all = features("default");
        assert!(all.contains(&"unfinished"));
        assert_eq!(GameProfile::offered(all.iter().copied(), true), GameProfile::ALL);
        for game in GameProfile::ALL {
            for (id, _) in game.tools {
                assert!(all.contains(id), "{} lists {id}, which is no editor", game.key);
            }
        }
    }

    #[test]
    fn a_game_without_a_renderer_shows_only_the_weather_tool() {
        for game in GameProfile::ALL.iter().filter(|g| !g.features.rendering) {
            assert!(game.tools.iter().all(|(id, _)| *id == "weather"), "{} has {:?}: the others need a scene", game.key, game.tools);
        }
    }
}
