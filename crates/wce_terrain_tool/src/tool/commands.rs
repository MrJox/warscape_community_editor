//! The Terrain tool's console commands (`terrain_*`), what scripts drive it with.

use super::*;

mod armies;
mod campaign;
mod edit;
mod factions;
mod lords;
mod probe;
mod scene;
mod settlements;
mod show;
mod trees;

/// The tool made active, for a command.
pub(super) fn with_terrain(e: &mut Editor, f: impl FnOnce(&mut TerrainTool, &mut Editor) -> CommandResult) -> CommandResult {
    e.with_tool::<TerrainTool, _>(f).unwrap_or_else(|| CommandResult::fail("the terrain tool is not available"))
}

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    show::register(c);
    trees::register(c);
    probe::register(c);
    edit::register(c);
    campaign::register(c);
    armies::register(c);
    scene::register(c);
    settlements::register(c);
    factions::register(c);
    lords::register(c);
}
