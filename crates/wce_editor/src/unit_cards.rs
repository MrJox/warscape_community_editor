//! The game's pictures of units (their cards, `ui/units/icons/*.png`), read from the packs on a worker as the panels ask for them and
//! kept as images. Shared by the Cinematic tool and Launch in game.

use wce_vfs::files::Files;

/// The game's pictures of units (their cards), read from the packs on a worker as the panels ask for them and kept as images.
pub struct Cards {
    files: std::sync::Arc<dyn Files>,
    /// Being read, and those that can't be.
    asked: std::collections::HashSet<String>,
    requests: Option<std::sync::mpsc::Sender<String>>,
    done: Option<std::sync::mpsc::Receiver<(String, Option<(u32, u32, Vec<u8>)>)>>,
}

impl Cards {
    pub fn new(files: std::sync::Arc<dyn Files>) -> Self {
        Self { files, asked: Default::default(), requests: None, done: None }
    }

    fn key(path: &str) -> String {
        format!("unit_cards/{path}")
    }

    /// A picture's file is another now: read again when it is next asked for, by every panel that shows it.
    pub fn forget(images: &mut crate::images::ImageTextures, path: &str) {
        images.forget(&Self::key(path));
    }

    /// The picture at `path` (`ui/units/icons/...png`) once read; asks for it the first time.
    pub fn get(&mut self, images: &mut crate::images::ImageTextures, path: &str) -> Option<crate::images::ImageRef> {
        if let Some(rx) = &self.done {
            while let Ok((p, img)) = rx.try_recv() {
                if let Some((w, h, px)) = img {
                    images.submit(&Self::key(&p), w, h, px);
                    self.asked.remove(&p);
                }
            }
        }
        if let Some(r) = images.get(&Self::key(path)) {
            return Some(r);
        }
        if !images.knows(&Self::key(path)) && self.asked.insert(path.to_owned()) {
            if self.requests.is_none() {
                let (tx, rx) = std::sync::mpsc::channel::<String>();
                let (dtx, drx) = std::sync::mpsc::channel();
                let files = self.files.clone();
                std::thread::spawn(move || {
                    for p in rx {
                        let img = files.read(&p).ok().and_then(|b| decode_png(&b));
                        if dtx.send((p, img)).is_err() {
                            break;
                        }
                    }
                });
                self.requests = Some(tx);
                self.done = Some(drx);
            }
            if let Some(tx) = &self.requests {
                let _ = tx.send(path.to_owned());
            }
        }
        None
    }
}

/// An 8-bit RGB or RGBA PNG as RGBA.
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let png = wce_formats::png_file::PngFile::parse(bytes).ok()?;
    let rgba = match (png.bit_depth, png.color_type) {
        (8, 6) => png.pixels,
        (8, 2) => png.pixels.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        _ => return None,
    };
    Some((png.width, png.height, rgba))
}
