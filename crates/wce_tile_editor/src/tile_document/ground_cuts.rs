//! What the object files of a Three Kingdoms tile do to its ground (docs/formats/three_kingdoms_tiles.md, "Cuts in the ground and flat
//! surfaces"): where they cut it open, as over a city's canals, which lie under its level, and the flat surfaces they lay there or on low
//! ground, the water of farms and marshes. The tile's own, and those of the prefabs it places. These follow the tile's groups: one that is
//! moved, hidden or deleted takes its along.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use rayon::prelude::*;
use wce_formats::bmd3k::{self, Ground};
use wce_foundation::math::{Double3, Float3, Float4x4};
use wce_scene::render_scene::{EntityId, Payload, RenderScene, Water, WaterVertex};
use wce_tile::project_files::{BMD_REF_ATTR, DISTRICT_REF_ATTR, TK_OBJECTS_DIR, three_kingdoms_variant};
use wce_tile::world_transform::world_transform;

use super::index::matrix_of;
use super::{TERRAIN, Tile};

/// A tile's cuts and surfaces, and what they were made from.
#[derive(Default)]
pub(crate) struct GroundCuts {
    /// A prefab's by its name, in its own frame: each file is read once.
    prefabs: HashMap<String, Arc<Ground>>,

    /// The tile's own, in the frame of its object file. None: not looked for yet.
    own: Option<Ground>,

    /// The groups of the prefab instances that have any, and the structure of the scene they were looked for in.
    groups: Vec<(usize, Arc<Ground>)>,
    structure: u64,

    /// As they are drawn: the cuts (`Terrain::cuts`) and the surfaces' entities, and what both were made from.
    pub(super) shown: Arc<Vec<[Float3; 3]>>,
    surfaces: Vec<EntityId>,
    made_from: u64,
}

impl Tile {
    /// The layer was cleared: the surfaces are drawn again by the next update.
    pub(super) fn ground_cuts_layer_cleared(&mut self) {
        self.ground_cuts.surfaces.clear();
        self.ground_cuts.made_from = 0;
    }

    /// Brings the ground's cuts and the surfaces in the scene up to date.
    pub(super) fn update_ground_cuts(&mut self, scene: &mut RenderScene) {
        if self.ground_cuts.structure != self.structure_version {
            self.ground_cuts.structure = self.structure_version;
            self.find_ground_cuts();
        }

        let cuts = &self.ground_cuts;
        let mut h = DefaultHasher::new();
        if !cuts.groups.is_empty() || cuts.own.as_ref().is_some_and(|own| !own.is_empty()) {
            (self.history_version, self.structure_version, self.edits_seen, self.display.show_water).hash(&mut h);
            self.lifting_lf().map(|lf| lf.id).hash(&mut h);
            cuts.groups.iter().for_each(|(g, _)| self.shown(*g).hash(&mut h));
        }

        let from = h.finish();
        if from == cuts.made_from {
            return;
        }

        let (shown, surfaces) = self.shown_ground();
        let cuts = &mut self.ground_cuts;
        cuts.made_from = from;
        cuts.shown = Arc::new(shown);
        if let Some(Payload::Terrain(t)) = scene.find_mut(self.terrain_entity).map(|e| &mut e.payload) {
            t.cuts = cuts.shown.clone();
        }

        cuts.surfaces.drain(..).for_each(|e| scene.remove(e));
        for surface in surfaces {
            self.water_version += 1;
            let water = Payload::Water(Water { version: self.water_version, ..surface });
            self.ground_cuts.surfaces.push(scene.add(self.layer, Float4x4::IDENTITY, water, self.source(TERRAIN)));
        }
    }

    /// Looks for the groups that have any. The export writes a group with a reference to the tile's object files as the prefab instance it
    /// is from, of several with the same one the first, and a copy as single objects, which cut nothing.
    fn find_ground_cuts(&mut self) {
        let cuts = &mut self.ground_cuts;
        cuts.groups.clear();
        let Some(files) = self.files.as_deref().filter(|_| cuts.own.is_some() || crate::tk_ground::is_three_kingdoms(&self.project.dir))
        else {
            return;
        };
        let doc = self.project.scene.doc();
        let mut taken = HashSet::new();
        let mut found = vec![];
        for &g in doc.elements_named("UserInstanceGroup") {
            let reference = [BMD_REF_ATTR, DISTRICT_REF_ATTR].iter().find_map(|a| doc.get(g, a).map(|r| (*a, r)));
            if let (Some(reference), Some(name)) = (reference, doc.get(g, "name"))
                && taken.insert(reference)
            {
                found.push((g, name.to_lowercase()));
            }
        }

        let own_dir = self.project.own_dir().join(TK_OBJECTS_DIR);
        let new = found.iter().map(|(_, name)| name).filter(|name| !cuts.prefabs.contains_key(name.as_str())).collect::<HashSet<_>>();
        if cuts.own.is_none() || !new.is_empty() {
            let variant =
                three_kingdoms_variant(&self.project.own_dir()).unwrap_or_else(|| bmd3k::DEFAULT_VARIANT.map(str::to_owned).to_vec());
            let tree_of = |path: &str| files.read(path).ok().and_then(|bytes| bmd3k::bmd_tree(&bytes));
            let of = |name: &String| (name.clone(), Arc::new(Ground::of(&tree_of, &format!("prefabs/{name}.bmd"), &variant)));
            let read = new.into_par_iter().map(of).collect::<Vec<_>>();
            cuts.prefabs.extend(read);
            cuts.own.get_or_insert_with(|| {
                let tree = std::fs::read(own_dir.join("bmd_data.bin")).ok().and_then(|bytes| bmd3k::bmd_tree(&bytes));
                tree.map(|tree| Ground::own(&tree, &variant)).unwrap_or_default()
            });
        }

        let with = found.into_iter().map(|(g, name)| (g, cuts.prefabs[&name].clone()));
        cuts.groups = with.filter(|(_, ground)| !ground.is_empty()).collect();
    }

    /// The cuts and the surfaces as they are drawn: the tile's own and those of the shown groups, where each is.
    fn shown_ground(&self) -> (Vec<[Float3; 3]>, Vec<Water>) {
        let unit = self.unit();
        // The object files' units are half a scene unit, their heights metres (`wce_tile_io::three_kingdoms::objects::Frame`).
        let scale = Double3::new(0.5, 1.0 / unit, 0.5);
        let own = self.ground_cuts.own.iter().map(|own| (matrix_of(&Default::default(), unit, Some(scale)), own));
        let groups = self.ground_cuts.groups.iter().filter(|(g, _)| self.shown(*g));
        let groups = groups.map(|(g, ground)| (matrix_of(&world_transform(self.tscene(), *g), unit, Some(scale)), &**ground));
        let placed = |m: &Float4x4, [x, y, z]: [f32; 3]| self.shown_point(m.transform_point(Float3::new(x, y, z)));
        let (mut cuts, mut surfaces) = (vec![], vec![]);
        for (m, ground) in own.chain(groups) {
            cuts.extend(ground.cuts.iter().map(|cut| cut.map(|p| placed(&m, p))));
            for s in ground.surfaces.iter().filter(|_| self.display.show_water) {
                let vertex = |p: Float3| WaterVertex { x: p.x, y: p.y, z: p.z, u: p.x, v: p.z, fade: 1.0, ..Default::default() };
                let verts = s.points.iter().map(|p| vertex(placed(&m, *p))).collect();
                surfaces.push(Water {
                    verts,
                    indices: s.indices.clone(),
                    material: Some(s.material.clone()),
                    foam: 0.0,
                    ..Default::default()
                });
            }
        }

        (cuts, surfaces)
    }
}

#[cfg(test)]
mod tests {
    use wce_editor_core::document::Document;
    use wce_formats::bmd3k::Surface;
    use wce_scene::render_scene::{LfMap, LfSamples};
    use wce_tile::tile_project::TileProject;
    use wce_vfs::files::Files;

    use super::*;
    use crate::tile_document::TileDocument;

    struct NoFiles;

    impl Files for NoFiles {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            Err(format!("no {path}"))
        }

        fn exists(&self, _: &str) -> bool {
            false
        }

        fn list(&self, _: &str, _: &str) -> Vec<String> {
            vec![]
        }
    }

    /// A tile with a canal piece at (100, 6, 40), turned a quarter, a prefab that cuts nothing, and a group of the user's own.
    fn open(dir: &std::path::Path) -> TileDocument {
        let group = |name: &str, own: &str, at: &str, yaw: f64| {
            format!(
                r#"<UserInstanceGroup flags=" OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE" lf_offset="0" position="vector({at})" name="{name}" {own} surface_mode="MSM_FREEFORM" orientation="euler({yaw},0,0)"><children/></UserInstanceGroup>"#
            )
        };
        let groups = [
            group("City/Canal", r#"wce_bmd_ref="I0""#, "100,6,40", std::f64::consts::FRAC_PI_2),
            group("city/lamp", r#"wce_bmd_ref="I1""#, "10,0,10", 0.0),
            group("city/canal", "", "20,0,20", 0.0),
        ];
        let scene = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="16"><scene><SCENE_GRAPH name="root" position="vector(0,0,0)" orientation="euler(0,0,0)"><children>
<LayerInstance flags=" OIF_VISIBLE|OIF_ACTIVE" export_type="LayerExportType_Normal" lf_offset="0" position="vector(0,0,0)" name="A" orientation="euler(0,0,0)"><children>
{}
</children></LayerInstance></children></SCENE_GRAPH></scene></project>
"#,
            groups.join("\n")
        );
        std::fs::write(dir.join("tile.ted"), scene).unwrap();
        std::fs::create_dir(dir.join(TK_OBJECTS_DIR)).unwrap();
        let mut d = TileDocument::new(TileProject::open(dir).unwrap(), Some(Arc::new(NoFiles)));
        let cut = [[0.0, 0.5, 0.0], [4.0, 0.5, 0.0], [0.0, 0.5, 8.0]];
        let water = Surface { material: "water".to_owned(), points: vec![[0.0, -0.5, 0.0]; 3], indices: vec![0, 1, 2] };
        d.tile_mut().ground_cuts.prefabs.insert("city/canal".to_owned(), Arc::new(Ground { cuts: vec![cut], surfaces: vec![water] }));
        d
    }

    #[test]
    fn the_ground_is_cut_where_the_tiles_prefabs_are() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = open(dir.path());
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        // The ground's cuts; the water lies a metre (half a unit) under them.
        let cuts = |d: &mut TileDocument, scene: &mut RenderScene| {
            let dirty = d.history_mut().take_dirty();
            d.republish(scene, layer, &dirty);
            d.update_view(scene, Float3::default());
            let rounded = |[x, y, z]: [f32; 3]| [x, y, z].map(|v| (v * 100.0).round() / 100.0);
            let (mut cuts, mut water) = (vec![], vec![]);
            for e in scene.entities() {
                match &e.payload {
                    Payload::Terrain(t) => cuts.extend(t.cuts.iter().flatten().map(|p| rounded([p.x, p.y, p.z]))),
                    Payload::Water(w) if w.material.is_some() => water.push(rounded([w.verts[0].x, w.verts[0].y + 0.5, w.verts[0].z])),
                    _ => {}
                }
            }

            assert_eq!(water, cuts.chunks(3).map(|cut| cut[0]).collect::<Vec<_>>());
            cuts
        };

        // Two units a scene unit: at (50, 3, 20), its x to -z and its z to x.
        let was = [[50.0, 3.25, 20.0], [50.0, 3.25, 18.0], [54.0, 3.25, 20.0]];
        assert_eq!(cuts(&mut d, &mut scene), was);
        let canal = d.tile().tscene().find_all("UserInstanceGroup")[0];
        assert!(d.set_local(canal, Some(Double3::new(120.0, 6.0, 40.0)), None, 0));
        assert_eq!(cuts(&mut d, &mut scene), was.map(|[x, y, z]| [x + 10.0, y, z]), "moved");
        d.history_mut().undo();
        assert_eq!(cuts(&mut d, &mut scene), was, "and back");

        // A copy is exported as single objects: it cuts nothing in the game.
        d.duplicate(canal).unwrap();
        assert_eq!(cuts(&mut d, &mut scene), was, "copied");
        d.history_mut().undo();

        assert!(d.set_flag(canal, "OIF_VISIBLE", false));
        assert!(cuts(&mut d, &mut scene).is_empty(), "hidden");
        d.history_mut().undo();

        // On a map's ground, 20 higher over it all.
        let values = LfSamples::new(vec![u16::MAX; 4]);
        let lf = Arc::new(LfMap { step: 1000.0, nx: 2, nz: 2, values, scale: 20.0, id: 1, ..Default::default() });
        d.tile_mut().set_context_lf(&mut scene, Some(lf), true);
        assert_eq!(cuts(&mut d, &mut scene), was.map(|[x, y, z]| [x, y + 20.0, z]), "in a map context");
        d.tile_mut().set_context_lf(&mut scene, None, false);

        assert!(d.remove_items(&[canal]));
        assert!(cuts(&mut d, &mut scene).is_empty(), "deleted");
    }

    #[test]
    fn the_sea_is_only_over_a_tile_that_has_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = open(dir.path());
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(d.id(), "tile");
        d.publish(&mut scene, layer);
        let mut sea = |d: &mut TileDocument| {
            d.update_view(&mut scene, Float3::default());
            scene.entities().iter().any(|e| matches!(&e.payload, Payload::Water(w) if !w.river))
        };
        assert!(!sea(&mut d));
        assert!(d.set_has_sea(true));
        assert!(sea(&mut d), "its Has sea ticked");
        d.history_mut().undo();
        assert!(!sea(&mut d), "and cleared again");
    }
}
