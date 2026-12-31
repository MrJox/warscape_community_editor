//! A campaign map's source, `map.hex` (the hexes the Assembly Kit's map editor and CAIME paint: regions, ground types, climates, roads,
//! rivers, town slots...), and the files the game loads that are built from it.
//!
//! - [`map_hex`]: the file itself, read and written byte for byte;
//! - [`map_data`]: `map_data.esf`, built as Attila's Assembly Kit builds it;
//! - [`mod@pathfinding`]: `pathfinding.ppd`, what armies and fleets move by;
//! - [`ai_ways`]: `hlp_data.esf`, the ways between the regions' areas the AI plans over;
//! - [`trade_curves`]: `trade_routes.ptd`, the trade routes' lines;
//! - [`border_lines`]: `borders.pbd`, the lines the borders are drawn along; [`lookup`]: the images that say which region is where;
//! - [`import`] and [`import_routes`]: a `map.hex` from the game's files, for the maps whose source was not released;
//! - [`edits`]: a town, its slots or its port moved, and regions' borders; [`founding`]: regions with their towns made and taken away;
//! - [`game_files`]: all of it together, a game's map opened as its source and a changed one's files.
//!
//! Ported from CAIME, the Campaign Map Toolkit (see THIRD_PARTY.md), with its authors' permission: each file names what it comes from.
//! [`ai_ways`] is not in CAIME: it follows what the game does.

pub mod ai_ways;
pub mod areas;
pub mod border_lines;
pub mod connectivity;
pub mod edits;
pub mod founding;
pub mod game_files;
pub mod ground;
pub mod import;
pub mod import_routes;
pub mod lookup;
pub mod map_data;
pub mod movement_costs;
pub mod pathfinding;
pub mod road_segments;
pub mod settlements;
pub mod trade_curves;
pub mod trade_network;
pub mod zone;

pub use wce_terrain::{hex_grid as grid, map_hex};
