//! What a model is, from its path, and how far the game reduces such models (medians of 7,591 vanilla ones: docs/plans/lod_generation.md).

/// A kind of model, with its own guideline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    Skin,
    Clothes,
    Armour,
    Helmet,
    Hair,
    Cloak,
    Shield,
    Weapon,
    Accessory,
    Animal,
    Building,
    ShipPart,
    Siege,
    Artillery,
    #[default]
    Other,
}

impl Kind {
    pub const ALL: [Kind; 15] = [
        Kind::Skin,
        Kind::Clothes,
        Kind::Armour,
        Kind::Helmet,
        Kind::Hair,
        Kind::Cloak,
        Kind::Shield,
        Kind::Weapon,
        Kind::Accessory,
        Kind::Animal,
        Kind::Building,
        Kind::ShipPart,
        Kind::Siege,
        Kind::Artillery,
        Kind::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Skin => "Head and skin",
            Kind::Clothes => "Clothes",
            Kind::Armour => "Armour",
            Kind::Helmet => "Helmet",
            Kind::Hair => "Hair, beard",
            Kind::Cloak => "Cloak",
            Kind::Shield => "Shield",
            Kind::Weapon => "Weapon",
            Kind::Accessory => "Accessory",
            Kind::Animal => "Animal",
            Kind::Building => "Building",
            Kind::ShipPart => "Ship part",
            Kind::Siege => "Siege vehicle",
            Kind::Artillery => "Artillery",
            Kind::Other => "Prop, other",
        }
    }

    pub fn of(path: &str) -> Self {
        let path = path.replace('\\', "/").to_lowercase();
        let has = |names: &[&str]| names.iter().any(|n| path.contains(n));
        if let Some(rest) = path.strip_prefix("variantmeshes/_variantmodels/") {
            let mut folders = rest.split('/');
            let (whose, part) = (folders.next().unwrap_or_default(), folders.next().unwrap_or_default());
            return match (whose, part) {
                ("ships", _) => Kind::ShipPart,
                ("horse" | "camel" | "elephant" | "dog", _) => Kind::Animal,
                (_, "skin") => Kind::Skin,
                (_, "hair_beards") => Kind::Hair,
                (_, "helmets" | "crests") => Kind::Helmet,
                (_, "tunics" | "trousers" | "leg" | "bracers") => Kind::Clothes,
                (_, "armour" | "shoulders") => Kind::Armour,
                (_, "cloak") => Kind::Cloak,
                (_, "weapons") => Kind::Weapon,
                (_, "shield" | "bosses") => Kind::Shield,
                (_, "accessories") => Kind::Accessory,
                _ if has(&["artillery", "onager", "ballista"]) => Kind::Artillery,
                _ => Kind::Other,
            };
        }

        if has(&["artillery", "onager", "ballista", "catapult", "scorpion", "mangonel"]) {
            Kind::Artillery
        } else if path.starts_with("rigidmodels/naval") {
            Kind::ShipPart
        } else if has(&["siege_tower", "ladder", "tortoise", "mantlet", "battering_ram"]) {
            Kind::Siege
        } else if path.starts_with("rigidmodels/buildings") {
            Kind::Building
        } else {
            Kind::Other
        }
    }

    /// The share of LOD 0's triangles at LOD 1, 2, ...: as many LODs as the game gives such models.
    pub fn shares(self) -> &'static [f32] {
        match self {
            Kind::Skin => &[0.73, 0.52, 0.21],
            Kind::Clothes => &[0.70, 0.36, 0.17],
            Kind::Armour => &[0.66, 0.34, 0.16],
            Kind::Helmet => &[0.58, 0.23, 0.09],
            Kind::Hair => &[0.64, 0.35, 0.23],
            Kind::Cloak => &[0.53, 0.19, 0.08],
            Kind::Shield => &[0.54, 0.21, 0.09],
            Kind::Weapon => &[0.51, 0.21, 0.10],
            Kind::Accessory => &[0.70, 0.20, 0.11],
            Kind::Animal => &[0.71, 0.39, 0.26],
            Kind::Building => &[0.64, 0.33, 0.13, 0.05],
            Kind::ShipPart => &[0.77, 0.59, 0.35, 0.10],
            Kind::Siege | Kind::Artillery => &[0.70, 0.38, 0.13],
            Kind::Other => &[0.60, 0.30, 0.12],
        }
    }

    /// Patches less open than this are inner faces. In 461 vanilla models CA's LOD 3 drops 50 to 99 % of the area below it and 5 to 40 % of
    /// that above, with the break at 0.5 (clothes) and 0.6 (armour, helmets; a
    /// helmet's 0.6 would take the inside of its cheek guards). Of the other kinds, only what is as good as sealed in goes.
    pub(crate) fn inner_cutoff(self) -> f32 {
        match self {
            Kind::Clothes | Kind::Cloak => 0.5,
            Kind::Armour => 0.6,
            Kind::Helmet => 0.45,
            _ => 0.1,
        }
    }

    /// Without its inner faces what is worn may differ from the whole model by this much (outline and holes, %), seen level from its sides:
    /// more, and what went was no inner face. An armhole or a visor shows some lining from the side, and the wearer fills it; a helmet's
    /// cheek guards stand free. None: of all else, nothing seen from anywhere may go.
    pub(crate) fn inner_limits(self) -> Option<(f32, f32)> {
        match self {
            Kind::Clothes | Kind::Armour | Kind::Cloak => Some((3.0, 10.0)),
            Kind::Helmet => Some((1.0, 5.0)),
            _ => None,
        }
    }

    /// It stands on the ground, and nobody sees it from below.
    pub(crate) fn stands(self) -> bool {
        matches!(self, Kind::Building | Kind::ShipPart | Kind::Siege | Kind::Artillery | Kind::Other)
    }

    /// It also stays where it is: no wheels that turn or ramps that open.
    pub(crate) fn stands_still(self) -> bool {
        self.stands() && !matches!(self, Kind::Siege | Kind::Artillery)
    }

    /// Whether the far LODs are made by what they look like from a distance. Not what bends or is worn: a face hidden at rest shows in motion.
    pub(crate) fn by_pictures(self) -> bool {
        self.stands() || matches!(self, Kind::Shield | Kind::Weapon | Kind::Accessory)
    }

    /// The first LOD whose inner faces (caps, linings, rooms) go.
    pub fn inner_faces_from(self) -> usize {
        2
    }
}
