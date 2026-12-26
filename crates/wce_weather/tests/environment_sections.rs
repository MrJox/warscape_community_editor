//! The Inspector of an environment file by effect (`XmlFileDocument::inspect_environment`): sections and tooltips, toggles, a setting the file
//! lacks being added when edited, whole numbers staying integers, and edits changing only their own spans of the file.

use std::path::PathBuf;

use wce_editor_core::document::Document;
use wce_editor_core::inspector::{InspectTarget, Inspector};
use wce_weather::environment_sections::InspectState;
use wce_weather::xml_file_document::{Source, XmlFileDocument};

const FILE: &str = "<SCENE name='Scene'>\n\
  <LIGHTING name='Lighting' sun_colour='rgb(1.0,0.5,0.25)' sun_direction='euler(0,3.141593,0)'/>\n\
  <FOG name='Fog' fog_distance_strength='3' terrain_relative_height_fog='true' volume_fog_colour='argb(0.5,0.5,0.5,0.0039)'>\n\
    <DEPTH_OF_FIELD name='Depth Of Field' use_DOF='false' DOF_focus='variance(0.3,40)'/>\n\
    <HDR name='HDR' low_tones_bias='0.3' low_tones_bias_red='0.4'/>\n\
  </FOG>\n\
  <POST_PROCESSING name='Post Processing' brightness_r='1' brightness_g='1' brightness_b='1'/>\n\
</SCENE>\n";

/// What one pass of the Inspector asks for, and the edits it is told the user made.
#[derive(Default)]
struct Script {
    target: InspectTarget,
    sections: Vec<String>,
    rows: Vec<String>,
    hints: Vec<String>,
    dims: Vec<String>,

    /// The read-only rows asked for: field, value.
    texts: Vec<(String, String)>,

    /// (field suffix, value) the next pass reports as edited.
    set_float: Vec<(&'static str, f32)>,
    set_trio: Vec<(&'static str, [f32; 3])>,
    set_colour: Vec<(&'static str, [f32; 3])>,
    toggle: Vec<&'static str>,

    /// (field suffix, index) the next pass reports as picked in a combo box.
    pick: Vec<(&'static str, i32)>,

    /// The combo boxes asked for: field, choices, the index shown.
    choices: Vec<(String, Vec<String>, i32)>,
    notes: Vec<String>,

    /// Buttons (field suffixes) the next pass reports as clicked, and every button asked for (field, enabled).
    press: Vec<&'static str>,
    buttons: Vec<(String, bool)>,
    pending_hint: String,
    pending_dim: bool,
    ended: bool,
}

impl Script {
    fn row(&mut self, field: &str) {
        self.rows.push(field.to_owned());
        let hint = std::mem::take(&mut self.pending_hint);
        self.hints.push(hint);
        if std::mem::take(&mut self.pending_dim) {
            self.dims.push(field.to_owned());
        }
    }
}

impl Inspector for Script {
    fn target(&self) -> InspectTarget {
        self.target
    }

    fn set_target(&mut self, target: InspectTarget) {
        self.target = target;
    }

    fn hint(&mut self, text: &str) {
        self.pending_hint = text.to_owned();
    }

    fn dim_next(&mut self) {
        self.pending_dim = true;
    }

    fn section(&mut self, title: &str) {
        self.sections.push(title.to_owned());
    }

    fn text(&mut self, field: &str, _: &str, value: &str) {
        self.row(field);
        self.texts.push((field.to_owned(), value.to_owned()));
    }

    fn edit_float(&mut self, field: &str, _: &str, v: &mut f32, _: f32, _: f32, _: f32) -> bool {
        self.row(field);
        let hit = self.set_float.iter().find(|(s, _)| field.ends_with(s)).map(|(_, x)| *x);
        self.ended = hit.is_some();
        match hit {
            Some(x) => {
                *v = x;
                true
            }

            None => false,
        }
    }

    fn edit_float3(&mut self, field: &str, _: &str, v: &mut [f32; 3], _: f32) -> bool {
        self.row(field);
        let hit = self.set_trio.iter().find(|(s, _)| field.ends_with(s)).map(|(_, x)| *x);
        self.ended = hit.is_some();
        match hit {
            Some(x) => {
                *v = x;
                true
            }

            None => false,
        }
    }

    fn edit_float2(&mut self, field: &str, _: &str, _: &mut [f32; 2], _: f32) -> bool {
        self.row(field);
        false
    }

    fn edit_int(&mut self, field: &str, _: &str, _: &mut i64, _: f32) -> bool {
        self.row(field);
        false
    }

    fn edit_color3(&mut self, field: &str, _: &str, v: &mut [f32; 3]) -> bool {
        self.row(field);
        let hit = self.set_colour.iter().find(|(s, _)| field.ends_with(s)).map(|(_, x)| *x);
        self.ended = hit.is_some();
        if let Some(x) = hit {
            *v = x;
        }

        hit.is_some()
    }

    fn edit_color4(&mut self, field: &str, _: &str, _: &mut [f32; 4]) -> bool {
        self.row(field);
        false
    }

    fn edit_bool(&mut self, field: &str, _: &str, v: &mut bool) -> bool {
        self.row(field);
        let hit = self.toggle.iter().any(|s| field.ends_with(s));
        self.ended = hit;
        if hit {
            *v = !*v;
        }

        hit
    }

    fn edit_string(&mut self, field: &str, _: &str, _: &mut String) -> bool {
        self.row(field);
        false
    }

    fn edit_choice(&mut self, field: &str, _: &str, index: &mut i32, choices: &[String]) -> bool {
        self.row(field);
        self.choices.push((field.to_owned(), choices.to_vec(), *index));
        match self.pick.iter().find(|(s, _)| field.ends_with(s)) {
            Some((_, i)) => {
                *index = *i;
                true
            }

            None => false,
        }
    }

    fn button(&mut self, field: &str, _: &str, enabled: bool) -> bool {
        self.buttons.push((field.to_owned(), enabled));
        enabled && self.press.iter().any(|p| field.ends_with(p))
    }

    fn warning_note(&mut self, text: &str) {
        self.notes.push(text.to_owned());
    }

    fn gesture_ended(&mut self) -> bool {
        std::mem::take(&mut self.ended)
    }
}

fn document() -> XmlFileDocument {
    XmlFileDocument::new(Source::default(), FILE.as_bytes().to_vec(), PathBuf::new()).expect("parses")
}

fn saved(d: &XmlFileDocument) -> String {
    String::from_utf8(d.xml().save()).expect("utf-8")
}

#[test]
fn sections_by_effect_with_tooltips() {
    let mut d = document();
    let mut s = Script::default();
    d.inspect_environment(&mut s);
    for title in [
        "Sun",
        "Ambient light",
        "Fog",
        "Exposure and tone mapping",
        "Colour grading",
        "Depth of field",
        "Water",
        "Wind and snow",
        "Other attributes",
    ] {
        assert!(s.sections.iter().any(|t| t == title), "section {title} in {:?}", s.sections);
    }

    // The file has no SKYGEN: the Sky section says so instead of inventing rows.
    assert!(s.rows.iter().any(|r| r == "missing"));
    assert!(!s.rows.iter().any(|r| r.contains("sky_colour")));

    // No two rows share an id (Dear ImGui would route a click to the wrong widget).
    let mut ids = s.rows.iter().filter(|r| *r != "missing").collect::<Vec<_>>();
    ids.sort();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "row ids are unique");

    // Every row of a setting has a tooltip.
    for (row, hint) in s.rows.iter().zip(&s.hints) {
        if row != "missing" {
            assert!(!hint.is_empty(), "{row} has a tooltip");
        }
    }

    // What the file lacks is dim: ambient_scale is in no element of the file's LIGHTING; sun_colour is there.
    assert!(s.dims.iter().any(|r| r.ends_with("ambient_scale")));
    assert!(!s.dims.iter().any(|r| r.ends_with("sun_colour")));

    // The legacy single tone bias is listed apart, with why the battle game ignores it.
    let other = s.rows.iter().position(|r| r.starts_with("other.") && r.ends_with(".low_tones_bias")).expect("legacy row");
    assert!(s.hints[other].contains("Not read by the battle game"));
    assert!(!d.modified());
}

#[test]
fn a_toggle_flips_the_file_and_undoes() {
    let mut d = document();
    let mut s = Script { toggle: vec!["use_DOF"], ..Default::default() };
    d.inspect_environment(&mut s);
    assert_eq!(saved(&d), FILE.replace("use_DOF='false'", "use_DOF='true'"));
    assert!(d.modified());
    assert_eq!(d.history().size(), 1);

    // A second click is a second entry (a toggle never merges into the one before it).
    let mut s = Script { toggle: vec!["use_DOF"], ..Default::default() };
    d.inspect_environment(&mut s);
    assert_eq!(saved(&d), FILE);
    assert_eq!(d.history().size(), 2);

    assert!(d.history_mut().undo());
    assert!(saved(&d).contains("use_DOF='true'"));
    assert!(d.history_mut().undo());
    assert_eq!(saved(&d), FILE);
}

#[test]
fn a_setting_the_file_lacks_is_added_when_edited() {
    let mut d = document();
    let mut s = Script { set_float: vec![("fog_height_top", 12.5)], ..Default::default() };
    d.inspect_environment(&mut s);
    assert!(s.dims.iter().any(|r| r.ends_with("fog_height_top")));
    assert!(saved(&d).contains("fog_height_top='12.5'"), "{}", saved(&d));

    // The next frames of the drag edit the attribute that now exists, as one more undo entry.
    let before = d.history().size();
    for x in [13.0, 14.0, 15.0] {
        let mut s = Script { set_float: vec![("fog_height_top", x)], ..Default::default() };
        d.inspect_environment(&mut s);
    }

    assert!(saved(&d).contains("fog_height_top='15'"));
    assert!(d.history().size() <= before + 3);
    while d.history_mut().undo() {}
    assert_eq!(saved(&d), FILE);
}

#[test]
fn whole_numbers_stay_integers() {
    let mut d = document();
    let mut s = Script { set_float: vec![("fog_distance_strength", 4.0)], ..Default::default() };
    d.inspect_environment(&mut s);
    assert!(saved(&d).contains("fog_distance_strength='4'"));

    let mut s = Script { set_float: vec![("fog_distance_strength", 2.5)], ..Default::default() };
    d.inspect_environment(&mut s);
    assert!(saved(&d).contains("fog_distance_strength='2.5'"));
}

#[test]
fn three_channel_rows_write_only_the_changed_channel() {
    let mut d = document();
    let mut s = Script { set_trio: vec![("brightness", [1.0, 1.2, 1.0])], ..Default::default() };
    d.inspect_environment(&mut s);
    assert_eq!(saved(&d), FILE.replace("brightness_g='1'", "brightness_g='1.2'"));

    // A channel the file lacks (the HDR's green tone bias) is added alone.
    let mut s = Script { set_trio: vec![("low_tones_bias", [0.4, 0.25, 0.5])], ..Default::default() };
    d.inspect_environment(&mut s);
    let out = saved(&d);
    assert!(
        out.contains("low_tones_bias_green='0.25'")
            && out.contains("low_tones_bias_blue='0.5'")
            && out.contains("low_tones_bias_red='0.4'"),
        "{out}"
    );
}

#[test]
fn edit_setting_writes_as_the_inspector_and_joins_into_one_entry() {
    let mut d = document();
    let start = d.history().position();

    // A setting the file lacks is added; one it has keeps its spans and its integer style.
    d.edit_setting("LIGHTING", "sun_direction_azimuth", 0, |f| f[0] = 135.0).expect("azimuth");
    d.edit_setting("FOG", "fog_distance_strength", 0, |f| f[0] = 5.0).expect("strength");
    assert_eq!(d.history().position() - start, 2);
    d.join_last(2, "Two at once");
    assert_eq!(d.history().position() - start, 1, "one undo entry");
    assert!(saved(&d).contains("fog_distance_strength='5'"));

    // A pair keeps its other half.
    d.edit_setting("DEPTH_OF_FIELD", "DOF_focus", 0, |f| f[0] = 12.5).expect("focus");
    let p = wce_scene::environment::read_environment(d.xml());
    assert_eq!(p.sun_azimuth, 135.0);
    assert_eq!(p.dof_focus, [12.5, 40.0]);

    // Not a setting of the sections, or an element the file lacks.
    assert!(d.edit_setting("LIGHTING", "nonsense", 0, |_| {}).is_err());
    assert!(d.edit_setting("SKYGEN", "backscatter_decay", 0, |_| {}).is_err());

    // The joined entry undoes both.
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(saved(&d), FILE);
}

#[test]
fn a_mix_writes_the_numbers_of_the_blend() {
    use wce_scene::environment::{blend_environments, read_environment};
    const B: &str = r#"<SCENE name='Scene'>
  <LIGHTING name='Lighting' sun_colour='rgb(0.0,0.5,1.0)' sun_direction_azimuth='90' sun_direction_elevation='60'/>
  <FOG name='Fog' fog_distance_strength='5' terrain_relative_height_fog='false' volume_fog_colour='argb(0.5,0.5,0.5,0.0039)'>
    <DEPTH_OF_FIELD name='Depth Of Field' use_DOF='true' DOF_focus='variance(10,40)'/>
    <HDR name='HDR' low_tones_bias='0.3' low_tones_bias_red='0.4'/>
  </FOG>
  <POST_PROCESSING name='Post Processing' brightness_r='1' brightness_g='1' brightness_b='1'/>
</SCENE>
"#;
    let b = XmlFileDocument::new(Source::default(), B.as_bytes().to_vec(), PathBuf::new()).expect("parses");
    let (pa, pb) = (read_environment(document().xml()), read_environment(b.xml()));

    // Mixed with itself, or at its own end: the file as it was, byte for byte.
    let mut same = document();
    same.write_numbers_of(&blend_environments(&pa, &pa, 0.3));
    assert_eq!(saved(&same), FILE);
    let mut end = document();
    end.write_numbers_of(&blend_environments(&pa, &pb, 0.0));
    assert_eq!(saved(&end), FILE);

    // Part way, from the nearer file: its numbers are the mix's, its switches its own; a whole number stays whole where it lands whole.
    let mix = blend_environments(&pa, &pb, 0.4);
    let mut m = document();
    m.write_numbers_of(&mix);
    let got = read_environment(m.xml());
    assert!((got.sun_elevation - mix.sun_elevation).abs() < 1e-4, "{} {}", got.sun_elevation, mix.sun_elevation);
    assert!((got.sun_colour.z - mix.sun_colour.z).abs() < 1e-4);
    assert!((got.fog_distance_strength - mix.fog_distance_strength).abs() < 1e-4);
    assert_eq!(got.dof_focus, mix.dof_focus);
    assert_eq!(got.terrain_relative_height_fog, pa.terrain_relative_height_fog);
    assert_eq!(got.use_dof, pa.use_dof);
    assert!(saved(&m).contains("fog_distance_strength='3.8'"), "{}", saved(&m));
}

/// `definition_name` is a combo box of the definitions given; a name that is none of them is kept, offered last, with why; picking one
/// changes only that attribute's text. Without definitions it is text.
#[test]
fn definition_name_is_a_combo_of_the_definitions() {
    let text = "<SCENE name='Scene'>
  <WEATHER name='Weather' wind_dir_random='true' definition_name='Rain heavy' />
</SCENE>
";
    let mut d = XmlFileDocument::new(Source::default(), text.as_bytes().to_vec(), PathBuf::new()).expect("parses");
    let definitions = ["none".to_owned(), "rain heavy".to_owned()];

    let mut s = Script::default();
    d.inspect_environment_with(&mut s, &definitions, &mut InspectState::default(), &mut |_, _| {});
    let (_, choices, index) = s.choices.iter().find(|(f, _, _)| f.ends_with("definition_name")).expect("a combo box");
    assert_eq!(choices, &["none", "rain heavy", "Rain heavy  (not defined)"]);
    assert_eq!(*index, 2);
    assert!(s.notes.iter().any(|n| n.contains("differs only in case")), "{:?}", s.notes);
    assert!(!d.modified(), "showing it edits nothing");

    let mut s = Script { pick: vec![("definition_name", 1)], ..Script::default() };
    d.inspect_environment_with(&mut s, &definitions, &mut InspectState::default(), &mut |_, _| {});
    assert_eq!(saved(&d), text.replace("'Rain heavy'", "'rain heavy'"));

    let mut s = Script::default();
    d.inspect_environment(&mut s);
    assert!(s.choices.iter().all(|(f, _, _)| !f.ends_with("definition_name")), "no definitions: text");
    assert!(s.rows.iter().any(|f| f.ends_with("definition_name")));
}

/// A weather node with a cloud layer of two shapes (one sprite, two sprites), the node's old attributes and an old definition reference.
const CLOUDS: &str = "<SCENE name='Scene'>\n\
  <SCENE_NODE_LIST name='Nodes'>\n\
    <WEATHER_SCENE_NODE name='Weather Node' Enabled='true' weather_type='WT_DRY_BREEZE' lightning_strike_interval='0'>\n\
      <SKY_DOME name='Sky Dome'>\n\
        <CLOUD_PLANE_MESH name='Near Cloud Plane' grid_size='8' cloud_density='0.5'>\n\
          <CLOUD name='Cloud 1' this_cloud_only='false' probability='0.5' >\n\
            <CLOUD_ELEMENT name='Cloud Element 1' enabled='true' scale='2' offset_x='0' offset_y='0' offset_z='0' texture_index='2' texture_row='0' texture_column='0' />\n\
          </CLOUD>\n\
          <CLOUD name='Cloud 2' this_cloud_only='false' probability='1' >\n\
            <CLOUD_ELEMENT name='Cloud Element 1' enabled='true' scale='1' offset_x='1' offset_y='0' offset_z='0' texture_index='0' texture_row='1' texture_column='2' />\n\
            <CLOUD_ELEMENT name='Cloud Element 2' enabled='false' scale='1' offset_x='0' offset_y='0' offset_z='0' texture_index='0' texture_row='0' texture_column='0' />\n\
          </CLOUD>\n\
        </CLOUD_PLANE_MESH>\n\
      </SKY_DOME>\n\
    </WEATHER_SCENE_NODE>\n\
  </SCENE_NODE_LIST>\n\
  <WEATHER_DEFINITION_REF name='Weather' definition_name='Dry breezy' />\n\
</SCENE>\n";

fn cloud_document() -> XmlFileDocument {
    XmlFileDocument::new(Source::default(), CLOUDS.as_bytes().to_vec(), PathBuf::new()).expect("parses")
}

/// One pass of the Weather tool's Inspector (its state kept by the caller).
fn pass(d: &mut XmlFileDocument, state: &mut InspectState, s: &mut Script) {
    d.inspect_environment_with(s, &[], state, &mut |_, _| {});
}

/// The field of the first button asked for that starts and ends so (its element index is the file's).
fn button(s: &Script, start: &str, end: &str) -> &'static str {
    let f = s.buttons.iter().find(|(f, _)| f.starts_with(start) && f.ends_with(end)).map(|(f, _)| f.clone()).expect("a button");
    Box::leak(f.into_boxed_str())
}

/// The filter keeps the rows whose name has its text (any case), and every row of a section whose title has it.
#[test]
fn the_filter_narrows_the_rows() {
    let mut d = document();
    let mut state = InspectState { filter: "Fog_Height".to_owned(), ..Default::default() };
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    let settings = s.rows.iter().filter(|r| *r != "filter").collect::<Vec<_>>();
    assert!(!settings.is_empty());
    assert!(settings.iter().all(|r| r.contains("fog_height")), "{settings:?}");
    assert_eq!(s.sections, ["Fog"]);

    state.filter = "depth of".to_owned();
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    for attr in ["use_DOF", "DOF_focus", "DOF_blur_size"] {
        assert!(s.rows.iter().any(|r| r.ends_with(attr)), "{attr} in {:?}", s.rows);
    }

    assert!(!s.rows.iter().any(|r| r.contains("fog_")));
    assert!(!d.modified());
}

/// An edited row gets a revert button that puts the file's value back; the Changes section lists the edit meanwhile.
#[test]
fn an_edited_row_reverts_and_changes_list_it() {
    let mut d = document();
    let mut state = InspectState::default();
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    assert!(!s.buttons.iter().any(|(f, _)| f.ends_with(".revert")), "no revert button before an edit");
    assert!(!s.sections.iter().any(|t| t == "Changes"));

    let mut s = Script { set_float: vec![("fog_distance_strength", 5.0)], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert!(saved(&d).contains("fog_distance_strength='5'"));

    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    assert!(s.buttons.iter().any(|(f, _)| f.ends_with("fog_distance_strength.revert")));
    assert!(s.sections.iter().any(|t| t == "Changes"));
    assert!(s.rows.iter().any(|r| r.starts_with("change.")));

    let mut s = Script { press: vec!["fog_distance_strength.revert"], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert_eq!(saved(&d), FILE);

    // A trio reverts its three attributes as one undo entry.
    let mut s = Script { set_trio: vec![("brightness", [2.0, 3.0, 4.0])], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert_ne!(saved(&d), FILE);
    let mut s = Script { press: vec!["brightness.revert"], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert_eq!(saved(&d), FILE);
    assert!(d.history_mut().undo());
    assert!(saved(&d).contains("brightness_r='2'") && saved(&d).contains("brightness_b='4'"), "one entry: {}", saved(&d));
}

/// A section's missing element is added by its button, empty, where the game's files have it; one without that place has no button.
#[test]
fn a_missing_element_is_added() {
    let mut d = document();
    let mut s = Script { press: vec!["add.WEATHER"], ..Default::default() };
    d.inspect_environment(&mut s);
    assert!(saved(&d).contains("<WEATHER name='Weather' />"), "{}", saved(&d));

    let mut s = Script::default();
    d.inspect_environment(&mut s);
    assert!(s.rows.iter().any(|r| r.starts_with("WEATHER#") && r.ends_with(".wind_dir_random")));
    assert!(s.dims.iter().any(|r| r.ends_with(".wind_dir_random")), "shown at the default until edited");
    assert!(!s.buttons.iter().any(|(f, _)| f == "add.SKYGEN"), "no SKY_DOME to put it in");

    assert!(d.history_mut().undo());
    assert_eq!(saved(&d), FILE);
}

/// A cloud layer lists its shapes in a combo box; the picked one's settings and sprites are edited, copied, added and deleted.
#[test]
fn cloud_shapes_and_sprites() {
    let mut d = cloud_document();
    let mut state = InspectState::default();
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    let selects = s.buttons.iter().filter(|(f, _)| f.ends_with(".select")).map(|(f, _)| f.clone()).collect::<Vec<_>>();
    assert_eq!(selects.len(), 2, "a row per shape");
    let chances = |s: &Script| s.texts.iter().filter(|(f, _)| f.ends_with(".chance")).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    assert_eq!(chances(&s), ["33 %", "67 %"], "weights 0.5 and 1");
    let texture = s.choices.iter().find(|(f, _, _)| f.ends_with(".texture_index")).expect("a texture combo");
    assert_eq!(texture.2, 2, "texture_index='2' is the second texture");
    assert_eq!(s.rows.iter().filter(|r| r.ends_with(".sprite")).count(), 1, "the first shape's sprite");
    assert!(s.rows.iter().any(|r| r.ends_with(".offset_z")), "the offset a column each");
    assert!(!d.modified());

    // The second shape: its two sprites.
    let second: &'static str = Box::leak(selects[1].clone().into_boxed_str());
    let mut s = Script { press: vec![second], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    assert_eq!(s.rows.iter().filter(|r| r.ends_with(".sprite")).count(), 2);
    assert_eq!(s.texts.iter().find(|(f, _)| f.ends_with(".sprite_count")).map(|(_, v)| v.as_str()), Some("2, 1 on"));

    // A tile picked in a combo writes its index; only that attribute changes (the other sprite's column is already 0).
    let mut s = Script { pick: vec![("texture_column", 0)], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    let edited = CLOUDS.replace("texture_row='1' texture_column='2'", "texture_row='1' texture_column='0'");
    assert_eq!(saved(&d), edited);

    // The edited sprite's row has a revert button.
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    assert!(s.buttons.iter().any(|(f, _)| f.starts_with("CLOUD_ELEMENT#") && f.ends_with(".revert")));

    // Copy a sprite: three in the shape, then undone.
    let copy = button(&s, "CLOUD_ELEMENT#", ".copy");
    let mut s = Script { press: vec![copy], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert_eq!(saved(&d).matches("<CLOUD_ELEMENT").count(), 4);
    assert!(d.history_mut().undo());
    assert_eq!(saved(&d), edited);

    // Add a shape: a third, with one sprite, picked; one undo entry.
    let mut s = Script { press: vec![".add_shape"], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert!(saved(&d).contains("<CLOUD name='Cloud 3'"), "{}", saved(&d));
    assert_eq!(saved(&d).matches("<CLOUD_ELEMENT").count(), 4);
    assert_eq!(state.cloud_shape.values().next(), Some(&2));
    assert!(d.history_mut().undo());
    assert_eq!(saved(&d), edited);
    let mut s = Script { press: vec![".add_shape"], ..Default::default() };
    pass(&mut d, &mut state, &mut s);

    // Delete the third shape: back to the two.
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    let third = s.buttons.iter().filter(|(f, _)| f.starts_with("CLOUD#") && f.ends_with(".delete")).nth(2).expect("a third").0.clone();
    let mut s = Script { press: vec![Box::leak(third.into_boxed_str())], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    assert_eq!(saved(&d).matches("<CLOUD ").count(), 2);

    // A shape with Only on is taken for every cloud: the first one with it.
    let mut s = Script { toggle: vec!["this_cloud_only"], ..Default::default() };
    pass(&mut d, &mut state, &mut s);
    let mut s = Script::default();
    pass(&mut d, &mut state, &mut s);
    assert_eq!(chances(&s), ["always", "never"]);

    // "Cloud shapes" (and any of their columns) shows the shapes and the picked one's sprites, nothing else of the layer.
    for filter in ["Cloud Shapes", "texture_row"] {
        state.filter = filter.to_owned();
        let mut s = Script::default();
        pass(&mut d, &mut state, &mut s);
        assert!(s.rows.iter().any(|r| r.ends_with(".probability")), "{filter}");
        assert!(s.rows.iter().any(|r| r.ends_with(".texture_row")), "{filter}");
        assert!(!s.rows.iter().any(|r| r.ends_with(".cloud_density")), "{filter}");
    }
}

/// What the game ignores: the weather node's old attributes under Other attributes, saying so; the old elements listed apart.
#[test]
fn what_the_game_ignores_is_marked() {
    let mut d = cloud_document();
    let mut s = Script::default();
    d.inspect_environment(&mut s);
    for attr in ["weather_type", "lightning_strike_interval"] {
        let row = s.rows.iter().position(|r| r.starts_with("other.WEATHER_SCENE_NODE") && r.ends_with(attr)).expect("an other row");
        assert!(s.hints[row].starts_with("Ignored by the game"), "{attr}: {}", s.hints[row]);
    }

    assert!(s.sections.iter().any(|t| t == "Ignored by the game"));
    let row = s.rows.iter().position(|r| r == "ignored.WEATHER_DEFINITION_REF").expect("the reference listed");
    assert!(s.hints[row].contains("ignores"));
}

/// A sun_texture Attila's engine finds no texture for (`sundisk1`, as 27 of the game's files write it) gets a warning saying to add
/// `.dds`; `sundisk1.dds` none.
#[test]
fn a_sun_texture_the_game_cannot_find_is_marked() {
    let note = |texture: &str| {
        let file =
            format!("<SCENE name='Scene'>\n  <LIGHTING name='Lighting'/>\n  <SUN_MESH name='Sun' sun_texture='{texture}'/>\n</SCENE>\n");
        let mut d = XmlFileDocument::new(Source::default(), file.into_bytes(), PathBuf::new()).expect("parses");
        let mut state = InspectState { attila_sun: true, ..Default::default() };
        let mut s = Script::default();
        pass(&mut d, &mut state, &mut s);
        s.notes.into_iter().find(|n| n.contains("sun texture"))
    };

    assert!(note("sundisk1").is_some_and(|n| n.ends_with("; add .dds.")), "{:?}", note("sundisk1"));
    assert_eq!(note("sundisk1.dds"), None);
}

/// An `<environment_file>` (Warhammer III's format), made for these tests: its components, a setting no section lists, a
/// colour with an alpha.
const COMPONENTS: &str = "<environment_file serialise_version=\"11\" environment_prefab=\"\" time_of_day=\"12.000000\">\r\n\
  \t<lighting serialise_version=\"15\" sun_colour_scale=\"1000.000000\" sun_direction_azimuth=\"90.000000\" \
  sun_direction_elevation=\"45.000000\" sss_blur_amount=\"0\" sea_bed_light_scatter_red=\"0.100000\" \
  sea_bed_light_scatter_green=\"0.200000\" sea_bed_light_scatter_blue=\"0.300000\">\r\n\
  \t\t<sun_colour r=\"1.000000\" g=\"0.500000\" b=\"0.250000\" />\r\n\
  \t\t<deep_water_colour r=\"0.100000\" g=\"none\" b=\"0.300000\" />\r\n\
  \t\t<component_common serialise_version=\"1\" accumulate=\"true\" />\r\n\
  \t</lighting>\r\n\
  \t<fog serialise_version=\"8\" enabled=\"true\" density=\"2.000000\" from_a_later_version=\"0.5\">\r\n\
  \t\t<colour r=\"0.300000\" g=\"0.300000\" b=\"0.300000\" />\r\n\
  \t</fog>\r\n\
  \t<legacy_fog serialise_version=\"2\">\r\n\
  \t\t<volume_fog_colour r=\"0.100000\" g=\"0.200000\" b=\"0.300000\" a=\"1.000000\" />\r\n\
  \t</legacy_fog>\r\n\
  \t<material_overrides>\r\n\
  \t\t<override key=\"a.xml.material\"><value serialise_version=\"1\"><parameters>\
  <parameter serialise_version=\"1\" name=\"colour\" data=\"4,0,0,0,0\" /></parameters></value></override>\r\n\
  \t</material_overrides>\r\n\
</environment_file>\r\n";

fn components() -> XmlFileDocument {
    XmlFileDocument::new(Source::default(), COMPONENTS.as_bytes().to_vec(), PathBuf::new()).expect("parses")
}

#[test]
fn an_environment_file_shows_what_it_holds() {
    let mut d = components();
    let mut s = Script::default();
    d.inspect_environment(&mut s);
    assert_eq!(s.sections, ["Sun", "Fog", "Water", "Other attributes"]);

    // No row for what the file lacks: neither a dim default (the game's are not known) nor a missing element.
    assert!(s.dims.is_empty() && !s.rows.iter().any(|r| r == "missing"), "{:?}", s.rows);
    assert!(s.notes.iter().any(|n| n.contains("viewport does not draw this format")));

    // Every row has a tooltip, and no two share an id.
    assert!(s.hints.iter().all(|h| !h.is_empty()));
    let mut ids = s.rows.clone();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), s.rows.len());

    // Every attribute is in reach but the versions, the material overrides' bytes and the colours' channels (one row a colour).
    for other in ["environment_prefab", "time_of_day", "sss_blur_amount", "from_a_later_version", "accumulate", ".a"] {
        assert!(s.rows.iter().any(|r| r.starts_with("other.") && r.ends_with(other)), "{other} in {:?}", s.rows);
    }

    assert!(!s.rows.iter().any(|r| r.ends_with("serialise_version") || r.contains("parameter") || r.contains("override")));
    assert!(s.rows.iter().any(|r| r.starts_with("lighting#") && r.ends_with(".sun_colour")));
    assert!(!s.rows.iter().any(|r| r.starts_with("other.sun_colour")));

    // The filter finds what the rows show: a setting the file lacks leaves no empty section, and a nested one is found by its component.
    let filtered = |d: &mut XmlFileDocument, text: &str| {
        let mut s = Script::default();
        let mut state = InspectState { filter: text.to_owned(), ..Default::default() };
        d.inspect_environment_with(&mut s, &[], &mut state, &mut |_, _| {});
        (s.sections, s.rows.iter().filter(|r| r.starts_with("other.")).count())
    };
    assert_eq!(filtered(&mut d, "sun_flare").0, Vec::<String>::new());
    assert_eq!(filtered(&mut d, "lighting/component_common"), (vec!["Other attributes".to_owned()], 1));

    // A colour whose channel is no number is shown as such, not edited.
    assert!(s.texts.iter().any(|(r, v)| r.ends_with(".deep_water_colour") && v.starts_with("not a colour")));
    assert!(!d.modified());
    assert_eq!(saved(&d), COMPONENTS);
}

#[test]
fn an_environment_file_edit_changes_only_its_own_bytes() {
    let mut d = components();
    let mut s = Script { set_float: vec![("sun_direction_elevation", 18.0)], ..Default::default() };
    d.inspect_environment(&mut s);
    assert_eq!(saved(&d), COMPONENTS.replace("elevation=\"45.000000\"", "elevation=\"18.000000\""));

    // A colour: only the channels that changed, one undo entry, and Revert takes it back.
    let mut d = components();
    let edit = |g, b| Script { set_colour: vec![("sun_colour", [1.0, g, b])], ..Default::default() };
    d.inspect_environment(&mut edit(0.75, 0.125));
    let sun = COMPONENTS.replace("g=\"0.500000\" b=\"0.250000\"", "g=\"0.750000\" b=\"0.125000\"");
    assert_eq!(saved(&d), sun);
    assert_eq!(d.history().size(), 1);
    assert!(d.history_mut().undo());
    assert_eq!(saved(&d), COMPONENTS);

    // Reading a colour back as it is writes nothing.
    d.inspect_environment(&mut edit(0.5, 0.25));
    assert!(!d.modified());
    d.inspect_environment(&mut edit(0.75, 0.25));
    d.inspect_environment(&mut Script { press: vec!["sun_colour.revert"], ..Default::default() });
    assert_eq!(saved(&d), COMPONENTS);

    // The three channels in three attributes, and an attribute no section lists.
    let mut s = Script { set_trio: vec![("sea_bed_light_scatter", [0.1, 0.2, 0.4])], ..Default::default() };
    d.inspect_environment(&mut s);
    let mut s = Script { set_float: vec![("sss_blur_amount", 2.0)], ..Default::default() };
    d.inspect_environment(&mut s);
    let both = COMPONENTS.replace("blue=\"0.300000\"", "blue=\"0.400000\"").replace("amount=\"0\"", "amount=\"2\"");
    assert_eq!(saved(&d), both);
}

#[test]
fn an_environment_file_has_no_attila_settings() {
    // What moves the sun or mixes two files writes Attila's settings: refused here, and nothing is added to the file.
    let mut d = components();
    assert!(d.is_component_format() && !document().is_component_format());
    let lighting = COMPONENTS.replace("environment_file", "lighting_file").into_bytes();
    assert!(XmlFileDocument::new(Source::default(), lighting, PathBuf::new()).unwrap().is_component_format());
    assert!(d.edit_setting("LIGHTING", "sun_direction_azimuth", 0, |f| f[0] = 1.0).is_err());
    d.write_numbers_of(&Default::default());
    assert_eq!(saved(&d), COMPONENTS);
}
