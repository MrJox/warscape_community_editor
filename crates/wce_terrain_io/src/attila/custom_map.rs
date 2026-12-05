//! A custom battle map of one tile: the built files of `terrain/battles/<key>/` (docs/re/custom_battle_maps.md, the form that loads and
//! plays in game, 2026-12-05) for a tile that is in no tile map, written by the map build's writers ([`super::build`]):
//!
//! - [`CELLS`] x [`CELLS`] cells, the tile's variation at `CELLS / 2 - size / 2` (the origin the game's preview gives a battle on a tile,
//!   `FUN_1181e380`; TEd's maps alike), rotation 0, an explicit tile; every other cell empty;
//! - flat land LF at [`LF_ZERO`] (TEd's maps), [`LF_PER_CELL`] samples a cell; the sea LF at [`LF_ZERO`] too when the tile has a sea
//!   (TEd's maps, and the one tested in game), else at [`SEA_LF_NONE`], its lowest (not seen in game);
//! - `locations.blm` without battle locations (the climate table from `environment_map.xml`) and its masks.
//!
//! Not seen in game: the empty cells (the map tested in game had TEd's filler around the tile).

use wce_terrain::locations::MaskInputs;
use wce_terrain::paged::PagedU16;
use wce_tile::battle_map::fill::MapImages;
use wce_tile::battle_map::tile_db::{Tile, TileDatabase};

use super::build::{battle_lf_files, locations_files, sea_lf_file, tile_map_files};

/// Cells a side of the map.
pub const CELLS: u32 = 64;

/// LF samples a cell (TEd's maps: 256 x 256 for 64 x 64 cells).
pub const LF_PER_CELL: u32 = 4;

/// The LF sample of TEd's maps, land and sea alike: `436 / 65535 * 3000 - 20`, 0 m by the battle LF's formula (docs/re/battle_maps.md).
pub const LF_ZERO: u16 = 436;

/// The sea LF of a map without a sea: the lowest sample, the sea as far down as the field reaches. Not seen in game.
pub const SEA_LF_NONE: u16 = 0;

/// What the map is made of.
pub struct CustomMap<'a> {
    /// The battle tile database's tile sets and climates (its tiles are not used).
    pub db: &'a TileDatabase,

    /// The tile, as the database reads its entry, and the variation the map shows.
    pub tile: Tile,
    pub variation: &'a str,

    /// The climate of the map's cells: a climate of `db`; `None`: the database's first (no climate map).
    pub climate: Option<&'a str>,

    /// The kit's `warscape_asset_variation_db/environment_map.xml` (the climate table of `locations.blm`); empty: no environments.
    pub environment_map: &'a [u8],

    /// Whether the map has the sea at 0 m (the tile's `has_sea`): its sea LF at [`LF_ZERO`], else at [`SEA_LF_NONE`].
    pub sea: bool,
}

/// The tile's origin cell along a side of `cells` (the game's `0x20 - (cells >> 1)`).
fn origin(cells: u32) -> u32 {
    CELLS / 2 - cells / 2
}

/// The map's files (path under the map's folder, bytes) and the fill's messages.
///
/// # Errors
///
/// The tile has not got the variation, has no size or is larger than the map, the climate is not one of the database's, the tile was not
/// placed, or `locations.blm` can't be written.
pub fn build(m: &CustomMap) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
    let tile = &m.tile;
    if !tile.variations.iter().any(|v| v.location == m.variation) {
        return Err(format!("{} has no variation {}", tile.location, m.variation));
    }

    let (tw, th) = (u32::try_from(tile.width).unwrap_or(0), u32::try_from(tile.height).unwrap_or(0));
    if tw == 0 || th == 0 || tw > CELLS || th > CELLS {
        return Err(format!("{} is {tw} x {th} cells: a custom battle map holds a tile of 1 to {CELLS} cells a side", tile.location));
    }

    let climate = match m.climate {
        None => None,
        Some(name) => {
            let c = m.db.climates.iter().find(|c| c.name == name).ok_or_else(|| format!("the tile database has no climate {name}"))?;
            Some(c.colour.map(|v| v as u8))
        }
    };

    let db = m.db.with_tiles(vec![tile.clone()]);
    let cells = (CELLS * CELLS) as usize;
    let empty = vec![[0u8; 3]; cells];
    let climate_map = climate.map(|c| vec![c; cells]);
    let wanted = format!("{}\\{}", tile.location, m.variation);
    let explicit = format!("{},{},{wanted},0\n", origin(tw), origin(th));
    let lf_side = CELLS * LF_PER_CELL;
    let lf = vec![LF_ZERO; (lf_side * lf_side) as usize];
    let images = MapImages {
        width: CELLS,
        height: CELLS,
        tile_map: &empty,
        climate_map: climate_map.as_deref(),
        explicit_tiles: Some(&explicit),
        lf: None,
        lf_u16: Some((&lf, lf_side, lf_side)),
        campaign: false,
    };

    let (mut files, tile_map, messages) = tile_map_files(&db, &images);
    if tile_map.names != [wanted.clone()] {
        return Err(format!("the map's tiles are {:?}, not {wanted} alone ({})", tile_map.names, messages.join("; ")));
    }

    let field = PagedU16::filled(lf_side, lf_side, LF_ZERO);
    files.extend(battle_lf_files(&field, (CELLS, CELLS)));
    let sea = PagedU16::filled(lf_side, lf_side, if m.sea { LF_ZERO } else { SEA_LF_NONE });
    files.push(sea_lf_file(&sea));
    let no_images = MaskInputs { snow: None, culture: None, culture_colours: vec![], nogo: None, seasons: [None, None, None, None] };
    files.extend(locations_files(&db, &tile_map, None, m.environment_map, &no_images).map_err(|e| e.to_string())?);
    Ok((files, messages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_tile::battle_map::tile_db::{Climate, TileSet, Variation};
    use wce_tile::battle_map::tile_list::TileList;
    use wce_tile::battle_map::tile_map::TileMap;

    fn db() -> TileDatabase {
        TileDatabase {
            sets: vec![TileSet {
                name: "plains".into(),
                colour: [90.0, 118.0, 71.0],
                link_as_set: String::new(),
                linking_tile: String::new(),
                shared_geometry: String::new(),
                also_place_tile_set: String::new(),
                id: 0,
            }],
            climates: vec![
                Climate { name: "default".into(), colour: [0.0, 0.0, 0.0] },
                Climate { name: "ROME_Continental".into(), colour: [0.0, 255.0, 0.0] },
            ],
            tiles: vec![],
        }
    }

    fn tile(w: i32, h: i32) -> Tile {
        Tile {
            location: "terrain\\tiles\\battle\\plains\\hill".into(),
            set: Some(0),
            width: w,
            height: h,
            colour: [1.0, 2.0, 3.0],
            mask: vec![],
            random_rotatable: true,
            encampable: true,
            variations: ["aa", "bb"].map(|v| Variation { location: v.into(), colour: [0.0; 3], barbarian: false }).into(),
            links: vec![],
            link_targets: vec![],
            id: 0,
        }
    }

    fn file<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
        &files.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name}")).1
    }

    fn u16_at(b: &[u8], i: usize) -> u16 {
        u16::from_le_bytes([b[2 * i], b[2 * i + 1]])
    }

    /// The tile's variation at the game's origin, every other cell empty, flat LF, the ten files of the form that plays.
    #[test]
    fn a_tile_alone_at_the_centre() {
        let db = db();
        let m =
            CustomMap { db: &db, tile: tile(10, 8), variation: "bb", climate: Some("ROME_Continental"), environment_map: b"", sea: true };
        let (files, _) = build(&m).unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        let expected = [
            "tile_map.index",
            "tile_map.tiles",
            "terrain.tile_list",
            "lf_height_map.dds",
            "lf_height_map.data",
            "lf_sea_height_map.dds",
            "locations.blm",
            "locations.blm.mask0",
            "locations.blm.mask1",
        ];
        assert_eq!(names, expected);

        let map = TileMap::parse(file(&files, "tile_map.index"), file(&files, "tile_map.tiles")).unwrap();
        assert_eq!((map.width, map.height), (64, 64));
        assert_eq!(map.names, ["terrain\\tiles\\battle\\plains\\hill\\bb"]);
        let cell = |x: u32, y: u32| map.layers[0][(y * 64 + x) as usize];
        assert!(cell(27, 28).index > 0, "the origin: (32 - 10 / 2, 32 - 8 / 2)");
        assert_eq!(cell(27, 28).climate, 1);
        assert!(cell(36, 35).index < 0, "the tile's last cell points to its origin");
        assert_eq!(cell(26, 28).index, 0, "left of the tile: empty");
        assert_eq!(cell(37, 28).index, 0, "right of the tile: empty");
        assert_eq!(cell(0, 0).index, 0);

        let list = TileList::parse(file(&files, "terrain.tile_list")).unwrap();
        assert_eq!(list.battle_size, [64, 64]);
        for name in ["lf_height_map.dds", "lf_sea_height_map.dds"] {
            let b = file(&files, name);
            let level0 = &b[128..128 + 256 * 256 * 2];
            assert!((0..256 * 256).all(|i| u16_at(level0, i) == LF_ZERO), "{name}");
        }

        let mask0 = file(&files, "locations.blm.mask0");
        assert_eq!(mask0.len(), 64 * 64 * 2);
        assert_eq!(u16_at(mask0, 0), 0x100, "an empty cell: no tile");
        assert_eq!(u16_at(mask0, 28 * 64 + 27), 0x11, "the tile: climate 1, encampable");
        assert_eq!(&file(&files, "locations.blm")[..4], b"BLMF");
    }

    /// Without a sea: the land as with one, the sea LF at its lowest.
    #[test]
    fn no_sea_lowers_only_the_sea_lf() {
        let db = db();
        let with = |sea: bool| {
            let m = CustomMap { db: &db, tile: tile(8, 8), variation: "aa", climate: None, environment_map: b"", sea };
            build(&m).unwrap().0
        };
        let (a, b) = (with(true), with(false));
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.0, y.0);
            if x.0 != "lf_sea_height_map.dds" {
                assert_eq!(x.1, y.1, "{}", x.0);
            }
        }

        let sea = file(&b, "lf_sea_height_map.dds");
        assert!((0..256 * 256).all(|i| u16_at(&sea[128..], i) == SEA_LF_NONE));
    }

    /// The game's origin for an odd size: `32 - (cells >> 1)`.
    #[test]
    fn odd_sizes_round_as_the_game() {
        assert_eq!((origin(8), origin(9), origin(10), origin(1), origin(64)), (28, 28, 27, 32, 0));
    }

    #[test]
    fn refusals() {
        let db = db();
        let m = |t: Tile, v: &'static str, c: Option<&'static str>| (t, v, c);
        for (t, v, c, why) in [
            (m(tile(8, 8), "zz", None), "no variation zz"),
            (m(tile(65, 8), "aa", None), "1 to 64 cells"),
            (m(tile(8, 8), "aa", Some("ROME_Nowhere")), "no climate ROME_Nowhere"),
        ]
        .map(|((t, v, c), why)| (t, v, c, why))
        {
            let e = build(&CustomMap { db: &db, tile: t, variation: v, climate: c, environment_map: b"", sea: true }).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }
}
