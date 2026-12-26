//! The Inspector of an .environment / .lighting file: its settings grouped by what they do (sun, ambient light, sky, fog, exposure, ...)
//! instead of by the XML element they sit in, each with a tooltip. The sections list every setting the game reads, not only the ones the file
//! holds: a setting the file lacks shows the value the viewport assumes (dim) and is written into the file when it is edited. Attributes of
//! these elements that no section lists follow under "Other attributes". Each cloud layer lists its cloud shapes (`CLOUD`) and their sprites
//! (`CLOUD_ELEMENT`); a missing element can be added; an edited row has a revert button and the Changes section lists every edit; the
//! elements the game ignores are listed apart. A filter row narrows the rows to those whose name has its text.
//!
//! Warhammer III writes another format, `<environment_file>` (`<lighting_file>`): the same Inspector with that format's sections
//! (`environment_file_sections`), which shows only what the file holds, as what the game assumes for the rest is not known.

use std::collections::HashMap;

use wce_editor_core::document::Document;
use wce_editor_core::inspector::{Inspector, SketchSquare, SketchTone};
use wce_formats::env_value::{EnvValue, NumStyle, ValueKind, format_value, parse_value};
use wce_formats::xml_doc::{decode_entities, encode_entities};
use wce_foundation::log;
use wce_foundation::math::Float3;
use wce_scene::environment::{EnvironmentParams, SUN_TEXTURES, attila_sun_texture, is_component_format};

use crate::environment_file_sections;
use crate::xml_file_document::{Op, XmlFileDocument, edit_array};

/// How a setting is edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,

    /// A float, or an integer the file may write either way.
    Number,

    /// A whole number (a count, an index).
    Int,

    /// `rgb(r,g,b)`.
    Colour,

    /// `argb(r,g,b,a)` (the files list r, g, b, a).
    ColourA,

    /// A child element named as the setting, the channels in its `r`, `g` and `b` attributes (an `<environment_file>`'s colours).
    ColourElement,

    /// `variance(a,b)`.
    Pair,

    Text,

    /// The name of a weather definition: a combo box of the definitions when the caller gives them, else text.
    Definition,

    /// A whole number picked from a list: the value is the index of its entry.
    Choice(&'static [&'static str]),

    /// Three numbers in three attributes named `<attr><suffix>`: one row of three boxes.
    Trio([&'static str; 3]),
}

/// One setting of a section.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The element it sits in.
    pub elem: &'static str,

    /// The attribute (the common start of the three attributes of a `Trio`).
    pub attr: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub tip: &'static str,
}

/// A group of settings with one effect.
#[derive(Debug)]
pub struct Section {
    pub title: &'static str,
    pub fields: &'static [Field],

    /// One block per element of the fields' element (a file holds several cloud planes) instead of one for the first.
    pub each_element: bool,
}

pub(crate) const fn f(elem: &'static str, attr: &'static str, label: &'static str, kind: Kind, tip: &'static str) -> Field {
    Field { elem, attr, label, kind, tip }
}

pub(crate) const RGB: Kind = Kind::Trio(["_r", "_g", "_b"]);
pub(crate) const RGB_LONG: Kind = Kind::Trio(["_red", "_green", "_blue"]);

pub static SECTIONS: &[Section] = &[
    Section {
        title: "Sun",
        each_element: false,
        fields: &[
            f(
                "LIGHTING",
                "sun_direction_azimuth",
                "azimuth (\u{b0})",
                Kind::Number,
                "Where the sun is, in degrees turned from the map's +Z axis towards +X. Shadows fall the opposite way.",
            ),
            f(
                "LIGHTING",
                "sun_direction_elevation",
                "elevation (\u{b0})",
                Kind::Number,
                "Height of the sun above the horizon in degrees: 0 on the horizon, 90 straight overhead.",
            ),
            f(
                "LIGHTING",
                "sun_colour",
                "sun_colour",
                Kind::Colour,
                "Colour of the direct sunlight. Stored as seen on screen; the game converts it to linear light.",
            ),
            f(
                "LIGHTING",
                "sun_colour_scale",
                "sun_colour_scale",
                Kind::Number,
                "Brightness of the sunlight (HDR multiplier of sun_colour). Also scales the sky when cubemap_sun_colour_scale is 0.",
            ),
            f("SUN_MESH", "sun_texture", "sun_texture", Kind::Text, "Texture of the visible sun disc (a .dds in the game's textures)."),
            f("SUN_MESH", "sun_scale", "sun_scale", Kind::Number, "Size of the visible sun disc."),
            f(
                "SUN_MESH",
                "sun_flare",
                "sun_flare",
                Kind::Number,
                "Strength of the sun's lens flare. Needs Lens flare on (Settings > Graphics).",
            ),
        ],
    },
    Section {
        title: "Ambient light",
        each_element: false,
        fields: &[
            f(
                "LIGHTING",
                "use_custom_ambient_cube_colours",
                "custom ambient cube",
                Kind::Bool,
                "On: the six ambient cube colours below are the ambient light. Off: they are not used.",
            ),
            f("LIGHTING", "ambient_scale", "ambient_scale", Kind::Number, "Overall strength of the ambient light."),
            f(
                "LIGHTING",
                "ambient_cube_hdr_scaler",
                "ambient_cube_hdr_scaler",
                Kind::Number,
                "Multiplier that lifts the ambient cube colours into the HDR range.",
            ),
            f("LIGHTING", "ambient_cube_top", "top", Kind::Colour, "Ambient light reaching surfaces that face up (the sky's light)."),
            f(
                "LIGHTING",
                "ambient_cube_bottom",
                "bottom",
                Kind::Colour,
                "Ambient light reaching surfaces that face down (light bounced from the ground).",
            ),
            f("LIGHTING", "ambient_cube_left", "left", Kind::Colour, "Ambient light reaching surfaces that face left."),
            f("LIGHTING", "ambient_cube_right", "right", Kind::Colour, "Ambient light reaching surfaces that face right."),
            f("LIGHTING", "ambient_cube_front", "front", Kind::Colour, "Ambient light reaching surfaces that face front."),
            f("LIGHTING", "ambient_cube_back", "back", Kind::Colour, "Ambient light reaching surfaces that face back."),
        ],
    },
    Section {
        title: "Sky",
        each_element: false,
        fields: &[
            f(
                "LIGHTING",
                "cubemap_sun_colour_scale",
                "cubemap_sun_colour_scale",
                Kind::Number,
                "Sun brightness used for the sky and the reflections (the sky is scaled by at most 5 of it). 0: sun_colour_scale is used instead.",
            ),
            f("SKYGEN", "sky_colour", "sky_colour", Kind::Colour, "Colour of the open sky overhead."),
            f("SKYGEN", "sky_colour_scale", "sky_colour_scale", Kind::Number, "Brightness of sky_colour."),
            f("SKYGEN", "horizon_colour", "horizon_colour", Kind::Colour, "Colour of the sky near the horizon, on the sun's side."),
            f("SKYGEN", "horizon_colour_scale", "horizon_colour_scale", Kind::Number, "Brightness of horizon_colour."),
            f(
                "SKYGEN",
                "horizon_opposite_colour",
                "opposite_colour",
                Kind::Colour,
                "Colour of the sky near the horizon, away from the sun.",
            ),
            f("SKYGEN", "horizon_opposite_colour_scale", "opposite_colour_scale", Kind::Number, "Brightness of horizon_opposite_colour."),
            f("SKYGEN", "horizon_decay", "horizon_decay", Kind::Number, "How fast the horizon colour fades going up into the sky."),
            f("SKYGEN", "circumsolar_colour", "circumsolar_colour", Kind::Colour, "Colour of the glow around the sun."),
            f("SKYGEN", "circumsolar_colour_scale", "circumsolar_colour_scale", Kind::Number, "Brightness of the glow around the sun."),
            f("SKYGEN", "circumsolar_decay", "circumsolar_decay", Kind::Number, "How fast the glow fades with distance from the sun."),
            f(
                "SKYGEN",
                "backscatter_colour",
                "backscatter_colour",
                Kind::Colour,
                "Tint of the light the sky scatters back, away from the sun.",
            ),
            f(
                "SKYGEN",
                "backscatter_colour_scale",
                "backscatter_colour_scale",
                Kind::Number,
                "Brightness of backscatter_colour; 0 turns it off.",
            ),
            f("SKYGEN", "backscatter_decay", "backscatter_decay", Kind::Number, "How fast the backscatter fades across the sky."),
        ],
    },
    Section {
        title: "Fog",
        each_element: false,
        fields: &[
            f("FOG", "volume_fog_colour", "volume_fog_colour", Kind::ColourA, "Colour of the fog (r, g, b) and its alpha."),
            f(
                "FOG",
                "fog_colour_blend",
                "fog_colour_blend",
                Kind::Number,
                "How much of the fog colour is mixed into the fog; usually 0 to 1.",
            ),
            f("FOG", "fog_distance_start", "fog_distance_start", Kind::Number, "Where the distance fog starts to build up."),
            f("FOG", "fog_distance_strength", "fog_distance_strength", Kind::Number, "How strong the distance fog gets; 0 is none."),
            f(
                "FOG",
                "fog_distance_scale",
                "fog_distance_scale",
                Kind::Number,
                "Stretches or shrinks the distance over which the fog builds up.",
            ),
            f("FOG", "fog_height_top", "fog_height_top", Kind::Number, "Top of the height-fog layer: the fog is thickest below it."),
            f("FOG", "fog_height_strength", "fog_height_strength", Kind::Number, "How strong the height fog is; 0 is none."),
            f(
                "FOG",
                "terrain_relative_height_fog",
                "terrain_relative_height_fog",
                Kind::Bool,
                "On: the height fog is measured from the terrain under each point. Off: from a fixed level.",
            ),
            f(
                "FOG",
                "fog_clear_distance",
                "fog_clear_distance",
                Kind::Number,
                "Fog clear distance. Most files use 10000, far beyond any battle map, so it has no visible effect.",
            ),
            f(
                "FOG",
                "fog_precipitation_distance_modifier",
                "precipitation distance",
                Kind::Number,
                "How much rain or snow changes the fog distance; 0 means not at all.",
            ),
        ],
    },
    Section {
        title: "Exposure and tone mapping",
        each_element: false,
        fields: &[
            f(
                "HDR",
                "auto_exposure_speed",
                "auto_exposure_speed",
                Kind::Number,
                "How fast the eye adapts to a brighter or darker view; larger is faster.",
            ),
            f(
                "HDR",
                "absolute_black_point",
                "absolute_black_point",
                Kind::Number,
                "The darkest level the exposure may ever treat as black.",
            ),
            f(
                "HDR",
                "max_black_point",
                "max_black_point",
                Kind::Number,
                "The highest level the black point may rise to as the exposure adapts.",
            ),
            f(
                "HDR",
                "min_white_point",
                "min_white_point",
                Kind::Number,
                "The lowest level the white point may fall to as the exposure adapts.",
            ),
            f(
                "HDR",
                "absolute_white_point",
                "absolute_white_point",
                Kind::Number,
                "The brightest level the exposure may ever treat as white.",
            ),
            f(
                "HDR",
                "lock_rgb_relative_tones",
                "lock_rgb_relative_tones",
                Kind::Bool,
                "Tone curve option: keeps the relative tones of the red, green and blue channels locked together.",
            ),
            f(
                "HDR",
                "low_tones_bias",
                "low_tones_bias",
                RGB_LONG,
                "Shapes the tone curve of the dark tones, per colour channel (red, green, blue).",
            ),
            f(
                "HDR",
                "high_tones_bias",
                "high_tones_bias",
                RGB_LONG,
                "Shapes the tone curve of the bright tones, per colour channel (red, green, blue).",
            ),
        ],
    },
    Section {
        title: "Colour grading",
        each_element: false,
        fields: &[
            f("POST_PROCESSING", "overlay", "overlay", Kind::Colour, "Tint the whole picture is multiplied by; white leaves it unchanged."),
            f(
                "POST_PROCESSING",
                "brightness",
                "brightness",
                RGB,
                "Brightness per colour channel (red, green, blue); 1 leaves it unchanged.",
            ),
            f("POST_PROCESSING", "contrast", "contrast", RGB, "Contrast per colour channel (red, green, blue); 1 leaves it unchanged."),
            f(
                "POST_PROCESSING",
                "saturation",
                "saturation",
                RGB,
                "Colour saturation per channel (red, green, blue); 1 leaves it unchanged, 0 is grey.",
            ),
            f("POST_PROCESSING", "hue", "hue", Kind::Number, "Rotates the hues of the whole picture; 0 leaves them unchanged."),
        ],
    },
    Section {
        title: "Depth of field",
        each_element: false,
        fields: &[
            f(
                "DEPTH_OF_FIELD",
                "use_DOF",
                "use_DOF",
                Kind::Bool,
                "Blurs what is out of focus. The game only does it when 'Depth of field' is on in its graphics options (Settings > Graphics).",
            ),
            f(
                "DEPTH_OF_FIELD",
                "DOF_focus",
                "DOF_focus",
                Kind::Pair,
                "First: the distance in focus, in metres from the camera (the shader caps it at 500; Pick focus in the Weather scene panel \
                 sets it with a click). Second: how far either side of it stays sharp, in metres; the blur grows past that.",
            ),
            f(
                "DEPTH_OF_FIELD",
                "DOF_blur_size",
                "DOF_blur_size",
                Kind::Number,
                "How much of the blurred image is mixed in out of focus, 0 to 1 (the game's own file with depth of field on uses 0.25). Above \
                 1 the game's shader overshoots: edges out of focus get bright and dark halos.",
            ),
        ],
    },
    Section {
        title: "Water",
        each_element: false,
        fields: &[
            f("LIGHTING", "deep_water_colour", "deep_water_colour", Kind::Colour, "Colour of deep water."),
            f(
                "LIGHTING",
                "shallow_water_colour",
                "shallow_water_colour",
                Kind::Colour,
                "Colour of shallow water, where the bed shows through.",
            ),
            f(
                "LIGHTING",
                "sea_bed_light_scatter",
                "sea_bed_light_scatter",
                RGB_LONG,
                "How much light the sea bed scatters back, per colour channel (red, green, blue).",
            ),
            f(
                "LIGHTING",
                "refraction_light_scatter",
                "refraction_light_scatter",
                Kind::Number,
                "How much the light is scattered as it passes through the water.",
            ),
        ],
    },
    Section {
        title: "Wind and snow",
        each_element: false,
        fields: &[
            f(
                "WEATHER",
                "definition_name",
                "definition_name",
                Kind::Definition,
                "The wind and precipitation definition of weather_definitions.xml this environment uses (the Weather definitions panel \
                 edits them).",
            ),
            f(
                "WEATHER",
                "wind_dir_random",
                "wind_dir_random",
                Kind::Bool,
                "On: the wind blows from a random direction each battle. Off: from wind_dir_degrees.",
            ),
            f(
                "WEATHER",
                "wind_dir_degrees",
                "wind_dir_degrees",
                Kind::Number,
                "Wind direction in degrees, used when wind_dir_random is off.",
            ),
            f(
                "WEATHER",
                "snowing_intensity",
                "snowing_intensity",
                Kind::Number,
                "Above 0 the terrain, trees and buildings are covered in snow; 0 is none (most files).",
            ),
        ],
    },
    Section {
        title: "Weather node",
        each_element: false,
        fields: &[f(
            "WEATHER_SCENE_NODE",
            "Enabled",
            "Enabled",
            Kind::Bool,
            "The battle's weather and sky object (WEATHER_SCENE_NODE): it holds the sky dome (sky, sun, clouds) and runs the wind \
                 gusts, the weather's shader values and the rain and snow effects of the definition the Weather section picks. This is \
                 the only setting of it the game reads; every game file has it on. What turning it off does in the game is not known.",
        )],
    },
    Section {
        title: "Cloud layer",
        each_element: true,
        fields: &[
            f("CLOUD_PLANE_MESH", "cloudset", "cloudset", Kind::Text, "The set of cloud sprites this layer draws from."),
            f("CLOUD_PLANE_MESH", "cloud_density", "cloud_density", Kind::Number, "How many clouds the layer holds."),
            f("CLOUD_PLANE_MESH", "cloud_velocity", "cloud_velocity", Kind::Number, "How fast the layer drifts across the sky."),
            f("CLOUD_PLANE_MESH", "cloud_rotation", "cloud_rotation", Kind::Number, "How much the clouds are turned."),
            f("CLOUD_PLANE_MESH", "height_scale", "height_scale", Kind::Number, "Scales the height of the cloud layer."),
            f(
                "CLOUD_PLANE_MESH",
                "cloud_height_variation",
                "cloud_height_variation",
                Kind::Number,
                "How much the height of the clouds varies.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "flatten_factor",
                "flatten_factor",
                Kind::Number,
                "How flat the layer is: the dome it forms is pressed down by this.",
            ),
            f("CLOUD_PLANE_MESH", "grid_size", "grid_size", Kind::Int, "Resolution of the layer's mesh, in cells along a side."),
            f(
                "CLOUD_PLANE_MESH",
                "horizon_alpha_start",
                "horizon_alpha_start",
                Kind::Number,
                "Where the clouds start to fade out towards the horizon.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "horizon_alpha_end",
                "horizon_alpha_end",
                Kind::Number,
                "Where the clouds have faded out completely at the horizon.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "sun_reflected_colour",
                "sun_reflected_colour",
                Kind::Colour,
                "Colour of the sunlight the clouds reflect.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "sun_transmitted_colour",
                "sun_transmitted_colour",
                Kind::Colour,
                "Colour of the sunlight that shines through the clouds.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "sun_transmit_falloff",
                "sun_transmit_falloff",
                Kind::Number,
                "How fast the light shining through fades away from the sun.",
            ),
            f("CLOUD_PLANE_MESH", "cloud_shadow_colour", "cloud_shadow_colour", Kind::Colour, "Colour of the shaded side of the clouds."),
            f(
                "CLOUD_PLANE_MESH",
                "cloud_shadow_falloff",
                "cloud_shadow_falloff",
                Kind::Number,
                "How fast the shading of the clouds fades.",
            ),
            f(
                "CLOUD_PLANE_MESH",
                "cloud_shadow_gradient",
                "cloud_shadow_gradient",
                Kind::Number,
                "How the shading of the clouds grades from light to dark.",
            ),
        ],
    },
];

/// Attributes the battle game does not read (so editing them changes nothing there), with why.
const IGNORED: [(&str, &str, &str); 11] = [
    ("HDR", "low_tones_bias", "Not read by the battle game: it reads low_tones_bias_red, _green and _blue (Exposure and tone mapping)."),
    ("HDR", "high_tones_bias", "Not read by the battle game: it reads high_tones_bias_red, _green and _blue (Exposure and tone mapping)."),
    ("HDR", "high_pass_threshold", "Not read by the battle game's HDR settings."),
    ("LIGHTING", "sun_direction", "Older form of the sun direction: the sun's azimuth and elevation (Sun) are what the viewport reads."),
    (
        "WEATHER_SCENE_NODE",
        "weather_type",
        "Ignored by the game: the weather node has no such property (it reads Enabled only). The kind of weather is the type of the \
         definition named in Wind and snow.",
    ),
    ("WEATHER_SCENE_NODE", "precipitation_land_height", NODE_IGNORES),
    ("WEATHER_SCENE_NODE", "precipitation_sea_height", NODE_IGNORES),
    ("WEATHER_SCENE_NODE", "lightning_strike_interval", NODE_IGNORES),
    ("WEATHER_SCENE_NODE", "lightning_sheet_interval", NODE_IGNORES),
    ("WEATHER_SCENE_NODE", "lightning_light_scale", NODE_IGNORES),
    ("WEATHER_SCENE_NODE", "lightning_exposure_scale", NODE_IGNORES),
];

const NODE_IGNORES: &str = "Ignored by the game: the weather node has no such property (it reads Enabled only). The storms' lightning \
                            comes from their precipitation effects.";

/// Elements the game has no class for (or, for a definition group, does not read from an environment file), with why: listed apart.
const IGNORED_ELEMENTS: [(&str, &str); 4] = [
    (
        "WEATHER_DEFINITION_REF",
        "An older way to name a weather definition: the game ignores it. The definition it uses is WEATHER's definition_name (Wind and \
         snow); a file without WEATHER gets none.",
    ),
    (
        "WEATHER_DEFINITION_GROUP",
        "The file's own weather definitions, in an older layout: the game ignores them and reads weather_definitions.xml only (the \
         Weather definitions panel).",
    ),
    ("WEATHER_DEFINITION", "A definition of the file's own group (above): ignored by the game."),
    ("WEATHER_PARTICLE_DEFINITION", "Precipitation settings of the older definition layout: ignored by the game."),
];

/// Where a missing element of a section is added (`""`: under the file's root), and the name the game's files give it.
const PLACES: [(&str, &str, &str); 9] = [
    ("LIGHTING", "", "Lighting"),
    ("FOG", "", "Fog"),
    ("HDR", "", "HDR"),
    ("POST_PROCESSING", "", "Post Processing"),
    ("DEPTH_OF_FIELD", "", "Depth Of Field"),
    ("WEATHER", "", "Weather"),
    ("SKYGEN", "SKY_DOME", "Sky Gen"),
    ("SUN_MESH", "SKY_DOME", "Sun"),
    ("WEATHER_SCENE_NODE", "SCENE_NODE_LIST", "Weather Node"),
];

/// A sprite's texture and tile as the sprite table's combo boxes offer them: 0 is either, at random per cloud.
const RANDOM_TEXTURE: &[&str] = &["any", "1", "2"];
const RANDOM_TILE: &[&str] = &["any", "1", "2"];

/// The game draws a sprite at most this big (`wce_scene::clouds`).
const MAX_SPRITE_SCALE: f32 = 4.0;

/// A cloud shape's settings (`CLOUD`; the game picks a shape for each cloud it spawns, `wce_scene::clouds`), columns of the shape table.
const CLOUD_FIELDS: [Field; 2] = [
    f(
        "CLOUD",
        "this_cloud_only",
        "Only",
        Kind::Bool,
        "Only this shape (this_cloud_only): every cloud of the layer takes this shape (the first shape with it on) and the other shapes \
         are never used.",
    ),
    f(
        "CLOUD",
        "probability",
        "Weight",
        Kind::Number,
        "How often the layer's clouds take this shape (probability), relative to the other shapes' weights. A shape with no sprite on is \
         never taken.",
    ),
];

/// A sprite's settings (`CLOUD_ELEMENT`): one textured quad of the cloud, a column each of the sprite table.
const SPRITE_FIELDS: [Field; 8] = [
    f("CLOUD_ELEMENT", "enabled", "On", Kind::Bool, "On (enabled): the sprite is drawn."),
    f(
        "CLOUD_ELEMENT",
        "scale",
        "Size",
        Kind::Number,
        "The sprite's size (scale), in cells of the layer's grid (grid_size cells span the sky); the game draws it at most 4.",
    ),
    f("CLOUD_ELEMENT", "offset_x", "x", Kind::Number, "Where the sprite sits from the cloud's centre across the sky (offset_x), in cells."),
    f("CLOUD_ELEMENT", "offset_y", "y", Kind::Number, "How high the sprite sits above the cloud's centre (offset_y), in cells."),
    f(
        "CLOUD_ELEMENT",
        "offset_z",
        "z",
        Kind::Number,
        "Where the sprite sits from the cloud's centre across the sky, at right angles to x (offset_z), in cells.",
    ),
    f(
        "CLOUD_ELEMENT",
        "texture_index",
        "Texture",
        Kind::Choice(RANDOM_TEXTURE),
        "Which of the cloud set's two textures the sprite takes (texture_index: near_set1 / near_set2 for the near layer, far1 / far2 \
         for the far one); any: either, at random per cloud.",
    ),
    f(
        "CLOUD_ELEMENT",
        "texture_row",
        "Row",
        Kind::Choice(RANDOM_TILE),
        "The row of the near layer's 2 x 2 texture tile the sprite shows (texture_row); any: either, at random per cloud. The far layer's \
         textures are one tile, so it ignores this.",
    ),
    f(
        "CLOUD_ELEMENT",
        "texture_column",
        "Column",
        Kind::Choice(RANDOM_TILE),
        "The column of the near layer's 2 x 2 texture tile the sprite shows (texture_column); any: either, at random per cloud. The far \
         layer's textures are one tile, so it ignores this.",
    ),
];

/// A new cloud shape (`{n}`: its number), then its first sprite, as the game's files write them.
const NEW_CLOUD: &str = "<CLOUD name='Cloud {n}' this_cloud_only='false' probability='1' />";
const NEW_SPRITE: &str = "<CLOUD_ELEMENT name='Cloud Element {n}' enabled='true' scale='1' offset_x='0' offset_y='0' offset_z='0' \
                          texture_index='0' texture_row='0' texture_column='0' />";

/// The Lucide glyphs of the editor's icon font this file's buttons show (`wce_editor::icons`, which this crate does not depend on).
mod glyph {
    pub const UNDO_2: &str = "\u{e2a1}";
    pub const COPY: &str = "\u{e09e}";
    pub const TRASH_2: &str = "\u{e18e}";
    pub const PLUS: &str = "\u{e13d}";
}

/// What the Weather tool's Inspector keeps from one frame to the next.
#[derive(Debug, Default)]
pub struct InspectState {
    /// Shows only the rows whose label or attribute has this text (any case), and whole sections whose title has it.
    pub filter: String,

    /// The cloud shape each cloud layer shows, by the layer's element.
    pub cloud_shape: HashMap<usize, usize>,

    /// The sprite under the mouse (its element) on the last frame, in the sketch or the sprite table: marked in both.
    pub sprite_hover: Option<usize>,

    /// `sun_texture` is checked as Attila's engine finds it (`attila_sun_texture`): a warning when it finds none.
    pub attila_sun: bool,
}

/// A structural edit asked for while drawing, made after the rows (it renumbers the elements).
enum Deferred {
    /// `raw` as the last child of `parent`, one undo entry `label`.
    Add {
        parent: usize,
        raw: String,
        label: String,
    },

    /// A new cloud shape with one sprite under the cloud layer `plane`.
    AddCloud {
        plane: usize,
    },
    Op(Op, usize),
}

/// Elements whose attributes no section lists are shown under "Other attributes" when they are one of these.
const SECTION_ELEMENTS: [&str; 10] = [
    "LIGHTING",
    "SKYGEN",
    "SUN_MESH",
    "FOG",
    "HDR",
    "POST_PROCESSING",
    "DEPTH_OF_FIELD",
    "WEATHER",
    "WEATHER_SCENE_NODE",
    "CLOUD_PLANE_MESH",
];

fn num(x: f32) -> EnvValue {
    EnvValue { kind: ValueKind::Float, f: vec![x], ..Default::default() }
}

fn rgb(c: Float3) -> EnvValue {
    EnvValue { kind: ValueKind::Rgb, f: vec![c.x, c.y, c.z], ..Default::default() }
}

/// What the viewport assumes for a setting the file lacks (`EnvironmentParams::default`), as a value of the setting's kind; a setting the
/// viewport does not read starts at zero, white or empty.
fn default_of(p: &EnvironmentParams, f: &Field, component: usize) -> EnvValue {
    let a = f.attr;
    let trio = |t: [f32; 3]| num(t[component]);
    let v = |c: Float3| [c.x, c.y, c.z][component];
    match (f.elem, a) {
        ("LIGHTING", "sun_direction_azimuth") => num(p.sun_azimuth),
        ("LIGHTING", "sun_direction_elevation") => num(p.sun_elevation),
        ("LIGHTING", "sun_colour") => rgb(p.sun_colour),
        ("LIGHTING", "sun_colour_scale") => num(p.sun_colour_scale),
        ("LIGHTING", "use_custom_ambient_cube_colours") => {
            EnvValue { kind: ValueKind::Bool, b: p.use_custom_ambient, ..Default::default() }
        }
        ("LIGHTING", "ambient_scale") => num(p.ambient_scale),
        ("LIGHTING", "ambient_cube_hdr_scaler") => num(p.ambient_hdr_scaler),
        ("LIGHTING", "ambient_cube_top") => rgb(p.ambient_top),
        ("LIGHTING", "ambient_cube_bottom") => rgb(p.ambient_bottom),
        ("LIGHTING", "ambient_cube_left") => rgb(p.ambient_left),
        ("LIGHTING", "ambient_cube_right") => rgb(p.ambient_right),
        ("LIGHTING", "ambient_cube_front") => rgb(p.ambient_front),
        ("LIGHTING", "ambient_cube_back") => rgb(p.ambient_back),
        ("LIGHTING", "cubemap_sun_colour_scale") => num(p.cubemap_sun_colour_scale),
        ("LIGHTING", "deep_water_colour") => rgb(p.deep_water),
        ("LIGHTING", "shallow_water_colour") => rgb(p.shallow_water),
        ("LIGHTING", "sea_bed_light_scatter") => num(v(p.sea_bed_scatter)),
        ("LIGHTING", "refraction_light_scatter") => num(p.refraction_scatter),
        ("SUN_MESH", "sun_texture") => EnvValue { kind: ValueKind::String, s: p.sun_texture.clone(), ..Default::default() },
        ("SUN_MESH", "sun_scale") => num(p.sun_scale),
        ("SUN_MESH", "sun_flare") => num(p.sun_flare),
        ("SKYGEN", "sky_colour") => rgb(p.sky_colour),
        ("SKYGEN", "sky_colour_scale") => num(p.sky_colour_scale),
        ("SKYGEN", "horizon_colour") => rgb(p.horizon_colour),
        ("SKYGEN", "horizon_colour_scale") => num(p.horizon_colour_scale),
        ("SKYGEN", "horizon_opposite_colour") => rgb(p.horizon_opposite_colour),
        ("SKYGEN", "horizon_opposite_colour_scale") => num(p.horizon_opposite_colour_scale),
        ("SKYGEN", "horizon_decay") => num(p.horizon_decay),
        ("SKYGEN", "circumsolar_colour") => rgb(p.circumsolar_colour),
        ("SKYGEN", "circumsolar_colour_scale") => num(p.circumsolar_colour_scale),
        ("SKYGEN", "circumsolar_decay") => num(p.circumsolar_decay),
        ("SKYGEN", "backscatter_colour") => rgb(p.backscatter_colour),
        ("SKYGEN", "backscatter_colour_scale") => num(p.backscatter_colour_scale),
        ("SKYGEN", "backscatter_decay") => num(p.backscatter_decay),
        ("FOG", "volume_fog_colour") => EnvValue { kind: ValueKind::Argb, f: p.volume_fog_colour.to_vec(), ..Default::default() },
        ("FOG", "fog_colour_blend") => num(p.fog_colour_blend),
        ("FOG", "fog_distance_start") => num(p.fog_distance_start),
        ("FOG", "fog_distance_strength") => num(p.fog_distance_strength),
        ("FOG", "fog_distance_scale") => num(p.fog_distance_scale),
        ("FOG", "fog_height_top") => num(p.fog_height_top),
        ("FOG", "fog_height_strength") => num(p.fog_height_strength),
        ("FOG", "terrain_relative_height_fog") => {
            EnvValue { kind: ValueKind::Bool, b: p.terrain_relative_height_fog, ..Default::default() }
        }
        ("FOG", "fog_clear_distance") => num(p.fog_clear_distance),
        ("FOG", "fog_precipitation_distance_modifier") => num(p.fog_precipitation_distance_modifier),
        ("HDR", "auto_exposure_speed") => num(p.auto_exposure_speed),
        ("HDR", "absolute_black_point") => num(p.absolute_black_point),
        ("HDR", "max_black_point") => num(p.max_black_point),
        ("HDR", "min_white_point") => num(p.min_white_point),
        ("HDR", "absolute_white_point") => num(p.absolute_white_point),
        ("HDR", "low_tones_bias") => trio(p.low_tones_bias),
        ("HDR", "high_tones_bias") => trio(p.high_tones_bias),
        ("POST_PROCESSING", "overlay") => rgb(p.overlay),
        ("POST_PROCESSING", "brightness") => num(v(p.brightness)),
        ("POST_PROCESSING", "contrast") => num(v(p.contrast)),
        ("POST_PROCESSING", "saturation") => num(v(p.saturation)),
        ("POST_PROCESSING", "hue") => num(p.hue),
        ("DEPTH_OF_FIELD", "use_DOF") => EnvValue { kind: ValueKind::Bool, b: p.use_dof, ..Default::default() },
        ("DEPTH_OF_FIELD", "DOF_focus") => EnvValue { kind: ValueKind::Variance, f: p.dof_focus.to_vec(), ..Default::default() },
        ("DEPTH_OF_FIELD", "DOF_blur_size") => num(p.dof_blur_size),
        ("WEATHER", "definition_name") => EnvValue { kind: ValueKind::String, s: p.weather_definition.clone(), ..Default::default() },
        ("WEATHER", "wind_dir_random") => EnvValue { kind: ValueKind::Bool, b: p.wind_dir_random, ..Default::default() },
        ("WEATHER", "wind_dir_degrees") => num(p.wind_dir_degrees),
        ("WEATHER", "snowing_intensity") => num(p.snowing_intensity),
        _ => match f.kind {
            Kind::Bool => EnvValue { kind: ValueKind::Bool, ..Default::default() },
            Kind::Colour => rgb(Float3::new(1.0, 1.0, 1.0)),
            Kind::ColourA | Kind::ColourElement => EnvValue { kind: ValueKind::Argb, f: vec![1.0; 4], ..Default::default() },
            Kind::Pair => EnvValue { kind: ValueKind::Variance, f: vec![0.0; 2], ..Default::default() },
            Kind::Text | Kind::Definition => EnvValue { kind: ValueKind::String, ..Default::default() },
            Kind::Number | Kind::Int | Kind::Trio(_) | Kind::Choice(_) => num(0.0),
        },
    }
}

/// True when a value read from the file is of the kind the setting is edited as.
fn fits(kind: Kind, v: &EnvValue) -> bool {
    match kind {
        Kind::Bool => v.kind == ValueKind::Bool,
        Kind::Number | Kind::Int | Kind::Trio(_) | Kind::Choice(_) => matches!(v.kind, ValueKind::Int | ValueKind::Float),
        Kind::Colour => v.kind == ValueKind::Rgb,
        Kind::ColourA => v.kind == ValueKind::Argb,
        Kind::ColourElement => false,
        Kind::Pair => v.kind == ValueKind::Variance,
        Kind::Text | Kind::Definition => true,
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What every row of the sections reads besides the file.
struct RowContext<'a> {
    /// The values the viewport assumes for a setting the file lacks.
    defaults: &'a EnvironmentParams,

    /// The weather definitions a `Kind::Definition` row offers (empty: it is edited as text).
    definitions: &'a [String],

    /// The filter, lower case (empty: every row), and whether the section being drawn matched it by its title (every row of it).
    needle: String,
    title_match: bool,

    /// The structural edit a button asked for.
    deferred: Option<Deferred>,

    /// `InspectState::attila_sun`.
    attila_sun: bool,
}

impl RowContext<'_> {
    /// True when a text has the filter's.
    fn has(&self, text: &str) -> bool {
        text.to_ascii_lowercase().contains(&self.needle)
    }

    /// True when a field's row is drawn: no filter, the section's title matched, or its label or attributes have the filter's text.
    fn shows(&self, f: &Field) -> bool {
        self.needle.is_empty() || self.title_match || self.has(f.label) || field_attrs(f).iter().any(|a| self.has(a))
    }

    /// True when rows that are not settings (notes, plots, buttons) are drawn: no filter, or the section matched by its title.
    fn shows_all(&self) -> bool {
        self.needle.is_empty() || self.title_match
    }
}

/// A row's gesture key from its field id (FNV-1a): the same row keeps it while the filter or the folds change what is drawn before it.
fn gesture_key(field: &str) -> u64 {
    field.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)) | 1
}

/// True when a cloud layer's shapes and sprites are drawn: no filter, the section matched by its title, or one of their rows matches.
fn cloud_rows_shown(ctx: &RowContext) -> bool {
    ctx.shows_all()
        || ctx.has("cloud shapes")
        || ctx.has("sprites")
        || CLOUD_FIELDS.iter().chain(&SPRITE_FIELDS).any(|f| ctx.has(f.label) || field_attrs(f).iter().any(|a| ctx.has(a)))
}

/// The attributes a field edits: one, or a trio's three.
fn field_attrs(f: &Field) -> Vec<String> {
    match f.kind {
        Kind::Trio(suffixes) => suffixes.iter().map(|s| format!("{}{s}", f.attr)).collect(),
        _ => vec![f.attr.to_owned()],
    }
}

/// The attributes of a colour element (`Kind::ColourElement`).
const CHANNELS: [&str; 3] = ["r", "g", "b"];

/// The float widgets show a number the way the file writes it, not rounded to 3 decimals.
const FLOAT_FORMAT: &str = "%.6g";

impl XmlFileDocument {
    /// The value of an attribute as the file holds it (`None`: no such attribute).
    fn attr_value(&self, elem: usize, attr: &str) -> Option<(usize, EnvValue)> {
        let a = self.xml().find_attr(elem, attr)?;
        Some((a, parse_value(&text(&decode_entities(self.xml().attr_raw(elem, a))))))
    }

    /// Writes a value into an attribute; an attribute the element lacks is added.
    fn write_value(&mut self, elem: usize, attr: &str, at: Option<usize>, v: &EnvValue, gesture: u64) {
        let out = format_value(v);
        match at {
            Some(a) => {
                let quote = self.xml().elements()[elem].attrs[a].quote;
                self.set_attr(elem, a, encode_entities(out.as_bytes(), quote), gesture);
            }

            None => {
                if let Err(err) = self.structural(Op::AddAttr, elem, 0, attr, &out) {
                    log::warn(format!("cannot add @{attr}: {err}"));
                }
            }
        }
    }

    /// One row of a section for the element `elem`, with a revert button while the file's value is edited.
    fn environment_row(&mut self, ins: &mut dyn Inspector, ctx: &RowContext, elem: usize, f: &Field, field: &str, gesture: u64) {
        ins.reserve_row_buttons(1);
        self.edit_row(ins, ctx, elem, f, field, gesture);
        self.revert_button(ins, elem, f, field);
    }

    /// A row's revert button, drawn while one of its attributes differs from the file as opened or last saved (or since the last structural
    /// edit, which rebuilds the file's text). An attribute the edit added has nothing to go back to.
    fn revert_button(&mut self, ins: &mut dyn Inspector, elem: usize, f: &Field, field: &str) {
        if f.kind == Kind::ColourElement {
            if let Some(&colour) = self.children_named(elem, f.attr).first() {
                self.revert_attrs(ins, colour, &CHANNELS.map(str::to_owned), f.label, field);
            }

            return;
        }

        self.revert_attrs(ins, elem, &field_attrs(f), f.label, field);
    }

    /// `revert_button` of a row of the attributes `names` of `elem`.
    fn revert_attrs(&mut self, ins: &mut dyn Inspector, elem: usize, names: &[String], label: &str, field: &str) {
        let xml = self.xml();
        let attrs = names
            .iter()
            .filter_map(|name| xml.find_attr(elem, name))
            .filter(|&a| xml.attr_modified(elem, a) && !xml.elements()[elem].attrs[a].appended)
            .collect::<Vec<_>>();
        if attrs.is_empty() {
            return;
        }

        let was = attrs.iter().map(|&a| text(&decode_entities(xml.original_raw(elem, a)))).collect::<Vec<_>>().join(", ");
        let tip = format!("Back to the value the file had when opened or last saved: {was}");
        if ins.row_buttons(&[(&format!("{field}.revert"), glyph::UNDO_2, &tip, true)], "") == Some(0) {
            for &a in &attrs {
                let raw = self.xml().original_raw(elem, a).to_vec();
                self.set_attr(elem, a, raw, 0);
            }

            if attrs.len() > 1 {
                self.join_last(attrs.len(), &format!("Revert {label}"));
            }
        }
    }

    /// The editing widget of a row.
    fn edit_row(&mut self, ins: &mut dyn Inspector, ctx: &RowContext, elem: usize, f: &Field, field: &str, gesture: u64) {
        if f.kind == Kind::ColourElement {
            self.edit_colour_element(ins, elem, f, field, gesture);
            return;
        }

        let (defaults, definitions) = (ctx.defaults, ctx.definitions);
        let hint = |present: bool, elem_name: &str| {
            if present {
                f.tip.to_owned()
            } else {
                format!(
                    "{}\n\nNot in this file yet: shown at the value the viewport assumes. Editing it adds @{} to <{elem_name}>.",
                    f.tip, f.attr
                )
            }
        };

        if let Kind::Trio(suffixes) = f.kind {
            let names = suffixes.map(|s| format!("{}{s}", f.attr));
            let found = names.each_ref().map(|n| self.attr_value(elem, n));
            let present = found.iter().any(Option::is_some);
            let mut v = [0.0f32; 3];
            for (i, slot) in v.iter_mut().enumerate() {
                *slot = match &found[i] {
                    Some((_, x)) if fits(f.kind, x) => x.f[0],
                    _ => default_of(defaults, f, i).f[0],
                };
            }

            let before = v;
            if !present {
                ins.dim_next();
            }

            ins.hint(&hint(present, f.elem));
            ins.format_next(FLOAT_FORMAT);
            if ins.edit_float3(field, f.label, &mut v, 0.01) {
                for i in 0..3 {
                    if v[i] == before[i] {
                        continue;
                    }

                    let was_int = matches!(&found[i], Some((_, x)) if x.kind == ValueKind::Int);
                    let style = found[i].as_ref().map(|(_, x)| x.style).unwrap_or_default();
                    self.write_value(
                        elem,
                        &names[i],
                        found[i].as_ref().map(|(a, _)| *a),
                        &number(v[i], was_int, style),
                        gesture ^ ((i as u64 + 1) << 56),
                    );
                }
            }

            return;
        }

        let found = self.attr_value(elem, f.attr);
        let present = found.is_some();
        let at = found.as_ref().map(|(a, _)| *a);
        let mut v = match found {
            Some((_, x)) if !matches!(f.kind, Kind::Text | Kind::Definition) && fits(f.kind, &x) => x,
            Some((_, x)) => EnvValue { kind: ValueKind::String, s: x.s, ..Default::default() },
            None => default_of(defaults, f, 0),
        };

        // A value of another kind than the setting's (hand-written text where a number belongs) is edited as text; so is a definition
        // name when no definitions are known.
        let kind = match f.kind {
            Kind::Definition if !definitions.is_empty() => Kind::Definition,
            _ if v.kind == ValueKind::String => Kind::Text,
            k => k,
        };
        if !present {
            ins.dim_next();
        }

        ins.hint(&hint(present, f.elem));
        let was_int = v.kind == ValueKind::Int;
        let style = v.style;
        let changed = match kind {
            Kind::Bool => ins.edit_bool(field, f.label, &mut v.b),
            Kind::Int if was_int => ins.edit_int(field, f.label, &mut v.i, 0.2),
            // Trio and ColourElement are drawn above.
            Kind::Number | Kind::Int | Kind::Trio(_) | Kind::ColourElement => {
                let mut x = v.f.first().copied().unwrap_or(0.0);
                ins.format_next(FLOAT_FORMAT);
                let speed = (x.abs() * 0.005).max(0.001);
                let changed = ins.edit_float(field, f.label, &mut x, speed, -1e9, 1e9);
                if changed {
                    v = number(x, was_int, style);
                }

                changed
            }

            Kind::Colour => edit_array::<3>(&mut v.f, |c| ins.edit_color3(field, f.label, c)),
            Kind::ColourA => edit_array::<4>(&mut v.f, |c| ins.edit_color4(field, f.label, c)),
            Kind::Pair => {
                ins.format_next(FLOAT_FORMAT);
                edit_array::<2>(&mut v.f, |c| ins.edit_float2(field, f.label, c, 0.01))
            }

            Kind::Text => ins.edit_string(field, f.label, &mut v.s),
            Kind::Definition => self.edit_definition(ins, field, f.label, &mut v.s, definitions),
            Kind::Choice(items) => {
                // A value that is no entry's (hand-written) is offered last as it is, until another is picked.
                let x = v.f.first().copied().unwrap_or(0.0);
                let mut choices = items.iter().map(|&c| c.to_owned()).collect::<Vec<_>>();
                let mut i = if x >= 0.0 && x == x.round() && (x as usize) < items.len() {
                    x as i32
                } else {
                    choices.push(format!("{}  (other)", format_value(&v)));
                    choices.len() as i32 - 1
                };

                let changed = ins.edit_choice(field, f.label, &mut i, &choices) && (i as usize) < items.len();
                if changed {
                    v = number(i as f32, true, style);
                }

                changed
            }
        };

        if changed {
            self.write_value(elem, f.attr, at, &v, gesture);
        }
    }

    /// The colour of a child element (`Kind::ColourElement`): only the channels that changed are written, as one undo entry.
    fn edit_colour_element(&mut self, ins: &mut dyn Inspector, elem: usize, f: &Field, field: &str, gesture: u64) {
        let Some(&colour) = self.children_named(elem, f.attr).first() else { return };
        let found = CHANNELS
            .iter()
            .map(|c| self.attr_value(colour, c).filter(|(_, v)| matches!(v.kind, ValueKind::Int | ValueKind::Float)))
            .collect::<Option<Vec<_>>>();
        let Some(found) = found else {
            ins.hint(&format!("{} A channel is missing or is not a number: it is not edited here.", f.tip));
            ins.text(field, f.label, "not a colour");
            return;
        };

        ins.hint(f.tip);

        let before = found.iter().map(|(_, v)| v.f[0]).collect::<Vec<_>>();
        let mut now = before.clone();
        if !edit_array::<3>(&mut now, |c| ins.edit_color3(field, f.label, c)) {
            return;
        }

        let attrs = &self.xml().elements()[colour].attrs;
        let values = found
            .iter()
            .zip(before.iter().zip(&now))
            .filter(|(_, (was, x))| was != x)
            .map(|((a, v), (_, &x))| {
                let out = format_value(&number(x, v.kind == ValueKind::Int, v.style));
                (*a, encode_entities(out.as_bytes(), attrs[*a].quote))
            })
            .collect::<Vec<_>>();
        self.set_attrs(colour, values, gesture);
    }

    /// `definition_name` as a combo box of the definitions. A name that is not one of them (undefined, another case, an old file's own
    /// definition) stays as it is, offered last and explained, until another is picked.
    fn edit_definition(&self, ins: &mut dyn Inspector, field: &str, label: &str, value: &mut String, definitions: &[String]) -> bool {
        let mut choices = definitions.to_vec();
        let mut index = definitions.iter().position(|d| d == value);
        if index.is_none() {
            choices.push(if value.is_empty() { "(not set)".to_owned() } else { format!("{value}  (not defined)") });
            index = Some(choices.len() - 1);
        }

        let mut i = index.map_or(0, |i| i as i32);
        let changed = ins.edit_choice(field, label, &mut i, &choices) && (i as usize) < definitions.len();
        if changed {
            definitions[i as usize].clone_into(value);
        } else if (i as usize) >= definitions.len() && !value.is_empty() {
            let note = if crate::definitions::defines_itself(self.xml(), value) {
                format!(
                    "'{value}' is not in weather_definitions.xml: this file defines it itself, in an old layout the game ignores (it \
                     reads definitions from weather_definitions.xml only)."
                )
            } else if let Some(other) = definitions.iter().find(|d| d.eq_ignore_ascii_case(value)) {
                format!(
                    "'{value}' is not in weather_definitions.xml; '{other}' differs only in case (whether the game ignores case here is \
                     not known)."
                )
            } else {
                format!("'{value}' is not in weather_definitions.xml.")
            };

            ins.warning_note(&note);
        }

        changed
    }

    /// Sets a setting of the sections from outside the Inspector (the viewport's sun handle, its focus pick): `edit` changes the value the
    /// file holds (else the one the viewport assumes) and it is written as the Inspector writes it (an integer stays one while whole; an
    /// attribute the element lacks is added). Edits of one `gesture` merge into one undo step.
    ///
    /// # Errors
    ///
    /// The setting is not one of the sections', or the file has no such element.
    pub fn edit_setting(&mut self, elem_name: &str, attr: &str, gesture: u64, edit: impl FnOnce(&mut [f32])) -> Result<(), String> {
        let field = SECTIONS
            .iter()
            .flat_map(|s| s.fields)
            .find(|f| f.elem == elem_name && f.attr == attr)
            .ok_or_else(|| format!("{elem_name}.{attr} is not a setting of the sections"))?;
        let elem = *self.elements_named(elem_name).first().ok_or_else(|| format!("this file has no <{elem_name}>"))?;
        let found = self.attr_value(elem, attr);
        let at = found.as_ref().map(|(a, _)| *a);
        let mut v = match found {
            Some((_, x)) if fits(field.kind, &x) => x,
            _ => default_of(&EnvironmentParams::default(), field, 0),
        };

        let (was_int, style) = (v.kind == ValueKind::Int, v.style);
        edit(&mut v.f);
        if matches!(v.kind, ValueKind::Int | ValueKind::Float) {
            v = number(v.f.first().copied().unwrap_or(0.0), was_int, style);
        }

        self.write_value(elem, attr, at, &v, gesture);
        Ok(())
    }

    /// Makes the file's numbers `target`'s (a mix of two files, `blend_environments`): every number, colour and pair of the sections (the
    /// cloud layers aside) whose value differs from what the file gives is written as the Inspector writes it, an attribute the element
    /// lacks added; switches, texts and the cloud layers stay the file's (the mix takes them from the nearer file, which is this one).
    /// Not undoable on its own: for a document made for the mix.
    pub fn write_numbers_of(&mut self, target: &EnvironmentParams) {
        let now = wce_scene::environment::read_environment(self.xml());
        for s in SECTIONS.iter().filter(|s| !s.each_element) {
            for f in s.fields {
                let Some(&elem) = self.elements_named(f.elem).first() else { continue };
                let names: Vec<(String, usize)> = match f.kind {
                    Kind::Trio(suffixes) => suffixes.iter().enumerate().map(|(i, x)| (format!("{}{x}", f.attr), i)).collect(),
                    Kind::Number | Kind::Int | Kind::Colour | Kind::ColourA | Kind::Pair => vec![(f.attr.to_owned(), 0)],
                    Kind::Bool | Kind::Text | Kind::Definition | Kind::Choice(_) | Kind::ColourElement => continue,
                };

                for (name, component) in names {
                    let (want, have) = (default_of(target, f, component), default_of(&now, f, component));
                    if want.f.len() != have.f.len() || want.f.iter().zip(&have.f).all(|(a, b)| (a - b).abs() <= 1e-6) {
                        continue;
                    }

                    let found = self.attr_value(elem, &name);
                    let at = found.as_ref().map(|(a, _)| *a);
                    let v = match found {
                        Some((_, x)) if matches!(x.kind, ValueKind::Int | ValueKind::Float) => {
                            number(want.f[0], x.kind == ValueKind::Int, x.style)
                        }

                        Some((_, x)) if x.kind == want.kind => EnvValue { f: want.f.clone(), ..x },
                        _ => want,
                    };

                    self.write_value(elem, &name, at, &v, 0);
                }
            }
        }
    }

    /// The Inspector of an environment or lighting file: every section, then the attributes no section lists.
    pub fn inspect_environment(&mut self, ins: &mut dyn Inspector) {
        self.inspect_environment_with(ins, &[], &mut InspectState::default(), &mut |_, _| {});
    }

    /// `inspect_environment`, with the weather definitions `definition_name` offers (empty: it is edited as text), what the caller keeps
    /// between frames (the filter, the cloud shape each layer shows) and `extra` called at the end of each section (its title) for rows of
    /// the caller's (the Weather tool's sky strips under Sky).
    pub fn inspect_environment_with(
        &mut self,
        ins: &mut dyn Inspector,
        definitions: &[String],
        state: &mut InspectState,
        extra: &mut dyn FnMut(&str, &mut dyn Inspector),
    ) {
        let id = self.id();
        ins.begin(id, 0);
        ins.hint("Shows only the settings whose name has this text (any case), and whole sections whose title has it.");
        let mut filter = state.filter.clone();
        if ins.edit_string("filter", "Filter settings", &mut filter) {
            state.filter = filter;
        }

        let defaults = EnvironmentParams::default();
        let needle = state.filter.trim().to_ascii_lowercase();
        let mut ctx =
            RowContext { defaults: &defaults, definitions, needle, title_match: false, deferred: None, attila_sun: state.attila_sun };
        let gesture_base = (u64::from(id) << 40) ^ 0x1d;
        let components = self.is_component_format();
        if components {
            ins.warning_note(
                "The viewport does not draw this format. The tooltips go by the settings' names and Attila's settings: few are checked in the game.",
            );
        }

        for s in self.sections() {
            let element = s.fields[0].elem;
            let elems = self.elements_named(element);
            let held = |f: &Field| self.elements_named(f.elem).first().is_some_and(|&e| self.has_setting(e, f));
            if components && !s.fields.iter().any(held) {
                continue;
            }

            let clouds = element == "CLOUD_PLANE_MESH";
            ctx.title_match = !ctx.needle.is_empty() && ctx.has(s.title);
            let shown =
                ctx.shows_all() || s.fields.iter().any(|f| ctx.shows(f) && (!components || held(f))) || (clouds && cloud_rows_shown(&ctx));
            if !shown {
                continue;
            }

            if elems.is_empty() {
                if ins.open_section(s.title) {
                    self.missing_row(ins, &mut ctx, element);
                }

                continue;
            }

            for &e in elems.iter().take(if s.each_element { usize::MAX } else { 1 }) {
                let name = self.xml().get(e, "name").filter(|_| s.each_element);
                let title = name.map_or_else(|| s.title.to_owned(), |name| format!("{} '{name}'", s.title));
                if !ins.open_section(&format!("{title}##{e}")) {
                    continue;
                }

                let mut missing = vec![];
                for fld in s.fields {
                    // A section may span elements (the Sun: LIGHTING and SUN_MESH).
                    let target = if fld.elem == element { Some(e) } else { self.elements_named(fld.elem).first().copied() };
                    if components && target.is_none_or(|t| !self.has_setting(t, fld)) {
                        continue;
                    }

                    let Some(target) = target else {
                        if !missing.contains(&fld.elem) {
                            missing.push(fld.elem);
                        }

                        continue;
                    };

                    if ctx.shows(fld) {
                        self.row(ins, &ctx, target, fld, gesture_base);
                    }
                }

                for elem in missing {
                    self.missing_row(ins, &mut ctx, elem);
                }

                if s.title == "Fog" && ctx.shows_all() && !components {
                    self.fog_curve(ins);
                }

                if clouds {
                    self.cloud_shapes(ins, &mut ctx, e, state, gesture_base);
                }

                if !s.each_element && ctx.shows_all() {
                    extra(s.title, ins);
                }
            }
        }

        ctx.title_match = !ctx.needle.is_empty() && ctx.has("Other attributes");
        self.inspect_other_attributes(ins, &ctx, gesture_base);
        self.ignored_elements(ins, &mut ctx);
        self.changes(ins, &mut ctx);
        if let Some(d) = ctx.deferred.take() {
            self.apply_deferred(d, state);
        }
    }

    /// One row of a field, its gesture keyed by its element and attribute (the same row while the filter or the folds change).
    fn row(&mut self, ins: &mut dyn Inspector, ctx: &RowContext, target: usize, f: &Field, gesture_base: u64) {
        let field = format!("{}#{target}.{}", f.elem, f.attr);
        self.environment_row(ins, ctx, target, f, &field, gesture_base ^ gesture_key(&field));
        if ins.gesture_ended() {
            self.history_mut().break_merge();
        }

        if ctx.attila_sun
            && (f.elem, f.attr) == ("SUN_MESH", "sun_texture")
            && let Some(name) = self.xml().get(target, "sun_texture")
            && attila_sun_texture(&name).is_none()
        {
            let have = SUN_TEXTURES.map(|t| t.rsplit('/').next().unwrap_or(t)).join(" and ");
            ins.warning_note(&format!(
                "The game has no sun texture '{name}': it has only {have} and takes one only when the name is exactly it, so this sun \
                 gets no texture (the viewport draws no disc){}.",
                if SUN_TEXTURES.iter().any(|t| t.ends_with(&format!("/{}.dds", name.to_ascii_lowercase()))) { "; add .dds" } else { "" }
            ));
        }
    }

    /// The row of an element the file lacks, with a button that adds it (empty, under the element the game's files put it in) when the file
    /// has that place.
    fn missing_row(&self, ins: &mut dyn Inspector, ctx: &mut RowContext, elem: &str) {
        ins.text("missing", &format!("no <{elem}>"), "this file has none");
        let Some(&(_, parent, name)) = PLACES.iter().find(|p| p.0 == elem) else { return };
        let parent = if parent.is_empty() { self.xml().roots().first().copied() } else { self.elements_named(parent).first().copied() };

        let Some(parent) = parent else { return };
        let tip = format!(
            "Adds <{elem} name='{name}' /> to the file. Its settings then show at the values the viewport assumes, and editing one writes \
             it into the element."
        );
        if ins.row_buttons(&[(&format!("add.{elem}"), glyph::PLUS, &tip, true)], "") == Some(0) {
            ctx.deferred = Some(Deferred::Add { parent, raw: format!("<{elem} name='{name}' />"), label: format!("Add <{elem}>") });
        }
    }

    /// A cloud layer's cloud shapes: a table of them (each one's chance of being taken, its weight and switch, buttons), then the picked
    /// one's (`state`) sprites as a top-down sketch and a table (a sprite a row), each with buttons to add, copy and delete.
    fn cloud_shapes(&mut self, ins: &mut dyn Inspector, ctx: &mut RowContext, plane: usize, state: &mut InspectState, gesture_base: u64) {
        if !cloud_rows_shown(ctx) {
            return;
        }

        let shapes = self.children_named(plane, "CLOUD");
        ins.section("Cloud shapes");
        let add = (format!("CLOUD_PLANE_MESH#{plane}.add_shape"), "Add a cloud shape with one sprite (after the others).");
        ins.hint(
            "The shapes the layer's clouds take: for every cloud it spawns, the game takes the first shape with Only on, else one picked by \
             the weights of the shapes with a sprite on. Click a shape to edit its sprites below.",
        );
        ins.reserve_row_buttons(1);
        let count = match shapes.len() {
            0 => "none: the layer draws no clouds".to_owned(),
            1 => "1 shape".to_owned(),
            n => format!("{n} shapes"),
        };
        ins.text(&format!("CLOUD_PLANE_MESH#{plane}.shapes"), "Shapes", &count);
        if ins.row_buttons(&[(&add.0, glyph::PLUS, add.1, true)], "") == Some(0) {
            ctx.deferred = Some(Deferred::AddCloud { plane });
        }

        if shapes.is_empty() {
            return;
        }

        let k = state.cloud_shape.get(&plane).copied().unwrap_or(0).min(shapes.len() - 1);
        let chances = self.shape_chances(&shapes);
        let columns = [
            ("Shape", "The shape's name. Click one to edit its sprites below.", 2.0),
            ("Sprites", "How many sprites the shape has, and how many of them are on.", 0.0),
            ("Weight", CLOUD_FIELDS[1].tip, 1.0),
            ("Only", CLOUD_FIELDS[0].tip, 0.0),
            ("Chance", "How many of the layer's clouds take this shape (wce_scene::clouds, as the game picks).", 1.0),
            ("", "", 0.0),
        ];
        if ins.begin_table(&format!("CLOUD_PLANE_MESH#{plane}.shape_table"), &columns) {
            for (i, &c) in shapes.iter().enumerate() {
                ins.table_row();
                ins.table_cell();
                let name = self.xml().get(c, "name").unwrap_or_default();
                ins.hint("Click to edit this shape's sprites below.");
                if ins.selectable(&format!("CLOUD#{c}.select"), &name, i == k) {
                    state.cloud_shape.insert(plane, i);
                }

                ins.table_cell();
                let sprites = self.children_named(c, "CLOUD_ELEMENT");
                let on = sprites.iter().filter(|&&e| self.flag(e, "enabled")).count();
                ins.hint(&format!("{} sprites, {on} of them on.", sprites.len()));
                let shown = if on == sprites.len() { on.to_string() } else { format!("{on} of {}", sprites.len()) };
                ins.text(&format!("CLOUD#{c}.sprites"), "Sprites", &shown);
                self.cell(ins, ctx, c, &CLOUD_FIELDS[1], gesture_base);
                self.cell(ins, ctx, c, &CLOUD_FIELDS[0], gesture_base);
                ins.table_cell();
                let (chance, why) = &chances[i];
                ins.hint(why);
                ins.text(&format!("CLOUD#{c}.chance"), "Chance", chance);
                ins.table_cell();
                let attrs = ["name", "this_cloud_only", "probability"].map(str::to_owned);
                self.revert_attrs(ins, c, &attrs, "the cloud shape", &format!("CLOUD#{c}"));
                let buttons = [
                    (&*format!("CLOUD#{c}.copy"), glyph::COPY, "Copy this shape and its sprites (the copy follows it).", true),
                    (&*format!("CLOUD#{c}.delete"), glyph::TRASH_2, "Delete this shape and its sprites.", true),
                ];
                match ins.row_buttons(&buttons, "") {
                    Some(0) => {
                        ctx.deferred = Some(Deferred::Op(Op::Duplicate, c));
                        state.cloud_shape.insert(plane, i + 1);
                    }
                    Some(1) => {
                        ctx.deferred = Some(Deferred::Op(Op::Remove, c));
                        state.cloud_shape.insert(plane, if i < k { k - 1 } else { k });
                    }
                    _ => {}
                }
            }

            ins.end_table();
        }

        self.sprites(ins, ctx, plane, shapes[k], state, gesture_base);
    }

    /// A cloud shape's sprites: their count with a button to add one, a top-down sketch, a table of them (a row each, with revert, copy
    /// and delete buttons), and a note on any sprite the game draws smaller than set.
    fn sprites(
        &mut self,
        ins: &mut dyn Inspector,
        ctx: &mut RowContext,
        plane: usize,
        shape: usize,
        state: &mut InspectState,
        gesture_base: u64,
    ) {
        let xml = self.xml();
        let name = xml.get(shape, "name").unwrap_or_default();
        // The far layer's textures are one tile: it ignores the row and column (`wce_scene::clouds`).
        let far = xml.get(plane, "name").unwrap_or_default().to_ascii_lowercase().contains("far");
        let sprites = self.children_named(shape, "CLOUD_ELEMENT");
        ins.section(&format!("Sprites of '{name}'"));
        ins.hint("The sprites of the shape: textured quads placed and sized in cells of the layer's grid.");
        ins.reserve_row_buttons(1);
        let on = sprites.iter().filter(|&&e| self.flag(e, "enabled")).count();
        let count =
            if sprites.is_empty() { "none: the game never takes this shape".to_owned() } else { format!("{}, {on} on", sprites.len()) };
        ins.text(&format!("CLOUD#{shape}.sprite_count"), "Sprites", &count);
        let tip = "Add a sprite to the shape (after the others).";
        if ins.row_buttons(&[(&format!("CLOUD#{shape}.add_sprite"), glyph::PLUS, tip, true)], "") == Some(0) {
            let raw = NEW_SPRITE.replace("{n}", &(sprites.len() + 1).to_string());
            ctx.deferred = Some(Deferred::Add { parent: shape, raw, label: "Add a cloud sprite".to_owned() });
        }

        if sprites.is_empty() {
            return;
        }

        // The sprite under the mouse on the last frame, in the sketch or the table, is marked in both.
        let hover = state.sprite_hover.and_then(|e| sprites.iter().position(|&s| s == e));
        let mut hovered = None;
        let squares = sprites.iter().enumerate().map(|(n, &s)| self.sprite_square(s, n)).collect::<Vec<_>>();
        ins.hint(
            "The shape from above: a square per sprite at its x and z, as big as the game draws it (size, at most 4), in cells of the \
             layer's grid (a line every cell). Fill: texture 1, texture 2, or grey for either; an outline only: off; a warning outline: \
             drawn smaller than set. Each cloud is turned by up to the layer's cloud_rotation, so north is not fixed.",
        );
        if let Some(i) = ins.sketch(&format!("CLOUD#{shape}.sketch"), "Layout", &squares, hover) {
            hovered = Some(sprites[i]);
        }

        let fields = SPRITE_FIELDS.iter().filter(|f| !far || !matches!(f.attr, "texture_row" | "texture_column")).collect::<Vec<_>>();
        let mut columns = vec![("#", "The sprite's number (its name in the tooltip); the sketch writes it in its square.", 0.0)];
        for f in &fields {
            // The switch as wide as its box; a combo box shows "any", 1 or 2 (narrower than a number).
            let weight = match f.kind {
                Kind::Bool => 0.0,
                Kind::Choice(_) => 0.7,
                _ => 1.0,
            };
            columns.push((f.label, f.tip, weight));
        }

        columns.push(("", "", 0.0));
        if ins.begin_table(&format!("CLOUD#{shape}.sprite_table"), &columns) {
            for (n, &s) in sprites.iter().enumerate() {
                if ins.table_row() {
                    hovered = Some(s);
                }

                if hover == Some(n) {
                    ins.highlight_row();
                }

                ins.table_cell();
                ins.hint(&format!("'{}'", self.xml().get(s, "name").unwrap_or_default()));
                ins.text(&format!("CLOUD_ELEMENT#{s}.sprite"), "Sprite", &(n + 1).to_string());
                for f in &fields {
                    self.cell(ins, ctx, s, f, gesture_base);
                }

                ins.table_cell();
                let attrs = SPRITE_FIELDS.iter().map(|f| f.attr.to_owned()).chain(["name".to_owned()]).collect::<Vec<_>>();
                self.revert_attrs(ins, s, &attrs, &format!("sprite {}", n + 1), &format!("CLOUD_ELEMENT#{s}"));
                let buttons = [
                    (&*format!("CLOUD_ELEMENT#{s}.copy"), glyph::COPY, "Copy this sprite (the copy follows it).", true),
                    (&*format!("CLOUD_ELEMENT#{s}.delete"), glyph::TRASH_2, "Delete this sprite.", true),
                ];
                match ins.row_buttons(&buttons, "") {
                    Some(0) => ctx.deferred = Some(Deferred::Op(Op::Duplicate, s)),
                    Some(1) => ctx.deferred = Some(Deferred::Op(Op::Remove, s)),
                    _ => {}
                }
            }

            ins.end_table();
        }

        state.sprite_hover = hovered;
        for (n, &s) in sprites.iter().enumerate() {
            let size = self.number_attr(s, "scale");
            if size > MAX_SPRITE_SCALE {
                ins.warning_note(&format!("Sprite {}: size {size} is drawn at {MAX_SPRITE_SCALE}, the game's limit.", n + 1));
            }
        }

        if far {
            ins.hint("");
            ins.text(
                &format!("CLOUD#{shape}.far_note"),
                "Tile",
                "the far layer's textures are one tile: its sprites' texture_row and texture_column are not used",
            );
        }
    }

    /// One cell of a table row: the field's widget without its revert button (the row has one for all its cells).
    fn cell(&mut self, ins: &mut dyn Inspector, ctx: &RowContext, target: usize, f: &Field, gesture_base: u64) {
        ins.table_cell();
        let field = format!("{}#{target}.{}", f.elem, f.attr);
        self.edit_row(ins, ctx, target, f, &field, gesture_base ^ gesture_key(&field));
        if ins.gesture_ended() {
            self.history_mut().break_merge();
        }
    }

    /// A sprite as the sketch draws it: at (x, z), as big as the game draws it.
    fn sprite_square(&self, s: usize, n: usize) -> SketchSquare {
        let scale = self.number_attr(s, "scale");
        let (x, y, z) = (self.number_attr(s, "offset_x"), self.number_attr(s, "offset_y"), self.number_attr(s, "offset_z"));
        let texture = self.number_attr(s, "texture_index");
        let on = self.flag(s, "enabled");
        let tone = match texture {
            _ if !on => SketchTone::Off,
            1.0 => SketchTone::Accent,
            2.0 => SketchTone::Text,
            _ => SketchTone::Dim,
        };
        let texture = match texture {
            t if t == 1.0 || t == 2.0 => format!("texture {t}"),
            _ => "either texture".to_owned(),
        };
        let drawn = if scale > MAX_SPRITE_SCALE { format!(" (drawn at {MAX_SPRITE_SCALE})") } else { String::new() };
        let name = self.xml().get(s, "name").unwrap_or_default();
        SketchSquare {
            centre: [x, z],
            side: scale.clamp(0.0, MAX_SPRITE_SCALE),
            tone,
            warn: scale > MAX_SPRITE_SCALE,
            label: (n + 1).to_string(),
            tip: format!(
                "Sprite {} '{name}'{}\nsize {scale}{drawn}\nx {x}, y {y} (up), z {z}\n{texture}",
                n + 1,
                if on { "" } else { ", off" }
            ),
        }
    }

    /// Each shape's chance of being taken for a cloud, and why, as the game picks (`wce_scene::clouds`, fn 0x1905f60): the first shape
    /// with this_cloud_only on is taken for every cloud; else a shape with a sprite on is taken by its probability over the sum of
    /// theirs.
    fn shape_chances(&self, shapes: &[usize]) -> Vec<(String, String)> {
        let usable =
            shapes.iter().map(|&c| self.children_named(c, "CLOUD_ELEMENT").iter().any(|&e| self.flag(e, "enabled"))).collect::<Vec<_>>();
        if let Some(only) = shapes.iter().position(|&c| self.flag(c, "this_cloud_only")) {
            let name = self.xml().get(shapes[only], "name").unwrap_or_default();
            return (0..shapes.len())
                .map(|i| match i {
                    _ if i != only => ("never".to_owned(), format!("'{name}' has Only on: the game takes it for every cloud.")),
                    _ if usable[i] => ("always".to_owned(), "Only is on: the game takes this shape for every cloud.".to_owned()),
                    _ => {
                        ("always, empty".to_owned(), "Only is on, but no sprite of the shape is on: the layer draws no clouds.".to_owned())
                    }
                })
                .collect();
        }

        let weights = shapes.iter().map(|&c| self.number_attr(c, "probability")).collect::<Vec<_>>();
        let total: f32 = weights.iter().zip(&usable).filter(|(_, u)| **u).map(|(w, _)| *w).sum();
        weights
            .iter()
            .zip(&usable)
            .map(|(&w, &u)| match () {
                _ if !u => ("never".to_owned(), "No sprite of the shape is on: the game never takes it.".to_owned()),
                _ if w <= 0.0 || total <= 0.0 => ("never".to_owned(), "Its weight is 0: the game never takes it.".to_owned()),
                _ => {
                    let p = w / total * 100.0;
                    let shown = if p < 1.0 { format!("{p:.1} %") } else { format!("{p:.0} %") };
                    (
                        shown,
                        format!(
                            "Its weight ({w}) over the sum of the weights of the shapes with a sprite on ({total}): the share of the \
                             layer's clouds that take it."
                        ),
                    )
                }
            })
            .collect()
    }

    /// A number attribute of an element (true: 1), 0 when it is missing or not a number.
    fn number_attr(&self, elem: usize, attr: &str) -> f32 {
        match self.attr_value(elem, attr) {
            Some((_, v)) if v.kind == ValueKind::Bool => f32::from(u8::from(v.b)),
            Some((_, v)) if matches!(v.kind, ValueKind::Int | ValueKind::Float) => v.f.first().copied().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    /// A switch attribute of an element: true, or a number other than 0.
    fn flag(&self, elem: usize, attr: &str) -> bool {
        self.number_attr(elem, attr) != 0.0
    }

    /// The elements of the file the game ignores, counted, each with why.
    fn ignored_elements(&self, ins: &mut dyn Inspector, ctx: &mut RowContext) {
        let found = IGNORED_ELEMENTS
            .iter()
            .map(|&(name, why)| (name, why, self.elements_named(name).len()))
            .filter(|&(_, _, n)| n > 0)
            .collect::<Vec<_>>();
        ctx.title_match = !ctx.needle.is_empty() && ctx.has("Ignored by the game");
        if found.is_empty() || !(ctx.shows_all() || found.iter().any(|(name, _, _)| ctx.has(name))) {
            return;
        }

        if !ins.open_section("Ignored by the game") {
            return;
        }

        for (name, why, n) in found {
            ins.hint(why);
            ins.text(&format!("ignored.{name}"), &format!("<{name}>"), &format!("{n} in this file"));
        }
    }

    /// Every attribute edited since the file was opened or saved (or since the last structural edit), with its value then and now and a
    /// revert button.
    fn changes(&mut self, ins: &mut dyn Inspector, ctx: &mut RowContext) {
        if !self.xml().modified() {
            return;
        }

        let xml = self.xml();
        let rows = xml
            .elements()
            .iter()
            .enumerate()
            .flat_map(|(e, el)| el.attrs.iter().enumerate().map(move |(a, at)| (e, a, at)))
            .filter(|&(e, a, _)| xml.attr_modified(e, a))
            .map(|(e, a, at)| {
                let path = format!("{} @{}", xml.path_of(e), at.name);
                let was = if at.appended { "(added)".to_owned() } else { text(&decode_entities(xml.original_raw(e, a))) };
                (e, a, at.appended, path, at.name.clone(), was, text(&decode_entities(xml.attr_raw(e, a))))
            })
            .collect::<Vec<_>>();
        ctx.title_match = !ctx.needle.is_empty() && ctx.has("Changes");
        if !(ctx.shows_all() || rows.iter().any(|r| ctx.has(&r.3))) || !ins.open_section("Changes") {
            return;
        }

        let structural = xml.structural_edits();
        if structural > 0 {
            ins.hint(
                "Elements or attributes added, removed or moved rebuild the file's text: the edits listed are those since the last one, \
                 and reverting goes back to the file as it was then (File > Revert goes back to the saved file).",
            );
            ins.text("changes.structural", "Structural edits", &structural.to_string());
        }

        if rows.is_empty() {
            ins.text("changes.none", "Attribute edits", "none since the last structural edit");
        }

        for (e, a, appended, path, name, was, now) in rows {
            if !(ctx.shows_all() || ctx.has(&path)) {
                continue;
            }

            // The attribute's name as the label (a path does not fit the label column), its element after the values.
            let elem = self.xml().elements()[e].name.clone();
            ins.hint(&format!("{path}\n\nThe file had: {was}\nNow: {now}"));
            ins.reserve_row_buttons(1);
            ins.text(&format!("change.{e}.{a}"), &name, &format!("{was}  ->  {now}   ({elem})"));
            if !appended
                && ins.row_buttons(&[(&format!("change.{e}.{a}.revert"), glyph::UNDO_2, "Back to the file's value.", true)], "") == Some(0)
            {
                let raw = self.xml().original_raw(e, a).to_vec();
                self.set_attr(e, a, raw, 0);
            }
        }
    }

    /// Makes the structural edit a button asked for.
    fn apply_deferred(&mut self, d: Deferred, state: &mut InspectState) {
        let result = match d {
            Deferred::Add { parent, raw, label } => self.add_child_text(parent, raw.as_bytes(), &label).map(|_| ()),
            Deferred::Op(op, elem) => self.structural(op, elem, 0, "", "").map(|_| ()),
            Deferred::AddCloud { plane } => {
                let names = self.children_named(plane, "CLOUD").iter().filter_map(|&c| self.xml().get(c, "name")).collect::<Vec<_>>();
                let n = (1..).find(|n| !names.contains(&format!("Cloud {n}"))).unwrap_or(1);
                let count = self.children_named(plane, "CLOUD").len();
                self.add_child_text(plane, NEW_CLOUD.replace("{n}", &n.to_string()).as_bytes(), "Add a cloud shape")
                    .and_then(|shape| self.add_child_text(shape, NEW_SPRITE.replace("{n}", "1").as_bytes(), "Add a cloud sprite"))
                    .map(|_| {
                        self.join_last(2, "Add a cloud shape");
                        state.cloud_shape.insert(plane, count);
                    })
            }
        };

        if let Err(err) = result {
            log::warn(format!("weather Inspector: {err}"));
        }
    }

    /// The children of an element of a name, in file order.
    fn children_named(&self, elem: usize, name: &str) -> Vec<usize> {
        let els = self.xml().elements();
        els.get(elem).map_or_else(Vec::new, |el| el.children.iter().copied().filter(|&c| els[c].name == name).collect())
    }

    /// The Fog section's curve: the fog's opacity over flat ground by the distance from the point below a battle camera 25 m up, as the game's
    /// fog shader works it out (`wce_scene::environment::fog_opacity`), out to where it levels off.
    fn fog_curve(&self, ins: &mut dyn Inspector) {
        const CAMERA_HEIGHT: f32 = 25.0;
        const SAMPLES: usize = 96;
        let p = wce_scene::environment::read_environment(self.xml());
        let at = |r: f32| wce_scene::environment::fog_opacity(&p, r, CAMERA_HEIGHT, 0.0);

        // The x axis: past where the fog reaches 95 % of its strongest (or the clear distance), in round metres.
        let strongest = (0..=300).map(|k| at(k as f32 * 100.0)).fold(0.0f32, f32::max);
        let reach = (0..=300).map(|k| k as f32 * 100.0).find(|&r| at(r) >= strongest * 0.95).unwrap_or(30_000.0);
        let end = (reach.max(p.fog_clear_distance) * 1.2).clamp(500.0, 30_000.0);
        let end = (end / 500.0).ceil() * 500.0;
        let values = (0..=SAMPLES).map(|k| at(end * k as f32 / SAMPLES as f32)).collect::<Vec<_>>();
        ins.hint(
            "How thick the fog is over flat ground, by the distance from the spot below a battle camera 25 m up (0: none, top: \
             opaque), as the game's fog shader works it out from these settings: the distance fog, the height fog at the ground and the \
             clear distance's fade-in. The Weather scene panel's Fog distances rings the ground where it reaches 25, 50 and 75 %.",
        );
        ins.plot("fog_curve", "fog by distance", &[([0.75, 0.82, 1.0, 1.0], values)], &format!("{end:.0} m"));
    }

    /// True for an `<environment_file>` or a `<lighting_file>`, Warhammer III's format.
    pub fn is_component_format(&self) -> bool {
        is_component_format(self.xml())
    }

    /// The sections of the file's format.
    fn sections(&self) -> &'static [Section] {
        if self.is_component_format() { environment_file_sections::SECTIONS } else { SECTIONS }
    }

    /// True when `elem` holds a setting: one of its attributes, or its colour element.
    fn has_setting(&self, elem: usize, f: &Field) -> bool {
        match f.kind {
            Kind::ColourElement => !self.children_named(elem, f.attr).is_empty(),
            _ => field_attrs(f).iter().any(|a| self.xml().find_attr(elem, a).is_some()),
        }
    }

    /// True inside an `<environment_file>`'s material overrides, which "Other attributes" leaves out: their parameters are the bytes of a value.
    fn is_material_override(&self, elem: usize) -> bool {
        let els = self.xml().elements();
        std::iter::successors(Some(elem), |&e| els[e].parent).any(|e| els[e].name == "material_overrides")
    }

    /// True for a channel of a colour a section lists (`Kind::ColourElement`).
    fn is_listed_channel(&self, elem: usize, attr: &str) -> bool {
        let els = self.xml().elements();
        CHANNELS.contains(&attr)
            && els[elem].parent.is_some_and(|p| {
                let is_colour = |f: &Field| f.kind == Kind::ColourElement && f.elem == els[p].name && f.attr == els[elem].name;
                self.sections().iter().flat_map(|s| s.fields).any(is_colour)
            })
    }

    /// An attribute's name under "Other attributes". In an `<environment_file>` several components have a child of one name
    /// (`component_common`): its component is named too.
    fn other_label(&self, elem: usize, attr: &str) -> String {
        let els = self.xml().elements();
        match els[elem].parent {
            Some(p) if self.is_component_format() && els[p].parent.is_some() => format!("{}/{}.{attr}", els[p].name, els[elem].name),
            _ => format!("{}.{attr}", els[elem].name),
        }
    }

    /// The elements of a name, in file order.
    fn elements_named(&self, name: &str) -> Vec<usize> {
        self.xml().elements().iter().enumerate().filter(|(_, e)| e.name == name).map(|(i, _)| i).collect()
    }

    /// The attributes of the section elements that no section lists, edited as they are written.
    fn inspect_other_attributes(&mut self, ins: &mut dyn Inspector, ctx: &RowContext, gesture_base: u64) {
        let components = self.is_component_format();
        let sections = self.sections();
        let listed = |elem: &str, attr: &str| {
            sections.iter().flat_map(|s| s.fields).any(|f| {
                f.elem == elem
                    && match f.kind {
                        Kind::Trio(suffixes) => suffixes.iter().any(|s| attr == format!("{}{s}", f.attr)),
                        _ => f.attr == attr,
                    }
            })
        };

        let mut rows = vec![];
        for (e, el) in self.xml().elements().iter().enumerate() {
            let shown = if components { !self.is_material_override(e) } else { SECTION_ELEMENTS.contains(&el.name.as_str()) };
            if !shown {
                continue;
            }

            for attr in &el.attrs {
                let skipped = if components {
                    attr.name == "serialise_version" || self.is_listed_channel(e, &attr.name)
                } else {
                    attr.name == "name"
                };
                if skipped || listed(&el.name, &attr.name) {
                    continue;
                }

                let label = self.other_label(e, &attr.name);
                if ctx.shows_all() || ctx.has(&label) {
                    rows.push((e, el.name.clone(), attr.name.clone(), label));
                }
            }
        }

        if rows.is_empty() {
            return;
        }

        if !ins.open_section("Other attributes") {
            return;
        }

        for (e, elem, attr, label) in rows {
            let Some((_, mut v)) = self.attr_value(e, &attr) else { continue };
            let field = format!("other.{elem}#{e}.{attr}");
            let gesture = gesture_base ^ gesture_key(&field);
            if components {
                ins.hint(&format!("{label}: what the game does with it is not known."));
            } else {
                let note = IGNORED
                    .iter()
                    .find(|(el, at, _)| *el == elem && *at == attr)
                    .map_or("Not one of the settings the game reads for an effect.", |i| i.2);
                ins.hint(note);
            }

            ins.reserve_row_buttons(1);
            let was_int = v.kind == ValueKind::Int;
            let changed = match v.kind {
                ValueKind::Bool => ins.edit_bool(&field, &label, &mut v.b),
                ValueKind::Int | ValueKind::Float => {
                    let mut x = v.f.first().copied().unwrap_or(0.0);
                    ins.format_next(FLOAT_FORMAT);
                    let speed = (x.abs() * 0.005).max(0.001);
                    // Warhammer III's files write "no limit" as 3.4e30: the first drag does not pull it into the range.
                    let limit = x.abs().max(1e9);
                    let changed = ins.edit_float(&field, &label, &mut x, speed, -limit, limit);
                    if changed {
                        v = number(x, was_int, v.style);
                    }

                    changed
                }

                ValueKind::Rgb => edit_array::<3>(&mut v.f, |c| ins.edit_color3(&field, &label, c)),
                ValueKind::Argb => edit_array::<4>(&mut v.f, |c| ins.edit_color4(&field, &label, c)),
                ValueKind::Variance => edit_array::<2>(&mut v.f, |c| ins.edit_float2(&field, &label, c, 0.01)),
                ValueKind::Euler => edit_array::<3>(&mut v.f, |c| ins.edit_float3(&field, &label, c, 0.01)),
                ValueKind::String => ins.edit_string(&field, &label, &mut v.s),
            };

            if changed && let Some(at) = self.xml().find_attr(e, &attr) {
                self.write_value(e, &attr, Some(at), &v, gesture);
            }

            self.revert_attrs(ins, e, std::slice::from_ref(&attr), &label, &field);

            if ins.gesture_ended() {
                self.history_mut().break_merge();
            }
        }
    }
}

/// A number written back: a whole number stays an integer when the file wrote it as one.
fn number(x: f32, was_int: bool, style: NumStyle) -> EnvValue {
    if was_int && x == x.round() && x.abs() < 1e15 {
        EnvValue { kind: ValueKind::Int, i: x as i64, f: vec![x], ..Default::default() }
    } else {
        EnvValue { style, ..num(x) }
    }
}
