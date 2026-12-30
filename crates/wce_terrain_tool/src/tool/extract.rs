//! A battle map of the packs made into a project (`attila::from_packs`): its sources written into the projects' kit layout, over what they
//! have of it.

use wce_terrain_io::attila::from_packs::{SOURCE, Source, digest, sources};

use super::*;

/// What is extracted, and where to.
pub(super) struct Extract {
    /// The map's folder in the packs.
    pub(super) folder: String,

    /// The projects' `raw_data`.
    pub(super) raw: PathBuf,

    /// The kits' `raw_data` folders, for what the packs lack.
    pub(super) kits: Vec<PathBuf>,
}

impl Extract {
    /// Writes the project of the map `name` (its images in the colours of `db`): beside the maps first, then in place of the project there
    /// is, so that a failure leaves that as it was.
    pub(super) fn run(&self, name: &str, files: &dyn Files, db: &TileDatabase) -> Result<(), String> {
        let prefix = format!("{}/", self.folder);
        let mut folder = std::collections::BTreeMap::new();
        for p in files.list(&prefix, "") {
            // The normals stay the game's: an export makes them again where the heights change.
            if !p[prefix.len()..].starts_with("normals/") {
                folder.insert(p[prefix.len()..].to_owned(), wce_tile_model::Blob::Bytes(Arc::from(files.read(&p)?)));
            }
        }

        let packs = wce_terrain_io::MapFiles { folder, ..Default::default() };
        let cultures = wce_terrain::locations::culture_colours(&battle_upgrades(&self.kits, Some(files), true));
        let made = sources(name, &packs, db, &cultures).map_err(|e| e.to_string())?;
        for n in &made.notes {
            log::info(format!("terrain extract {name}: {n}"));
        }

        let source = Source {
            folder: self.folder.clone(),
            pack: files.source(&format!("{prefix}tile_map.tiles")).map(|s| s.1).unwrap_or_default(),
            digest: digest(&packs).map_err(|e| e.to_string())?,
            ..Default::default()
        }
        .with_colours_of(db);

        let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        let work = self.raw.join("terrain/.wce_extract");
        let (new, old) = (work.join(format!("{name}.new")), work.join(format!("{name}.old")));
        for d in [&new, &old] {
            if d.is_dir() {
                std::fs::remove_dir_all(d).map_err(|e| fail(d, e))?;
            }
        }

        std::fs::create_dir_all(&new).map_err(|e| fail(&new, e))?;
        for (k, b) in &made.files.folder {
            let to = new.join(k);
            std::fs::write(&to, b.bytes().map_err(|e| e.to_string())?).map_err(|e| fail(&to, e))?;
        }

        std::fs::write(new.join(SOURCE), source.write()).map_err(|e| fail(&new, e))?;
        let dir = kit_map_dir(&self.raw, name);
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| fail(parent, e))?;
        }

        let replaces = dir.is_dir();
        if replaces {
            std::fs::rename(&dir, &old).map_err(|e| fail(&dir, e))?;
        }

        if let Err(e) = std::fs::rename(&new, &dir) {
            if replaces {
                std::fs::rename(&old, &dir).map_err(|e| format!("{}; the project is in {}", fail(&dir, e), old.display()))?;
            }

            return Err(fail(&dir, e));
        }

        if let Err(e) = std::fs::remove_dir_all(&work) {
            log::warn(format!("terrain extract {name}: {}: {e}", work.display()));
        }

        log::info(format!("terrain extract {name}: {} files into {}", made.files.folder.len() + 1, dir.display()));
        Ok(())
    }
}

/// The battle `tile_upgrades.xml` (the settlements' cultures and sizes): the kits' first, else the packs'; a map made from the packs goes
/// by theirs (`packs_first`: a mod's cultures are not the kit's).
pub(crate) fn battle_upgrades(kits: &[PathBuf], files: Option<&dyn Files>, packs_first: bool) -> Vec<u8> {
    const PATH: &str = "terrain/tiles/battle/tile_upgrades.xml";
    let kit = || wce_tile::sources::first_file(kits, PATH).and_then(|p| std::fs::read(p).ok());
    let packs = || files.and_then(|f| f.read(PATH).ok());
    let found = if packs_first { packs().or_else(kit) } else { kit().or_else(packs) };
    found.unwrap_or_else(|| {
        log::warn(format!("terrain: no kit or pack has {PATH}"));
        vec![]
    })
}
