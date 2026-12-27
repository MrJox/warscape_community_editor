//! Attila's `ui/portraits/<portholes|units>/portrait_settings.bin` (docs/formats/portrait_settings.md): which picture the campaign shows for
//! a character's variant, and the camera it was taken with. Read only.

use crate::bytes::ByteReader;

/// The camera of an art set's pictures: metres from the head, and radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PortraitCamera {
    pub distance: f32,
    pub theta: f32,
    pub phi: f32,
    pub fov: f32,
}

/// A picture of a variant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Portrait {
    pub art_set: String,
    pub camera: PortraitCamera,
    pub variant: String,

    /// The picture, as the file has its path, and the masks of the faction's three colours.
    pub picture: String,
    pub masks: [String; 3],
    pub season: String,
    pub level: i32,
    pub age: i32,
    pub politician: bool,
    pub faction_leader: bool,
}

fn text(r: &mut ByteReader<'_>) -> Result<String, String> {
    let n = usize::from(r.u16()?);
    Ok(String::from_utf8_lossy(r.take(n)?).into_owned())
}

/// Every picture of the file, in its order.
///
/// # Errors
///
/// Another version, or a file that ends early or goes on after its last entry.
pub fn read_portraits(b: &[u8]) -> Result<Vec<Portrait>, String> {
    let mut r = ByteReader::new(b);
    let version = r.u32()?;
    if version != 1 {
        return Err(format!("portrait settings of version {version}"));
    }

    let mut out = vec![];
    for _ in 0..r.count(22)? {
        let art_set = text(&mut r)?;
        let [distance, theta, phi, fov] = r.floats()?;
        for _ in 0..r.count(22)? {
            out.push(Portrait {
                art_set: art_set.clone(),
                camera: PortraitCamera { distance, theta, phi, fov },
                variant: text(&mut r)?,
                picture: text(&mut r)?,
                masks: [text(&mut r)?, text(&mut r)?, text(&mut r)?],
                season: text(&mut r)?,
                level: r.i32()?,
                age: r.i32()?,
                politician: r.u8()? != 0,
                faction_leader: r.u8()? != 0,
            });
        }
    }

    if r.left() > 0 {
        return Err(format!("{} bytes after the last entry", r.left()));
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_read_with_its_camera_and_a_short_file_is_an_error() {
        let mut b = vec![1, 0, 0, 0, 1, 0, 0, 0];
        let text = |b: &mut Vec<u8>, s: &str| {
            b.extend(u16::try_from(s.len()).unwrap().to_le_bytes());
            b.extend(s.as_bytes());
        };
        text(&mut b, "set");
        [0.9f32, 2.9, 3.1, 0.5].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(1u32.to_le_bytes());
        ["man", "UI/man_0.png", "m1", "m2", "m3", "winter"].iter().for_each(|s| text(&mut b, s));
        b.extend([3, 0, 0, 0, 16, 0, 0, 0, 1, 0]);
        let p = &read_portraits(&b).unwrap()[0];
        assert_eq!((p.variant.as_str(), p.picture.as_str(), p.masks[2].as_str()), ("man", "UI/man_0.png", "m3"));
        assert_eq!((p.level, p.age, p.politician, p.faction_leader, p.camera.fov), (3, 16, true, false, 0.5));
        assert!((0..b.len()).all(|n| read_portraits(&b[..n]).is_err()));
    }
}
