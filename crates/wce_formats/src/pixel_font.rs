//! A small 5x7 pixel font (upper case, digits and common punctuation) for labels on pictures made without a font renderer: the UI
//! layout renderer's text, the tile generator's review sheets.

/// Each glyph's 7 rows, the 5 columns in the low bits (bit 4 the left).
pub const GLYPHS: &[(char, [u8; 7])] = &[
    ('A', [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('B', [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
    ('C', [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
    ('D', [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110]),
    ('E', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111]),
    ('F', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('G', [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111]),
    ('H', [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('I', [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
    ('J', [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100]),
    ('K', [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
    ('L', [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
    ('M', [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
    ('N', [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001]),
    ('O', [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('P', [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('Q', [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101]),
    ('R', [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
    ('S', [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
    ('T', [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('U', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('V', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100]),
    ('W', [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001]),
    ('X', [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001]),
    ('Y', [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('Z', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111]),
    ('0', [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
    ('1', [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
    ('2', [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111]),
    ('3', [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110]),
    ('4', [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
    ('5', [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
    ('6', [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
    ('7', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
    ('8', [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
    ('9', [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
    ('.', [0, 0, 0, 0, 0, 0b01100, 0b01100]),
    (',', [0, 0, 0, 0, 0b01100, 0b00100, 0b01000]),
    (':', [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0]),
    ('-', [0, 0, 0, 0b11111, 0, 0, 0]),
    ('_', [0, 0, 0, 0, 0, 0, 0b11111]),
    ('/', [0b00001, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b10000]),
    ('(', [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010]),
    (')', [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000]),
    ('%', [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011]),
    ('!', [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100]),
    ('?', [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100]),
    ('+', [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0]),
    ('\'', [0b00100, 0b00100, 0b01000, 0, 0, 0, 0]),
];

/// A character's rows (lower case as upper case; one the font lacks as a box).
#[must_use]
pub fn glyph(c: char) -> [u8; 7] {
    let u = c.to_ascii_uppercase();
    GLYPHS.iter().find(|(g, _)| *g == u).map(|(_, b)| *b).unwrap_or([0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111])
}

/// How wide a line of text is drawn, pixels (a glyph is 6 cells wide with its gap; `cell`: the pixels of a glyph's dot).
#[must_use]
pub fn text_width(text: &str, cell: u32) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX).saturating_mul(6 * cell)
}

/// Draws a line of text into an RGBA picture (`w` pixels wide, rows top to bottom) with its top left at `x`, `y`; what falls outside
/// is left out. `cell`: the pixels of a glyph's dot.
pub fn draw_text(rgba: &mut [u8], w: u32, x: i32, y: i32, text: &str, cell: u32, colour: [u8; 4]) {
    let h = i32::try_from(rgba.len() / (w as usize * 4).max(1)).unwrap_or(0);
    let (w, cell) = (i32::try_from(w).unwrap_or(0), i32::try_from(cell.max(1)).unwrap_or(1));
    let mut gx = x;
    for ch in text.chars() {
        if ch != ' ' {
            for (r, row) in glyph(ch).iter().enumerate() {
                for col in 0..5 {
                    if row & (1 << (4 - col)) == 0 {
                        continue;
                    }

                    for dy in 0..cell {
                        for dx in 0..cell {
                            let (px, py) = (gx + col * cell + dx, y + r as i32 * cell + dy);
                            if px >= 0 && py >= 0 && px < w && py < h {
                                let i = (py * w + px) as usize * 4;
                                rgba[i..i + 4].copy_from_slice(&colour);
                            }
                        }
                    }
                }
            }
        }

        gx += 6 * cell;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_sets_its_glyphs_pixels_and_nothing_outside() {
        let mut px = vec![0u8; 20 * 10 * 4];
        draw_text(&mut px, 20, 1, 1, "I", 1, [255; 4]);
        // The I's top bar: columns 1..=3 of its 5, row 0.
        assert_eq!(&px[(20 + 2) * 4..(20 + 2) * 4 + 4], &[255; 4]);
        assert_eq!(&px[(20 + 1) * 4..(20 + 1) * 4 + 4], &[0; 4]);
        assert_eq!(text_width("ab", 2), 24);
        // Off the picture: nothing panics.
        draw_text(&mut px, 20, 18, 8, "WW", 3, [255; 4]);
    }
}
