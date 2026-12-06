//! Subtitles burned into an exported picture, laid out as the viewport shows them (`view.rs`, `SceneView::subtitle`): the game's
//! `subtitle` font category (its `.cuf` bitmap font and colour) at the game's size for a 1080-line screen scaled to the picture, wrapped
//! to 80% of a 16:9 width, centred at the bottom (in the bottom bar when the bars hold it). Glyphs are scaled bilinearly.

use wce_ui_model::fonts::ResolvedFont;

/// Draws `text` over an RGBA picture `w` x `h`; `bar`: the bottom bar's height in pixels (0: none).
pub fn subtitle(rgba: &mut [u8], w: u32, h: u32, font: &ResolvedFont, text: &str, bar: f32) {
    let cuf = &font.cuf;
    let k = h as f32 / 1080.0;
    let color = font.color.unwrap_or([255; 4]);
    let lines = cuf.wrap(text, (1080.0 * w as f32 / h.max(1) as f32 * 0.8) as i32);
    let lh = cuf.line_height() as f32;
    let block = lh * lines.len() as f32 * k;
    let top = if bar >= block * 1.1 { h as f32 - bar * 0.5 - block * 0.5 } else { h as f32 - block - h as f32 * 0.06 };
    for (i, line) in lines.iter().enumerate() {
        let x0 = (w as f32 - cuf.line_width(line) as f32 * k) * 0.5;
        let mut placed = vec![];
        cuf.place_line(line, 0, 0, &mut placed);
        for g in placed {
            let m = cuf.metric(g.glyph);
            let bitmap = cuf.bitmap(g.glyph);
            let (gw, gh) = (usize::from(m.width), usize::from(m.height));
            if bitmap.len() < gw * gh || gw == 0 || gh == 0 {
                continue;
            }
            let (left, up) = (x0 + g.x as f32 * k, top + (i as f32 * lh + g.y as f32) * k);
            let (right, down) = (left + gw as f32 * k, up + gh as f32 * k);
            let sample = |x: f32, y: f32| -> f32 {
                // Bilinear, transparent outside the glyph.
                let at = |xi: i32, yi: i32| -> f32 {
                    if xi < 0 || yi < 0 || xi as usize >= gw || yi as usize >= gh {
                        0.0
                    } else {
                        f32::from(bitmap[yi as usize * gw + xi as usize])
                    }
                };
                let (fx, fy) = (x.floor(), y.floor());
                let (tx, ty) = (x - fx, y - fy);
                let (xi, yi) = (fx as i32, fy as i32);
                let top = at(xi, yi) * (1.0 - tx) + at(xi + 1, yi) * tx;
                let bottom = at(xi, yi + 1) * (1.0 - tx) + at(xi + 1, yi + 1) * tx;
                (top * (1.0 - ty) + bottom * ty) / 255.0
            };
            for py in (up.floor().max(0.0) as u32)..(down.ceil().min(h as f32) as u32) {
                for px in (left.floor().max(0.0) as u32)..(right.ceil().min(w as f32) as u32) {
                    let a = sample((px as f32 + 0.5 - left) / k - 0.5, (py as f32 + 0.5 - up) / k - 0.5) * f32::from(color[3]) / 255.0;
                    if a <= 0.0 {
                        continue;
                    }
                    let o = ((py * w + px) * 4) as usize;
                    for c in 0..3 {
                        let under = f32::from(rgba[o + c]);
                        rgba[o + c] = (under + (f32::from(color[c]) - under) * a.min(1.0)).round() as u8;
                    }
                }
            }
        }
    }
}
