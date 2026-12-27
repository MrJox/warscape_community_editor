//! A campaign map as the game has it, opened as its source, and the files of its folder made again for a changed one.
//!
//! What a change left alone stays as the game's files have it: the lines of borders and trade routes, and the lookup images' pixels.
//! `hlp_data.esf` (the AI's ways between the regions' areas) stays the game's: moved towns and roads leave the areas as they were.

use std::sync::Arc;

use super::super::borders::decode_pbd;
use super::super::esf::MAP_DATA;
use super::super::pathfinding::Pathfinding;
use super::super::start::CampaignSource;
use super::super::trade_routes::decode_ptd;
use super::map_data::{Contents, Earlier, MapModel, Theatre};
use super::map_hex::MapHex;
use super::movement_costs::Costs;
use super::{border_lines, import, import_routes, lookup, pathfinding, trade_curves};

const PATHFINDING: &str = "pathfinding.ppd";
const TRADE_ROUTES: &str = "trade_routes.ptd";
const BORDERS: &str = "display/borders/borders.pbd";

/// A map of the game (or of a mod) as its files have it.
pub struct GameMap {
    /// Its folder's name in `campaign_maps`.
    pub name: String,
    pub hex: Arc<MapHex>,
    pub theatre: Theatre,
    earlier: Earlier,
    date: u32,
    costs: Costs,
    routes: Vec<u8>,
    borders: Vec<u8>,

    /// The lookup images, by their file names.
    lookups: Vec<(String, Vec<u8>)>,
}

impl GameMap {
    /// Opens a map, `campaign` the one whose roads it has.
    ///
    /// # Errors
    ///
    /// A file is missing or isn't Attila's.
    pub fn open(source: &CampaignSource, map: &str, campaign: &str) -> Result<Self, String> {
        let contents = Contents::read(&source.map_file(map, MAP_DATA)?)?;
        let mut hex = import::import(&contents, map);
        let levels = Pathfinding::read(&source.map_file(map, PATHFINDING)?)?.restrictions;
        import_routes::paint_restrictions(&mut hex, &levels)?;
        let routes = source.map_file(map, TRADE_ROUTES)?;
        import_routes::paint_trade_routes(&mut hex, &decode_ptd(&routes)?)?;

        let folder = format!("campaign_maps/{map}/");
        let lookups = source.files.list(&folder, ".tga").into_iter().filter_map(|p| {
            let name = p.get(folder.len()..)?.to_owned();
            let is_lookup = name.ends_with("_lookup.tga") || name.ends_with("_lookup_minimap.tga");
            is_lookup.then(|| source.map_file(map, &name).map(|bytes| (name, bytes)))
        });
        Ok(Self {
            name: map.to_owned(),
            hex: Arc::new(hex),
            earlier: contents.earlier(),
            theatre: contents.theatre,
            date: contents.date,
            costs: costs(source, campaign),
            routes,
            borders: source.map_file(map, BORDERS)?,
            lookups: lookups.collect::<Result<_, _>>()?,
        })
    }

    /// Whether all the slots of a region's town stand on its main one's hexes (The Dawnless Days' towns).
    #[must_use]
    pub fn is_stacked(&self, region: &str) -> bool {
        self.earlier.stacked.contains_key(region)
    }

    /// What is worked out from a changed map's hexes: its areas, its settlements.
    ///
    /// # Errors
    ///
    /// A hex without a region.
    pub fn model<'a>(&self, hex: &'a MapHex) -> Result<MapModel<'a>, String> {
        MapModel::new(hex, self.theatre.max_x, &self.earlier)
    }

    /// The files of a changed map that the editor's view reads, as [`Self::files`]'.
    ///
    /// # Errors
    ///
    /// As [`Self::files`].
    pub fn view_files(&self, after: &MapHex) -> Result<Vec<(String, Vec<u8>)>, String> {
        if *after == *self.hex {
            return Ok(Vec::new());
        }

        let before = &*self.hex;
        let (data, (routes, borders)) = rayon::join(
            || self.model(after)?.build(&self.theatre, self.date),
            || {
                rayon::join(
                    || trade_curves::rebuild(&decode_ptd(&self.routes)?, before, after),
                    || border_lines::rebuild(&decode_pbd(&self.borders)?, before, after),
                )
            },
        );
        let out = vec![(MAP_DATA, data?), (TRADE_ROUTES, routes?.encode()), (BORDERS, borders?.encode())];
        Ok(out.into_iter().map(|(path, bytes)| (self.path(path), bytes)).collect())
    }

    fn path(&self, file: &str) -> String {
        format!("campaign_maps/{}/{file}", self.name)
    }

    /// The files of a changed map by their paths in the packs; none for the map as it was.
    ///
    /// # Errors
    ///
    /// The map can't be built: the reason, as a mapper can mend it.
    pub fn files(&self, after: &MapHex) -> Result<Vec<(String, Vec<u8>)>, String> {
        if *after == *self.hex {
            return Ok(Vec::new());
        }

        let before = &*self.hex;
        let ((data, ways), (routes, (borders, lookups))) = rayon::join(
            || rayon::join(|| self.model(after)?.build(&self.theatre, self.date), || pathfinding::build(after, &self.costs)),
            || {
                rayon::join(
                    || trade_curves::rebuild(&decode_ptd(&self.routes)?, before, after),
                    || {
                        rayon::join(
                            || border_lines::rebuild(&decode_pbd(&self.borders)?, before, after),
                            || {
                                let paint = |(name, tga): &(String, Vec<u8>)| {
                                    let out = lookup::repaint(tga, before, after).map_err(|e| format!("{name}: {e}"))?;
                                    Ok((name.clone(), out))
                                };
                                self.lookups.iter().map(paint).collect::<Result<Vec<_>, String>>()
                            },
                        )
                    },
                )
            },
        );
        let mut out = vec![
            (MAP_DATA.to_owned(), data?),
            (PATHFINDING.to_owned(), ways?),
            (TRADE_ROUTES.to_owned(), routes?.encode()),
            (BORDERS.to_owned(), borders?.encode()),
        ];
        out.extend(lookups?);
        out.iter_mut().for_each(|(path, _)| *path = self.path(path));
        Ok(out)
    }
}

/// The db's movement costs.
fn costs(source: &CampaignSource, campaign: &str) -> Costs {
    let cost = |r: &wce_vfs::db::Row| r.get("movement_cost").and_then(|c| c.parse().ok());
    let roads = source.rows("campaign_map_roads_tables");
    Costs {
        grounds: source.rows("campaign_ground_types_tables").iter().filter_map(|r| Some((r.get("type")?.clone(), cost(r)?))).collect(),
        best_road: roads.iter().rfind(|r| r.get("campaign").is_some_and(|c| c.eq_ignore_ascii_case(campaign))).and_then(cost),
    }
}
