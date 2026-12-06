//! Plays a scene's unit sections as the preview does (one man of each unit, the first soldier) and reports where a man's hips jump:
//! the check for matched combat chains (a pair's clips meeting the ones before them).
//!
//!   cargo run --release -p wce_cinematic_tool --example matched_root_check -- <project.json> [clip index] [fps] [--refit]
//!
//! `--refit` lays every matched pair on where both men are when it starts first, as the editor's picker and its fit button do
//! (units standing at their start; the editor's own code is `matched.rs`, this is its twin for the check).
//!
//! The game folder: the settings or WCE_GAME. Prints, per unit, every frame where the hips move faster than 4 m/s on the ground or
//! turn faster than 720 degrees a second, with the section playing.

use std::collections::HashMap;
use std::sync::Arc;

use rpfm_lib::schema::Schema;
use wce_cinematic::eval::{SpeedTable, evaluate};
use wce_cinematic::matched::{fit_pair, placed, turned};
use wce_cinematic::scene::{ActionKey, FILE_SLOT, Project, TrackContent};
use wce_foundation::math::{Float4x4, rotation_y, translation};
use wce_foundation::settings::{Settings, rpfm_schema_path};
use wce_render::unit_animation::{SequenceClip, UnitModel};
use wce_render::unit_catalog::UnitCatalog;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).ok_or("usage: matched_root_check <project.json> [clip index] [fps]")?;
    let clip_index: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let fps: f64 = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(120.0);
    let mut project = Project::from_json(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)?;

    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let config = Config::new(game, GameProfile::from_env().clone());
    let vfs: Arc<Vfs> = Arc::new(Vfs::mount(&config).map_err(|e| e.to_string())?);
    let read = |p: &str| vfs.read(p).ok();
    let schema = Schema::load(&rpfm_schema_path(vfs.profile()).ok_or("no rpfm schema")?, None).map_err(|e| e.to_string())?;
    let catalog = UnitCatalog::load(&vfs, &schema)?;
    if args.iter().any(|a| a == "--refit") {
        refit(&mut project, clip_index, &read, &catalog);
    }
    let clip = project.clips.get(clip_index).ok_or("no such clip")?;

    let speeds = SpeedTable::new();
    let mut models: HashMap<(u32, String), UnitModel> = HashMap::new();
    let mut last: HashMap<u32, ([f32; 2], f32)> = HashMap::new();
    let frames = (clip.length * fps).round() as usize;
    let mut jumps = 0;
    for f in 0..=frames {
        let t = f as f64 / fps;
        let frame = evaluate(&project, clip, &speeds, t);
        for s in &frame.units {
            let Some(u) = project.unit(s.unit) else { continue };
            if s.run.is_empty() {
                last.remove(&s.unit);
                continue;
            }
            let key = format!("{:?}", s.run);
            let model = models.entry((s.unit, key)).or_insert_with(|| {
                let mut m = UnitModel::load(&read, &catalog, &u.unit, "", u.seed as u64).expect("the unit loads");
                let clips: Vec<SequenceClip> = s
                    .run
                    .iter()
                    .map(|c| SequenceClip {
                        slot: c.slot.clone(),
                        length: c.length as f32,
                        root: c.place.map_or([0.0; 3], |[x, z, turn]| [x, z, turn.to_radians()]),
                        travel: c.slot.starts_with(FILE_SLOT),
                        blend_in: 0.15,
                        looped: c.looped,
                        offset: c.offset,
                        rate: c.rate,
                        locked: c.locked,
                    })
                    .collect();
                m.play_sequence(&read, &clips);
                let name = |slot: &str| slot.rsplit('/').next().unwrap_or(slot).to_owned();
                let man: Vec<String> = m.man.segments.iter().map(|s| name(&s.slot)).collect();
                let mount: Vec<String> = m.mount.iter().flat_map(|f| &f.segments).map(|s| name(&s.slot)).collect();
                println!(
                    "unit {} ({}) plays {man:?}{}",
                    s.unit,
                    u.unit,
                    if mount.is_empty() { String::new() } else { format!(", its mount {mount:?}") }
                );
                m
            });
            let anim_t = (t - s.slot_start).max(0.0) as f32;
            let pose = model.instances(anim_t, false);
            let Some(body) = pose.first() else { continue };
            let b = body.instance.bones[0];
            let mut hips = Float4x4::IDENTITY;
            for r in 0..3 {
                hips.m[r] = [b[r * 4], b[r * 4 + 1], b[r * 4 + 2], b[r * 4 + 3]];
            }
            let world = translation(wce_foundation::math::Float3::new(s.position[0], 0.0, s.position[1]))
                * rotation_y(s.facing)
                * rotation_y(s.figure_turn)
                * hips;
            let at = [world.m[0][3], world.m[2][3]];
            // The hips' heading: where their local z points on the ground.
            let yaw = world.m[0][2].atan2(world.m[2][2]);
            if let Some((p, y)) = last.get(&s.unit) {
                let speed = (at[0] - p[0]).hypot(at[1] - p[1]) * fps as f32;
                let mut dy = (yaw - y).rem_euclid(std::f32::consts::TAU);
                if dy > std::f32::consts::PI {
                    dy -= std::f32::consts::TAU;
                }
                let turn = dy.abs().to_degrees() * fps as f32;
                if speed > 4.0 || turn > 720.0 {
                    jumps += 1;
                    let section = s.slot.rsplit('/').next().unwrap_or(&s.slot);
                    println!(
                        "{t:7.3} s  unit {} ({})  {speed:6.2} m/s  {turn:7.1} deg/s  at ({:.3}, {:.3})  {section}  [run from {:.3}]",
                        s.unit, u.unit, at[0], at[1], s.slot_start
                    );
                }
            }
            last.insert(s.unit, (at, yaw));
        }
    }
    println!("{jumps} jumps in {frames} frames");
    Ok(())
}

/// Each unit's sections (by track) of a clip.
fn tracks(project: &Project, clip: usize) -> Vec<(u32, Vec<ActionKey>)> {
    project.clips[clip]
        .tracks
        .iter()
        .filter_map(|tr| match &tr.content {
            TrackContent::Unit { unit, actions, .. } => Some((*unit, actions.clone())),
            _ => None,
        })
        .collect()
}

fn place_of(a: &ActionKey) -> [f32; 3] {
    a.place.map_or([0.0; 3], |[x, z, turn]| [x, z, turn.to_radians()])
}

/// The matched pairs in time order, each laid on where both men are when it starts (the editor's `pair_places`).
fn refit(project: &mut Project, clip: usize, read: &dyn Fn(&str) -> Option<Vec<u8>>, catalog: &UnitCatalog) {
    let mut models: HashMap<u32, UnitModel> = HashMap::new();
    for u in &project.units {
        models.insert(u.id, UnitModel::load(read, catalog, &u.unit, "", u.seed as u64).expect("the unit loads"));
    }
    let mut root = |unit: u32, slot: &str, t: f32| models.get_mut(&unit).and_then(|m| m.slot_root(read, slot, t));
    let starts: Vec<f64> = {
        let mut v: Vec<f64> =
            tracks(project, clip).iter().flat_map(|(_, a)| a.iter().filter(|a| a.slot.starts_with(FILE_SLOT)).map(|a| a.t)).collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    };
    for t in starts {
        let all = tracks(project, clip);
        let at: Vec<&(u32, Vec<ActionKey>)> =
            all.iter().filter(|(_, a)| a.iter().any(|a| (a.t - t).abs() < 1e-6 && a.slot.starts_with(FILE_SLOT))).collect();
        let [(ua, sa), (ub, sb)] = [at[0], at[1]];
        let slot = |s: &[ActionKey]| s.iter().find(|a| (a.t - t).abs() < 1e-6).map(|a| a.slot.clone()).unwrap();
        let (slot_a, slot_b) = (slot(sa), slot(sb));
        let mut before = |unit: u32, s: &[ActionKey]| -> Option<[f32; 3]> {
            let Some(a) = s.iter().rev().find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05) else { return root(unit, "STAND", 0.0) };
            let time = (t.min(a.end()) - a.t) as f32;
            if a.slot.starts_with(FILE_SLOT) {
                return Some(placed(place_of(a), root(unit, &a.slot, time)?));
            }
            let [x, z, start] = root(unit, &a.slot, 0.0)?;
            let heading = root(unit, &a.slot, time)?[2];
            if a.place.is_none()
                && let Some(b) = s.iter().rev().find(|b| b.t < a.t && b.slot.starts_with(FILE_SLOT) && b.end() >= a.t - 0.05)
            {
                let [bx, bz, bh] = placed(place_of(b), root(unit, &b.slot, (a.t - b.t) as f32)?);
                return Some([bx, bz, bh + heading - start]);
            }
            Some(placed(place_of(a), [x, z, heading]))
        };
        let (a1, b1) = (before(*ua, sa).unwrap(), before(*ub, sb));
        let (a0, b0) = (root(*ua, &slot_a, 0.0).unwrap(), root(*ub, &slot_b, 0.0).unwrap());
        let unit = |id: u32| project.unit(id).map(|u| (u.start, u.facing)).unwrap();
        let (mine, theirs) = (unit(*ua), unit(*ub));
        let [bx, bz] = turned(-theirs.1, [mine.0[0] - theirs.0[0], mine.0[1] - theirs.0[1]]);
        let turn = mine.1 - theirs.1;
        let b1 = b1.map(|[x, z, h]| {
            let [x, z] = turned(-turn, [x - bx, z - bz]);
            [x, z, h - turn]
        });
        let [x, z, r] = fit_pair(a0, b0, a1, b1);
        let mine_place = [x, z, r.to_degrees()];
        let [px, pz] = turned(turn, [x, z]);
        let their_place = [bx + px, bz + pz, turn.to_degrees() + mine_place[2]];
        println!(
            "{t:6.2} s  {} at {mine_place:.3?}, {} at {their_place:.3?}",
            slot_a.rsplit('/').next().unwrap(),
            slot_b.rsplit('/').next().unwrap()
        );
        for tr in &mut project.clips[clip].tracks {
            if let TrackContent::Unit { unit: u, actions, .. } = &mut tr.content {
                let place = if *u == *ua {
                    mine_place
                } else if *u == *ub {
                    their_place
                } else {
                    continue;
                };
                if let Some(a) = actions.iter_mut().find(|a| (a.t - t).abs() < 1e-6) {
                    a.place = Some(place);
                }
            }
        }
    }
}
