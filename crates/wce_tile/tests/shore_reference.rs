//! The shores' reference (docs/plans/shore_biomes.md, step 0): what `wce_tile::shores::place` lays today on a set of waters, kept as a
//! hash and counts per water. The port of the shores onto the biomes must keep every one of them: a difference is a bug of the port, not
//! a new look.
//!
//! The keys are the test's own (not the shipped table, which may change). Places are rounded (0.1 mm, scales 1e-5, turns 1e-4 degrees)
//! before they are hashed, so that the last bit of a platform's `atan2` or `hypot` does not change the result.

use wce_tile::river_bed::{CliffBank, FORD_DEPTH, Ford};
use wce_tile::shores::{Cover, Placed, RapidRock, Shore, ShoreKeys, ShoreSettings, ShoreStretch, Water, place};

fn keys() -> ShoreKeys {
    let list = |p: &str, n: usize| (0..n).map(|i| format!("{p}_{i}")).collect::<Vec<_>>();
    ShoreKeys {
        reeds: list("reed", 4),
        lilies: list("lily", 2),
        stones: list("stone", 5),
        ford_stones: list("ford_stone", 3),
        bank_stones: list("bank_stone", 3),
        bank_rocks: list("bank_rock", 2),
        bank_mounds: list("mound", 1),
        shore_decals: list("shore_decal", 3),
        bed_decals: list("bed_decal", 4),
        splash: "splash".to_owned(),
        cliffs: list("cliff", 3),
        cliff_ends: list("cliff_end", 3),
        rapids: vec![RapidRock { key: "rapid_0".into(), top: 7.5 }, RapidRock { key: "rapid_1".into(), top: 5.0 }],
        ..ShoreKeys::default()
    }
}

/// Every amount thick, decals and rapids too.
fn thick() -> ShoreSettings {
    ShoreSettings::of(0.85, 0.85).with_decals(0.85, 0.85).with_rapids(0.85)
}

/// A river's ground: `depth` under its water in the middle, rising `rise` a metre past `flat` metres from its line (the line given by
/// `across`, the distance from it), with a gentle wave along it (no transcendental function: the same on every platform).
fn river_ground(across: f32, along: f32, water: f32, depth: f32, flat: f32, rise: f32) -> f32 {
    let wave = ((along * 0.07).rem_euclid(2.0) - 1.0).abs() * 0.6 - 0.3;
    water - depth + (across - flat).max(0.0) * rise + wave
}

/// One line of a placed thing, rounded.
fn line(kind: &str, p: &Placed) -> String {
    let r = |v: f32, q: f32| (f64::from(v) / f64::from(q)).round() as i64;
    format!(
        "{kind} {} {} {} {} {} {}\n",
        p.key,
        r(p.x, 1e-4),
        r(p.y, 1e-4),
        r(p.z, 1e-4),
        r(p.scale, 1e-5),
        r(p.yaw.rem_euclid(360.0), 1e-4) % 3_600_000
    )
}

/// The shore's text (every list, in order) and its counts.
fn text(s: &Shore) -> (String, [usize; 8]) {
    let mut out = String::new();
    for (kind, list) in [
        ("reed", &s.reeds),
        ("stone", &s.stones),
        ("splash", &s.splashes),
        ("decal", &s.decals),
        ("bank", &s.bank_pieces),
        ("rapid", &s.rapids),
        ("rapid_splash", &s.rapid_splashes),
    ] {
        for p in list {
            out += &line(kind, p);
        }
    }

    for c in &s.cliffs {
        out += &line("cliff", &c.placed);
        let r = |v: f32| (f64::from(v) * 1e5).round() as i64;
        out += &format!("  up {} {} {}\n", r(c.up[0]), r(c.up[1]), r(c.up[2]));
    }

    let counts = [
        s.reeds.len(),
        s.stones.len(),
        s.splashes.len(),
        s.decals.len(),
        s.bank_pieces.len(),
        s.cliffs.len(),
        s.rapids.len(),
        s.rapid_splashes.len(),
    ];
    (out, counts)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// A case: its name, its water, its settings, its ground, its seed, what it keeps off and the covers cleared under (bridges).
struct Case {
    name: &'static str,
    water: Water,
    settings: ShoreSettings,
    ground: Box<dyn Fn(f32, f32) -> f32>,
    blocked: Box<dyn Fn(f32, f32) -> bool>,
    covers: Vec<Cover>,
    seed: u64,
}

fn cases() -> Vec<Case> {
    let mut out = vec![];

    // A straight river along x at z 50, 20 m wide, every amount thick.
    out.push(Case {
        name: "straight",
        water: Water::River {
            line: vec![[0.0, 50.0], [240.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![],
            cliffs: vec![],
            stretches: vec![],
        },
        settings: thick(),
        ground: Box::new(|x, z| river_ground((z - 50.0).abs(), x, 0.0, 2.4, 6.0, 0.4)),
        blocked: Box::new(|_, _| false),
        covers: vec![],
        seed: 7,
    });

    // The same, few of everything, another seed, a building kept off.
    out.push(Case {
        name: "straight_few",
        water: Water::River {
            line: vec![[0.0, 50.0], [240.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![],
            cliffs: vec![],
            stretches: vec![],
        },
        settings: ShoreSettings::of(0.25, 0.25).with_decals(0.25, 0.25).with_rapids(0.25),
        ground: Box::new(|x, z| river_ground((z - 50.0).abs(), x, 0.0, 2.4, 6.0, 0.4)),
        blocked: Box::new(|x, z| (x - 120.0).hypot(z - 64.0) < 8.0),
        covers: vec![],
        seed: 1234,
    });

    // A bent river running downhill, widening, with a ford, cliff banks on both sides, a stretch of its own and a bridge over it.
    let line = vec![[0.0, 40.0], [60.0, 52.0], [120.0, 80.0], [170.0, 120.0], [220.0, 150.0], [300.0, 160.0]];
    let water = vec![4.0, 3.6, 3.0, 2.5, 2.2, 2.0];
    let half = vec![8.0, 9.0, 10.0, 12.0, 13.0, 14.0];
    let (l2, w2) = (line.clone(), water.clone());
    let across = move |x: f32, z: f32| {
        // Distance to the line and the water there (nearest segment).
        let mut best = (f32::INFINITY, 0.0f32, 0.0f32);
        let mut along = 0.0;
        for i in 0..l2.len() - 1 {
            let (a, b): ([f32; 2], [f32; 2]) = (l2[i], l2[i + 1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let l = dx * dx + dz * dz;
            let t = (((x - a[0]) * dx + (z - a[1]) * dz) / l).clamp(0.0, 1.0);
            let d = (x - a[0] - dx * t).hypot(z - a[1] - dz * t);
            if d < best.0 {
                best = (d, w2[i] + (w2[i + 1] - w2[i]) * t, along + l.sqrt() * t);
            }

            along += l.sqrt();
        }

        best
    };
    let ford = Ford { at: 150.0, length: 24.0, depth: FORD_DEPTH };
    out.push(Case {
        name: "bent_ford_cliffs_bridge",
        water: Water::River {
            line,
            water,
            half,
            fords: vec![ford],
            cliffs: vec![CliffBank { from: 30.0, to: 110.0, side: 1.0 }, CliffBank { from: 200.0, to: 280.0, side: -1.0 }],
            stretches: vec![ShoreStretch { from: 230.0, to: 300.0, settings: ShoreSettings::of(0.0, 0.85).with_decals(0.0, 0.25) }],
        },
        settings: thick(),
        ground: Box::new(move |x, z| {
            let (d, w, along) = across(x, z);
            let deep = if (along - 150.0).abs() < 12.0 { 0.5 } else { 2.8 };
            river_ground(d, along, w, deep, 7.0, 0.35)
        }),
        blocked: Box::new(|_, _| false),
        covers: vec![
            Cover::Quad([[100.0, 60.0], [112.0, 66.0], [94.0, 102.0], [82.0, 96.0]]),
            Cover::Band { line: vec![[250.0, 120.0], [256.0, 190.0]], half: 3.0 },
        ],
        seed: 42,
    });

    // A lake: a rough oval, its ground a bowl.
    let oval = (0..24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            let r = if i % 3 == 0 { 1.08 } else { 1.0 };
            [150.0 + 70.0 * r * a.cos(), 120.0 + 45.0 * r * a.sin()]
        })
        .collect::<Vec<_>>();
    out.push(Case {
        name: "lake",
        water: Water::Lake { outline: oval, water: -1.5, cliffs: vec![] },
        settings: thick(),
        ground: Box::new(|x, z| {
            let r = ((x - 150.0) / 70.0).hypot((z - 120.0) / 45.0);
            -1.5 + (r - 0.92) * 22.0
        }),
        blocked: Box::new(|_, _| false),
        covers: vec![],
        seed: 9,
    });

    // A lake with a bay (concave), its ground sloping across it, some of each.
    let bay =
        vec![[40.0, 40.0], [200.0, 30.0], [230.0, 120.0], [150.0, 100.0], [130.0, 160.0], [180.0, 220.0], [60.0, 200.0], [30.0, 120.0]];
    let (b2, level) = (bay.clone(), 2.0f32);
    out.push(Case {
        name: "lake_bay",
        water: Water::Lake { outline: bay, water: level, cliffs: vec![] },
        settings: ShoreSettings::of(0.5, 0.5).with_decals(0.5, 0.5),
        ground: Box::new(move |x, z| {
            // Under the water inside by how far it is from the outline, rising outside it; a tilt across.
            let n = b2.len();
            let (mut inside, mut near) = (false, f32::INFINITY);
            for i in 0..n {
                let (a, b): ([f32; 2], [f32; 2]) = (b2[i], b2[(i + n - 1) % n]);
                if (a[1] > z) != (b[1] > z) && x < (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]) + a[0] {
                    inside = !inside;
                }

                let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                let t = (((x - a[0]) * dx + (z - a[1]) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
                near = near.min((x - a[0] - dx * t).hypot(z - a[1] - dz * t));
            }

            let d = if inside { -near } else { near };
            level + (d + 1.0) * 0.3 + (x - 130.0) * 0.004
        }),
        blocked: Box::new(|_, _| false),
        covers: vec![],
        seed: 77,
    });

    out
}

/// The reference: name, hash, counts (reeds, stones, splashes, decals, bank pieces, cliffs, rapids, rapid splashes).
/// Recorded 2026-12-01 from the shores as built before the port (master 2bff1b0b).
const REFERENCE: &[(&str, u64, [usize; 8])] = &[
    ("straight", 0xeb17_b0bd_9bb9_071a, [1298, 387, 0, 196, 3, 0, 35, 35]),
    ("straight_few", 0xbec4_96fc_d751_9295, [125, 68, 0, 64, 0, 0, 4, 4]),
    ("bent_ford_cliffs_bridge", 0xe0af_56b0_a73e_e3ae, [975, 386, 6, 135, 2, 14, 23, 23]),
    // The lakes since step 6 (2026-12-01): their banks walked as a river's (decals, rocks, mounds); before, 0xf52f_7713_e347_49ab and
    // 0xa830_0112_4332_72c2 with no decals nor bank pieces.
    ("lake", 0x4218_1e34_b154_9e19, [3205, 596, 0, 227, 4, 0, 0, 0]),
    ("lake_bay", 0x1a61_a1f5_4a59_9cf2, [3546, 1572, 0, 347, 2, 0, 0, 0]),
];

#[test]
fn the_shores_lay_what_they_laid() {
    let keys = keys();
    let mut got = vec![];
    for c in cases() {
        let mut shore = place(&c.water, &c.settings, &keys, &c.ground, &c.blocked, c.seed);
        shore.clear_under(&c.covers, wce_tile::shores::BRIDGE_MARGIN);
        let (t, counts) = text(&shore);
        if let Some(dir) = std::env::var_os("WCE_SHORE_REFERENCE_DUMP") {
            std::fs::write(std::path::Path::new(&dir).join(format!("{}.txt", c.name)), &t).expect("the dump written");
        }

        got.push((c.name, fnv(&t), counts));
    }

    let listing = got.iter().map(|(n, h, c)| format!("    (\"{n}\", 0x{h:016x}, {c:?}),")).collect::<Vec<_>>().join("\n");
    assert_eq!(got.len(), REFERENCE.len(), "the reference, as laid now:\n{listing}");
    for ((n, h, c), (rn, rh, rc)) in got.iter().zip(REFERENCE) {
        assert_eq!((n, c, h), (rn, rc, rh), "'{n}' differs from the reference; as laid now:\n{listing}");
    }
}
