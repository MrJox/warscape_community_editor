//! A building's rows in the game's database, each in a table file of its own: `battlefield_buildings` version 19, `models_building`
//! version 3 (Attila's).

use super::BuildingSettings;

/// A table file with one row.
struct Row(Vec<u8>);

impl Row {
    fn new(version: u32) -> Self {
        let mut out = vec![0xfc, 0xfd, 0xfe, 0xff];
        out.extend(version.to_le_bytes());
        out.push(1);
        out.extend(1u32.to_le_bytes());
        Self(out)
    }

    fn text(mut self, s: &str) -> Self {
        self.0.extend((s.len() as u16).to_le_bytes());
        self.0.extend(s.as_bytes());
        self
    }

    fn maybe(mut self, s: Option<&str>) -> Self {
        let s = s.filter(|s| !s.is_empty());
        self.0.push(u8::from(s.is_some()));
        if let Some(s) = s { self.text(s) } else { self }
    }

    fn int(mut self, v: i32) -> Self {
        self.0.extend(v.to_le_bytes());
        self
    }

    fn float(mut self, v: f32) -> Self {
        self.0.extend(v.to_le_bytes());
        self
    }

    fn flag(mut self, v: bool) -> Self {
        self.0.push(u8::from(v));
        self
    }

    /// A line list, which starts with its own count.
    fn list(mut self, b: &[u8]) -> Self {
        self.0.extend(b);
        self
    }
}

/// The path of the building's file of a table.
pub fn path(table: &str, key: &str) -> String {
    format!("db/{table}_tables/wce_building_{key}")
}

/// What the building is in battle.
pub fn battlefield_buildings(key: &str, s: &BuildingSettings, height_map: bool) -> Vec<u8> {
    let row = Row::new(19).text(key).text(&s.category).text(key).text(&s.sound).int(s.hit_points).maybe(s.gun_type.as_deref());

    // Its name on the screen, none for an ordinary one; how hot it gets before it burns; the radar's icon; shown in the public TEd; how
    // easily shots go through a fort wall; how damage takes it down.
    let name = (s.category != "generic").then_some(s.category.as_str());
    let row = row.maybe(name).int(100).maybe(None).flag(false).int(0).flag(s.collision_3d).maybe(None);
    let row = row.flag(s.joiner).flag(s.auxiliary).float(1.0).flag(height_map).flag(s.can_burn);

    // How soldiers see past it; another folder for its gore.
    row.text("basic").maybe(None).0
}

/// Where its files are, and the lines soldiers stand and ladders dock on.
pub fn models_building(key: &str, folder: Option<&str>, ef_lines: &[u8], docking_lines: &[u8]) -> Vec<u8> {
    let logic = format!("buildings\\{key}\\{key}_tech.cs2.parsed");
    Row::new(3).maybe(folder).text(key).text(&logic).int(1).list(ef_lines).list(docking_lines).0
}
