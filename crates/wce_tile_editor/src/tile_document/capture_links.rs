//! What a capture location is linked with, shown while one of them is selected: its buildings (the towers and gates whose
//! `capture_location` is its name, as TEd and the exports link them) outlined in [`LINKED_COLOUR`], with a line to each.

use std::collections::BTreeSet;

use wce_editor_core::document::Document;
use wce_foundation::math::Float3;
use wce_scene::render_scene::{OverlayVertex, SourceRef, overlay_colour};

use super::{Tile, TileDocument, elem_of, item_of};

/// The outline of what belongs with the selection, and the lines to it: a light blue apart from the selection's yellow, over the
/// buildings and the ground alike.
pub const LINKED_COLOUR: [f32; 4] = [0.25, 0.85, 1.0, 1.0];

/// How high over their places the lines run (metres), clear of the ground they start and end on.
const LINE_LIFT: f32 = 1.0;

/// The lines in steps no longer than this (metres), each end on the ground: a straight one went under the hills between.
const LINE_STEP: f32 = 8.0;

/// A capture location and the buildings it is linked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureLinks {
    pub location: usize,
    pub buildings: Vec<usize>,
}

/// The lines of the selection's capture links with what they were worked out for (`Tile::highlight_key`).
pub(crate) type CaptureLines = ((Vec<usize>, u64), Vec<OverlayVertex>);

impl Tile {
    /// The capture locations the selected elements belong to: a capture location (or its boundary) itself, a building the ones it names.
    /// Only the shown buildings; the location may be hidden (the logic layers often are), its buildings still belong together.
    pub fn capture_links(&self, selected: &[usize]) -> Vec<CaptureLinks> {
        let sc = self.tscene();
        let els = sc.doc().elements();
        let (mut locations, mut names) = (BTreeSet::new(), BTreeSet::new());
        for &e in selected.iter().filter(|&&e| e < els.len()) {
            match sc.type_of(e) {
                "CaptureLocationInstance" => _ = locations.insert(e),
                "CaptureLocationPolygonInstance" => {
                    let holder =
                        std::iter::successors(els[e].parent, |&p| els[p].parent).find(|&p| sc.type_of(p) == "CaptureLocationInstance");
                    locations.extend(holder);
                }

                "BUILDING_INSTANCE" => names.extend(sc.get(e, "capture_location").filter(|c| !c.trim().is_empty())),
                _ => {}
            }
        }

        if locations.is_empty() && names.is_empty() {
            return vec![];
        }

        if !names.is_empty() {
            locations.extend(sc.find_all("CaptureLocationInstance").into_iter().filter(|&c| names.contains(&sc.name(c))));
        }

        let buildings: Vec<(usize, String)> = sc
            .find_all("BUILDING_INSTANCE")
            .into_iter()
            .filter_map(|b| Some((b, sc.get(b, "capture_location").filter(|c| !c.trim().is_empty())?)))
            .filter(|&(b, _)| self.shown(b))
            .collect();
        locations
            .into_iter()
            .map(|location| {
                let name = sc.name(location);
                CaptureLinks { location, buildings: buildings.iter().filter(|(_, c)| *c == name).map(|(b, _)| *b).collect() }
            })
            .collect()
    }

    /// The lines from the selection's capture locations to their buildings, along the ground; none from a hidden location unless it (or
    /// its boundary) is what is selected. Worked out again only when the selection,
    /// the structure, an element or the terrain changed.
    pub(crate) fn capture_lines(&mut self, selected: &[usize]) -> Vec<OverlayVertex> {
        let key = (selected.to_vec(), self.highlight_key());
        if let Some((k, lines)) = &self.capture_link_lines
            && *k == key
        {
            return lines.clone();
        }

        let [r, g, b, a] = LINKED_COLOUR;
        let rgba = overlay_colour(r, g, b, a);
        let mut lines = vec![];
        for links in self.capture_links(selected) {
            let sc = self.tscene();
            let within = |e: usize| e == links.location || (e < sc.doc().elements().len() && sc.is_descendant(e, links.location));
            if !self.shown(links.location) && !selected.iter().any(|&e| within(e)) {
                continue;
            }

            let from = self.world_position(links.location);
            for to in links.buildings.into_iter().map(|b| self.world_position(b)) {
                let steps = ((to.x - from.x).hypot(to.z - from.z) / LINE_STEP).ceil().clamp(1.0, 512.0) as usize;
                let at = |i: usize| {
                    let p = from + (to - from) * (i as f32 / steps as f32);
                    // The ends stand where the two do (a tower's place may be over the ground, on its wall).
                    let y = if i == 0 || i == steps { p.y } else { self.terrain_height(p.x, p.z) };
                    Float3::new(p.x, y + LINE_LIFT, p.z)
                };
                lines.extend((0..steps).flat_map(|i| [at(i), at(i + 1)]).map(|p| OverlayVertex { p, rgba }));
            }
        }

        self.capture_link_lines = Some((key, lines.clone()));
        lines
    }
}

impl TileDocument {
    /// What is outlined with the selection (`Document::linked_items`): the capture locations' boundaries and buildings, but for the
    /// selected ones, which have the selection's outline.
    pub(super) fn capture_linked(&self, selected: &[SourceRef]) -> Vec<SourceRef> {
        let elems: Vec<usize> = selected.iter().filter(|r| r.doc == self.id()).filter_map(|r| elem_of(r.item)).collect();
        let mut out = BTreeSet::new();
        for links in self.tile().capture_links(&elems) {
            // The boundary of a selected location too: the location's own mark is the selection's.
            out.extend(self.capture_boundary(links.location).filter(|&b| self.tile().shown(b)));
            out.extend(links.buildings);
        }

        out.into_iter().filter(|e| !elems.contains(e)).map(|e| SourceRef { doc: self.id(), item: item_of(e) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use wce_scene::render_scene::SourceRef;
    use wce_tile::tile_project::TileProject;

    use super::*;

    /// Two gates of `gate_a` (one in a hidden layer), a tower of `tower_a`, a building of none.
    const TED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="16">
    <scene>
        <SCENE_GRAPH name="root" position="vector(0,0,0)" orientation="euler(0,0,0)">
            <children>
                <LayerInstance flags=" OIF_VISIBLE|OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="A" orientation="euler(0,0,0)">
                    <children>
                        <CaptureLocationInstance flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(10,0,10)" name="gate_a" orientation="euler(0,0,0)">
                            <children>
                                <CaptureLocationPolygonInstance flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(0,0,0)" name="b" orientation="euler(0,0,0)" polygon_shape="PS_CIRCLE" radius="20" polygon_closed="1"/>
                            </children>
                        </CaptureLocationInstance>
                        <CaptureLocationInstance flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(50,0,50)" name="tower_a" orientation="euler(0,0,0)"/>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(20,0,10)" name="g1" orientation="euler(0,0,0)" key="gate" capture_location="gate_a"/>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(10,0,20)" name="g2" orientation="euler(0,0,0)" key="gate" capture_location="gate_a"/>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(60,0,50)" name="t" orientation="euler(0,0,0)" key="tower" capture_location="tower_a"/>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(5,0,5)" name="n" orientation="euler(0,0,0)" key="house" capture_location=""/>
                    </children>
                </LayerInstance>
                <LayerInstance flags=" OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="Hidden" orientation="euler(0,0,0)">
                    <children>
                        <BUILDING_INSTANCE flags=" OIF_VISIBLE|OIF_ACTIVE" position="vector(30,0,30)" name="h" orientation="euler(0,0,0)" key="gate" capture_location="gate_a"/>
                    </children>
                </LayerInstance>
            </children>
        </SCENE_GRAPH>
    </scene>
</project>
"#;

    #[test]
    fn a_capture_location_and_its_buildings_show_each_other() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tile.ted"), TED).unwrap();
        let mut d = TileDocument::new(TileProject::open(dir.path()).unwrap(), None);
        let all = |d: &TileDocument, kind: &str| d.tile().tscene().find_all(kind);
        let (gate, tower) = (all(&d, "CaptureLocationInstance")[0], all(&d, "CaptureLocationInstance")[1]);
        let boundary = all(&d, "CaptureLocationPolygonInstance")[0];
        let [g1, g2, t, none] = all(&d, "BUILDING_INSTANCE")[..4] else { panic!() };
        let doc = d.id();
        let linked = |d: &TileDocument, selected: &[usize]| -> Vec<usize> {
            let items: Vec<SourceRef> = selected.iter().map(|&e| SourceRef { doc, item: item_of(e) }).collect();
            d.linked_items(&items).0.into_iter().filter_map(|r| elem_of(r.item)).collect()
        };

        // The one in the hidden layer is left out.
        assert_eq!(linked(&d, &[gate]), [boundary, g1, g2]);
        assert_eq!(linked(&d, &[boundary]), [g1, g2]);
        assert_eq!(linked(&d, &[g1]), [boundary, g2], "its location and the other gate");
        assert_eq!(linked(&d, &[gate, tower]), [boundary, g1, g2, t]);
        assert!(linked(&d, &[none]).is_empty(), "an empty name links nothing");
        assert!(!d.tile_mut().capture_lines(&[gate]).is_empty());
        assert!(d.tile_mut().capture_lines(&[none]).is_empty());

        assert!(!d.tile_mut().capture_lines(&[g1]).is_empty());

        assert!(d.set_attribute(g2, "capture_location", "tower_a"));
        assert_eq!(linked(&d, &[gate]), [boundary, g1]);
        assert_eq!(linked(&d, &[tower]), [g2, t]);
    }

    #[test]
    fn the_buildings_of_a_hidden_capture_location_still_show_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let shown = r#"<CaptureLocationInstance flags=" OIF_VISIBLE|OIF_ACTIVE""#;
        assert!(TED.contains(shown));
        std::fs::write(dir.path().join("tile.ted"), TED.replace(shown, r#"<CaptureLocationInstance flags=" OIF_ACTIVE""#)).unwrap();
        let mut d = TileDocument::new(TileProject::open(dir.path()).unwrap(), None);
        let gate = d.tile().tscene().find_all("CaptureLocationInstance")[0];
        let buildings = d.tile().tscene().find_all("BUILDING_INSTANCE");
        assert!(!d.tile().shown(gate));

        let linked = d.linked_items(&[SourceRef { doc: d.id(), item: item_of(buildings[0]) }]).0;
        assert_eq!(linked.into_iter().filter_map(|r| elem_of(r.item)).collect::<Vec<_>>(), [buildings[1]], "no boundary: it is hidden");
        assert!(d.tile_mut().capture_lines(&[buildings[0]]).is_empty(), "no line to a place that is not shown");
        assert!(!d.tile_mut().capture_lines(&[gate]).is_empty());
    }
}
