//! The firing and docking lines of a building's `models_building` row ([`wce_formats::building_lines`]) under a warp.

pub use wce_formats::building_lines::{DockingLine, EfLine, read_docking_lines, read_ef_lines, write_docking_lines, write_ef_lines};

use crate::warp::{Warp, turn};

/// Firing lines warped: moved, their direction turned.
pub fn warp_ef_lines(lines: &[EfLine], warp: &dyn Warp) -> Vec<EfLine> {
    lines
        .iter()
        .map(|l| {
            let mid = [(l.start[0] + l.end[0]) / 2.0, (l.start[1] + l.end[1]) / 2.0, (l.start[2] + l.end[2]) / 2.0];
            let t = turn([l.direction[0], l.direction[2]], warp.yaw(mid));
            EfLine { start: warp.point(l.start), end: warp.point(l.end), direction: [t[0], l.direction[1], t[1]], ..l.clone() }
        })
        .collect()
}

/// Docking lines warped: each cut into pieces of at most `step` metres, each a straight line between its warped ends facing out from
/// its middle, named after the original (`..._line01`, `..._line02`, ... per piece and level, in order).
pub fn warp_docking_lines(lines: &[DockingLine], warp: &dyn Warp, step: f32) -> Vec<DockingLine> {
    warp_docking_lines_where(lines, warp, step, &|_| true)
}

/// [`warp_docking_lines`] keeping only the pieces whose middle (x of the base's frame) `keep` takes (no docking on a step section, as
/// on CA's step pieces).
pub fn warp_docking_lines_where(lines: &[DockingLine], warp: &dyn Warp, step: f32, keep: &dyn Fn(f32) -> bool) -> Vec<DockingLine> {
    let mut out: Vec<DockingLine> = vec![];
    for l in lines {
        let len = ((l.end[0] - l.start[0]).powi(2) + (l.end[1] - l.start[1]).powi(2)).sqrt();
        let parts = (len / step).ceil().max(1.0) as usize;
        let at = |t: f32| [l.start[0] + (l.end[0] - l.start[0]) * t, 0.0, l.start[1] + (l.end[1] - l.start[1]) * t];
        let stem = l.name.rsplit_once("_line").map_or(l.name.as_str(), |(s, _)| s).to_owned();
        for k in 0..parts {
            let (a, b) = (at(k as f32 / parts as f32), at((k + 1) as f32 / parts as f32));
            let mid = at((k as f32 + 0.5) / parts as f32);
            if !keep(mid[0]) {
                continue;
            }

            // Cut to the corner's planes.
            let cut = crate::warp::clip_to(&[a, b], &warp.clip_planes(), false);
            let [a, b] = match cut.as_slice() {
                [a, .., b] if (b[0] - a[0]).hypot(b[2] - a[2]) > 1e-3 => [*a, *b],
                _ => continue,
            };
            let mid = [(a[0] + b[0]) / 2.0, 0.0, (a[2] + b[2]) / 2.0];

            let (wa, wb) = (warp.point(a), warp.point(b));
            let number = out.iter().filter(|o| o.name.starts_with(&stem)).count() + 1;
            out.push(DockingLine {
                name: format!("{stem}_line{number:02}"),
                start: [wa[0], wa[2]],
                end: [wb[0], wb[2]],
                direction: turn(l.direction, warp.yaw(mid)),
            });
        }
    }

    out
}

/// The action codes of a building's firing lines (the row's numbers by the logic file's action names), pairing the row's `EFLines` and
/// the logic file's `ef_lines` by name.
///
/// # Errors
///
/// The row's bytes or the logic file don't read.
pub fn action_codes(row: &[u8], logic: &[u8], codes: &mut std::collections::HashMap<String, u32>) -> Result<(), String> {
    let by_name = read_ef_lines(row)?.into_iter().map(|l| (l.name, l.action)).collect::<std::collections::HashMap<_, _>>();
    for (name, action, ..) in logic_ef_lines(logic)? {
        if let Some(&code) = by_name.get(&name) {
            codes.entry(action).or_insert(code);
        }
    }

    Ok(())
}

/// The firing lines of a logic file, every level: name, action name, start, end, direction.
fn logic_ef_lines(logic: &[u8]) -> Result<Vec<(String, String, [f32; 3], [f32; 3], [f32; 3])>, String> {
    use rpfm_lib::files::{Decodeable, cs2_parsed::Cs2Parsed};
    let parsed = Cs2Parsed::decode(&mut std::io::Cursor::new(logic), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let p3 = |p: &rpfm_lib::files::bmd::common::Point3d| [*p.x(), *p.y(), *p.z()];
    Ok(parsed
        .pieces()
        .iter()
        .flat_map(|p| p.destructs())
        .flat_map(|d| d.ef_lines())
        .map(|l| {
            // The action's name as rpfm names it (its serde name, the variant's).
            (l.name().clone(), format!("{:?}", l.action()), p3(l.start()), p3(l.end()), p3(l.direction()))
        })
        .collect())
}

/// The `EFLines` of a logic file's firing lines (every level), their actions by `codes`, their directions unit vectors; with the count of
/// lines left out for an action without a code.
///
/// # Errors
///
/// The logic file doesn't read.
pub fn ef_lines_of(logic: &[u8], codes: &std::collections::HashMap<String, u32>) -> Result<(Vec<EfLine>, usize), String> {
    let (mut out, mut unknown) = (vec![], 0);
    for (name, action, start, end, d) in logic_ef_lines(logic)? {
        let Some(&code) = codes.get(&action) else {
            unknown += 1;
            continue;
        };

        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
        out.push(EfLine { name, action: code, start, end, direction: [d[0] / l, d[1] / l, d[2] / l] });
    }

    Ok((out, unknown))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::warp::Bend;

    #[test]
    fn docking_lines_round_trip_and_bend_into_short_lines() {
        let line = DockingLine {
            name: "DockingLine_piece01_destruct01_line01".into(),
            start: [19.931, -2.5],
            end: [0.068, -2.499],
            direction: [0.0, -1.0],
        };
        let bytes = write_docking_lines(std::slice::from_ref(&line));
        assert_eq!(bytes.len(), 104);
        assert_eq!(read_docking_lines(&bytes).unwrap(), vec![line.clone()]);

        let bent = warp_docking_lines(&[line], &Bend::turning(0.0, 20.0, 10f32.to_radians()), 5.0);
        assert_eq!(bent.len(), 4);
        assert_eq!(bent[3].name, "DockingLine_piece01_destruct01_line04");
        // Consecutive lines meet; the first faces out turned by most of the bend (it is at the far end).
        assert!((bent[0].end[0] - bent[1].start[0]).abs() < 1e-5 && (bent[0].end[1] - bent[1].start[1]).abs() < 1e-5);
        assert!(bent[0].direction[0] > 0.1);
    }
}
