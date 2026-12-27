//! A campaign map's source, `map.hex` (the hexes the Assembly Kit's map editor and CAIME paint: regions, ground types, climates, roads,
//! rivers, town slots...), and the files the game loads that are built from it.
//!
//! - [`map_hex`]: the file itself, read and written byte for byte;
//! - [`map_data`]: `map_data.esf`, built as Attila's Assembly Kit builds it;
//! - [`mod@pathfinding`]: `pathfinding.ppd`, what armies and fleets move by;
//! - [`trade_curves`]: `trade_routes.ptd`, the trade routes' lines;
//! - [`import`]: a `map.hex` from a `map_data.esf`, for the maps whose source was not released.
//!
//! Ported from CAIME, the Campaign Map Toolkit (see THIRD_PARTY.md), with its authors' permission: each file names what it comes from.

pub mod areas;
pub mod connectivity;
pub mod grid;
pub mod ground;
pub mod import;
pub mod map_data;
pub mod map_hex;
pub mod movement_costs;
pub mod pathfinding;
pub mod road_segments;
pub mod settlements;
pub mod trade_curves;
pub mod trade_network;
