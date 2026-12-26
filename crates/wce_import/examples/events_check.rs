//! Checks what is made of the events of the game's own clips: put on a clip as long, they are the same to the byte but for the footsteps;
//! and the footsteps found by where the feet land are where the game's are. `events_check [game folder] [--least <percent>]`

use wce_formats::anim::Animation;
use wce_import::events::{Footsteps, decode, encode, fit, paths, speed, steps};
use wce_vfs::{Config, GameProfile, Vfs};

/// How far apart, in seconds, a found footstep and the game's are the same one.
const NEAR: f32 = 0.12;

/// The file each clip's sounds are read from.
const TABLE: &str = "audio/sound_animation_triggers.csv";

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let dir = args.next_if(|a| !a.starts_with("--")).or_else(|| std::env::var("WCE_GAME_DIR").ok()).expect("the game's folder");
    let least: f32 = args.find(|a| a == "--least").and_then(|_| args.next()).map_or(0.0, |v| v.parse().expect("a number"));
    let vfs = Vfs::mount(&Config::new(&dir, GameProfile::ATTILA.clone())).expect("the game");
    let table = vfs.read(TABLE).expect(TABLE);
    let table = String::from_utf8_lossy(&table).into_owned();
    let sounds = Footsteps::of(table.lines().skip(1).map(|l| l.split(',').next().unwrap_or_default()));
    let skeleton = Animation::decode(&vfs.read("animations/skeletons/rome_man_game.anim").expect("the skeleton"), 1).expect("reads");
    let (mut clips, mut changed) = (0, 0);

    // For clips of moving along and the others: the game's footsteps, those found, found ones that aren't the game's, on the right side.
    let mut counts = [[0usize; 4]; 2];
    let mut late = vec![];
    for path in vfs.list("animations/", ".anim") {
        let files = paths(path).map(|p| vfs.read(&p).ok().map(Into::into));
        let events = decode(&files);
        if events.iter().all(Option::is_none) {
            continue;
        }

        let Some(mut clip) = vfs.read(path).ok().and_then(|b| Animation::decode(&b, usize::MAX)) else { continue };
        if clip.skeleton != skeleton.skeleton {
            continue;
        }

        clip.on_skeleton(&skeleton);
        clips += 1;
        let made = fit(&events, clip.duration(), &clip, &skeleton, &sounds);
        let quiet = |e: &wce_import::events::Events| {
            let mut e = e.clone();
            e.iter_mut().flatten().for_each(|m| m.entries.retain(|e| !sounds.is(e)));
            encode(&e)
        };
        if clip.duration() > 1e-3 && quiet(&made) != quiet(&events) {
            changed += 1;
            println!("{path}: other events changed");
        }

        // The rows of the right foot are the even ones of a gait; the light step is of either.
        let all: Vec<(f32, u32)> =
            events[1].iter().flat_map(|m| &m.entries).filter(|e| sounds.is(e)).map(|e| (e.start, e.u32(0).unwrap_or(0))).collect();
        if all.is_empty() {
            continue;
        }

        let mut found = steps(&clip, &skeleton);
        let count = &mut counts[usize::from(speed(&clip) < 0.6)];
        count[0] += all.len();
        for (time, row) in all {
            let near = (0..found.len()).min_by(|&a, &b| (found[a].time - time).abs().total_cmp(&(found[b].time - time).abs()));
            if let Some(k) = near.filter(|&k| (found[k].time - time).abs() < NEAR) {
                let step = found.remove(k);
                late.push(step.time - time);
                count[1] += 1;
                let name = table.lines().nth(row as usize + 1).and_then(|l| l.split(',').next()).unwrap_or_default().to_lowercase();
                count[3] += usize::from(!name.ends_with(if step.right { "_l" } else { "_r" }));
            }
        }

        count[2] += found.len();
    }

    late.sort_by(f32::total_cmp);
    let percent = |a: usize, b: usize| a as f32 * 100.0 / b.max(1) as f32;
    for (name, [all, hit, extra, side]) in ["moving along", "others"].iter().zip(counts) {
        let (found, right, side) = (percent(hit, all), percent(hit, hit + extra), percent(side, hit));
        println!("{name}: {found:.0} % of {all} footsteps found, {right:.0} % of those found are the game's, {side:.0} % the right foot");
    }

    let total = percent(counts[0][1] + counts[1][1], counts[0][0] + counts[1][0]);
    println!(
        "{clips} clips; {changed} with other events changed; {total:.0} % found, {:+.3} s late",
        late.get(late.len() / 2).unwrap_or(&0.0)
    );
    if changed > 0 || total < least {
        std::process::exit(1);
    }
}
