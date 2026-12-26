//! The two line lists the game keeps in a building's `models_building` row (columns `EFLines` and `DockingLines`, byte sequences). Read
//! from the game's rows (2026-10-24):
//!
//! - `EFLines`: u32 count, per line a name (u16 length, UTF-16), u32 action, start, end and direction (3 f32 each, the direction a unit
//!   vector). The firing lines of the logic file again, all levels (`EFline_piece01_destruct01_line01`).
//! - `DockingLines`: u32 count, per line a name (`DockingLine_piece01_destruct01_line01`), start, end and direction in x / z (2 f32 each,
//!   the direction facing out). Where ladders and towers dock: one straight line along a straight's outer face; CA's curved pieces
//!   have a polyline of short lines (6 of about 5 m on `barbarian_fort_curve_20m_radius`); the step pieces none.

/// A firing line of the row.
#[derive(Clone, Debug, PartialEq)]
pub struct EfLine {
    pub name: String,
    pub action: u32,
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub direction: [f32; 3],
}

/// A docking line of the row (x / z).
#[derive(Clone, Debug, PartialEq)]
pub struct DockingLine {
    pub name: String,
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub direction: [f32; 2],
}

/// The firing lines of an `EFLines` cell.
///
/// # Errors
///
/// The bytes end early.
pub fn read_ef_lines(b: &[u8]) -> Result<Vec<EfLine>, String> {
    let mut r = Reader { b, at: 0 };
    let n = r.u32()?;
    (0..n).map(|_| Ok(EfLine { name: r.name()?, action: r.u32()?, start: r.v3()?, end: r.v3()?, direction: r.v3()? })).collect()
}

/// An `EFLines` cell.
pub fn write_ef_lines(lines: &[EfLine]) -> Vec<u8> {
    let mut out = (lines.len() as u32).to_le_bytes().to_vec();
    for l in lines {
        name(&mut out, &l.name);
        out.extend_from_slice(&l.action.to_le_bytes());
        floats(&mut out, l.start.iter().chain(&l.end).chain(&l.direction));
    }

    out
}

/// The docking lines of a `DockingLines` cell.
///
/// # Errors
///
/// The bytes end early.
pub fn read_docking_lines(b: &[u8]) -> Result<Vec<DockingLine>, String> {
    let mut r = Reader { b, at: 0 };
    let n = r.u32()?;
    (0..n).map(|_| Ok(DockingLine { name: r.name()?, start: r.v2()?, end: r.v2()?, direction: r.v2()? })).collect()
}

/// A `DockingLines` cell.
pub fn write_docking_lines(lines: &[DockingLine]) -> Vec<u8> {
    let mut out = (lines.len() as u32).to_le_bytes().to_vec();
    for l in lines {
        name(&mut out, &l.name);
        floats(&mut out, l.start.iter().chain(&l.end).chain(&l.direction));
    }

    out
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let s = self.b.get(self.at..self.at + n).ok_or("line list ends early")?;
        self.at += n;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }

    fn v2(&mut self) -> Result<[f32; 2], String> {
        Ok([self.f32()?, self.f32()?])
    }

    fn v3(&mut self) -> Result<[f32; 3], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn name(&mut self) -> Result<String, String> {
        let n = u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")) as usize;
        let units = self.take(n * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>();
        String::from_utf16(&units).map_err(|e| e.to_string())
    }
}

fn name(out: &mut Vec<u8>, s: &str) {
    let units = s.encode_utf16().collect::<Vec<_>>();
    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
    units.iter().for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
}

fn floats<'a>(out: &mut Vec<u8>, v: impl Iterator<Item = &'a f32>) {
    v.for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
}
