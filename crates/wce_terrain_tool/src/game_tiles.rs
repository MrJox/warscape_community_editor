//! Which battle and campaign tiles the game has: those with files in the packs. A map's export names its tiles and carries none, so the
//! game draws a hole where it names one the packs lack.

use std::collections::HashSet;
use std::path::PathBuf;

use wce_tile::battle_map::tile_db::TileDatabase;
use wce_vfs::files::Files;

pub(crate) struct GameTiles(HashSet<String>);

impl GameTiles {
    pub(crate) fn read(files: &dyn Files) -> Self {
        Self(files.list("terrain/tiles/", "").into_iter().filter_map(|f| f.rsplit_once('/').map(|(folder, _)| folder.to_owned())).collect())
    }

    pub(crate) fn has(&self, location: &str, variation: &str) -> bool {
        self.0.contains(&wce_vfs::normalize(&format!("{location}/{variation}")))
    }

    /// The database without the variations that have no files anywhere, neither in the packs nor in a kit (`roots`), and how many they were:
    /// what is left when a generated or copied tile's folder is deleted and its entry stays. The fill would draw them at random.
    pub(crate) fn without_orphans(&self, db: TileDatabase, roots: &[PathBuf]) -> (TileDatabase, usize) {
        let mut gone = 0;
        let mut tiles = db.tiles.clone();
        tiles.retain_mut(|t| {
            let had = t.variations.len();
            let location = &t.location;
            t.variations.retain(|v| self.has(location, &v.location) || wce_tile::sources::serves(roots, location, &v.location));
            gone += had - t.variations.len();
            had == 0 || !t.variations.is_empty()
        });

        if gone == 0 { (db, 0) } else { (db.with_tiles(tiles), gone) }
    }
}
