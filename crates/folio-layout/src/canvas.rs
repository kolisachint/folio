//! 8-bit gray page bitmap (DESIGN §7.5). 255 is white, 0 is black.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Canvas {
    /// A white canvas.
    pub fn new(width: u32, height: u32) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![255; (width * height) as usize],
        }
    }

    pub fn fill(&mut self, v: u8) {
        self.pixels.fill(v);
    }

    /// Fill a rectangle, clipped to the canvas.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: u32, h: u32, v: u8) {
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = (x + w as i32).clamp(0, self.width as i32) as u32;
        let y1 = (y + h as i32).clamp(0, self.height as i32) as u32;
        for yy in y0..y1 {
            let row = (yy * self.width) as usize;
            let (a, b) = (row + x0 as usize, row + x1.max(x0) as usize);
            self.pixels[a..b].fill(v);
        }
    }

    /// Blend a coverage mask (0 = none, 255 = full) toward `ink`, clipped.
    /// `ink` 0 is the same as the black blend. `ink` 255 gives white text on black.
    pub fn blend_ink(&mut self, x: i32, y: i32, w: u32, h: u32, mask: &[u8], ink: u8) {
        for my in 0..h as i32 {
            let cy = y + my;
            if cy < 0 || cy >= self.height as i32 {
                continue;
            }
            for mx in 0..w as i32 {
                let cx = x + mx;
                if cx < 0 || cx >= self.width as i32 {
                    continue;
                }
                let a = mask[(my as u32 * w + mx as u32) as usize] as i32;
                if a == 0 {
                    continue;
                }
                let i = (cy as u32 * self.width + cx as u32) as usize;
                let p = self.pixels[i] as i32;
                self.pixels[i] = (p - a * (p - ink as i32) / 255).clamp(0, 255) as u8;
            }
        }
    }

    /// Blend a coverage mask (0 = none, 255 = full) toward black, clipped.
    pub fn blend_mask(&mut self, x: i32, y: i32, w: u32, h: u32, mask: &[u8]) {
        for my in 0..h as i32 {
            let cy = y + my;
            if cy < 0 || cy >= self.height as i32 {
                continue;
            }
            for mx in 0..w as i32 {
                let cx = x + mx;
                if cx < 0 || cx >= self.width as i32 {
                    continue;
                }
                let a = mask[(my as u32 * w + mx as u32) as usize] as u32;
                if a == 0 {
                    continue;
                }
                let p = &mut self.pixels[(cy as u32 * self.width + cx as u32) as usize];
                *p = ((*p as u32 * (255 - a)) / 255) as u8;
            }
        }
    }

    /// Like [`Canvas::blend_mask`], but each coverage value is first mapped
    /// through `table` (a coverage curve: `table[a]` replaces `a`).
    pub fn blend_mask_mapped(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        mask: &[u8],
        table: &[u8; 256],
    ) {
        for my in 0..h as i32 {
            let cy = y + my;
            if cy < 0 || cy >= self.height as i32 {
                continue;
            }
            for mx in 0..w as i32 {
                let cx = x + mx;
                if cx < 0 || cx >= self.width as i32 {
                    continue;
                }
                let a = table[mask[(my as u32 * w + mx as u32) as usize] as usize] as u32;
                if a == 0 {
                    continue;
                }
                let p = &mut self.pixels[(cy as u32 * self.width + cx as u32) as usize];
                *p = ((*p as u32 * (255 - a)) / 255) as u8;
            }
        }
    }

    /// Binary PGM (P5). macOS Preview opens it.
    pub fn to_pgm(&self) -> Vec<u8> {
        let mut out = format!("P5\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.extend_from_slice(&self.pixels);
        out
    }

    /// Parse a P5 file written by [`Canvas::to_pgm`].
    pub fn from_pgm(data: &[u8]) -> Option<Canvas> {
        let mut fields = Vec::new();
        let mut i = 0;
        while fields.len() < 4 {
            while i < data.len() && data[i].is_ascii_whitespace() {
                i += 1;
            }
            let s = i;
            while i < data.len() && !data[i].is_ascii_whitespace() {
                i += 1;
            }
            if s == i {
                return None;
            }
            fields.push(std::str::from_utf8(&data[s..i]).ok()?.to_string());
        }
        i += 1; // one whitespace byte after maxval
        if fields[0] != "P5" || fields[3] != "255" {
            return None;
        }
        let width: u32 = fields[1].parse().ok()?;
        let height: u32 = fields[2].parse().ok()?;
        let pixels = data.get(i..i + (width * height) as usize)?.to_vec();
        Some(Canvas {
            width,
            height,
            pixels,
        })
    }
}

/// Quantize to 16 gray levels with no dithering (DESIGN §7.5).
pub fn quantize16(v: u8) -> u8 {
    (v & 0xF0) | (v >> 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_is_16_levels() {
        let mut levels: Vec<u8> = (0..=255u8).map(quantize16).collect();
        levels.dedup();
        assert_eq!(levels.len(), 16);
        assert_eq!(quantize16(0), 0);
        assert_eq!(quantize16(255), 255);
    }

    #[test]
    fn mapped_blend_with_identity_table_is_plain_blend() {
        let mut identity = [0u8; 256];
        for (i, t) in identity.iter_mut().enumerate() {
            *t = i as u8;
        }
        let mask = [0u8, 17, 128, 254, 255, 64];
        let mut a = Canvas::new(6, 1);
        let mut b = Canvas::new(6, 1);
        a.blend_mask(0, 0, 6, 1, &mask);
        b.blend_mask_mapped(0, 0, 6, 1, &mask, &identity);
        assert_eq!(a.pixels, b.pixels);
    }

    #[test]
    fn mapped_blend_darkens_and_keeps_endpoints() {
        // Coverage curve a -> 255 * (a/255)^0.5: 0 and 255 stay, 64 rises.
        let mut table = [0u8; 256];
        for (i, t) in table.iter_mut().enumerate() {
            *t = (255.0 * (i as f32 / 255.0).powf(0.5)).round() as u8;
        }
        assert_eq!(table[0], 0);
        assert_eq!(table[255], 255);
        let mut a = Canvas::new(3, 1);
        let mut b = Canvas::new(3, 1);
        let mask = [64u8, 128, 255];
        a.blend_mask(0, 0, 3, 1, &mask);
        b.blend_mask_mapped(0, 0, 3, 1, &mask, &table);
        assert!(b.pixels[0] < a.pixels[0] && b.pixels[1] < a.pixels[1]);
        assert_eq!(b.pixels[2], a.pixels[2]);
        assert_eq!(b.pixels[2], 0);
    }

    #[test]
    fn pgm_round_trip_and_clipping() {
        let mut c = Canvas::new(5, 4);
        c.fill_rect(-2, 3, 10, 10, 7);
        c.blend_mask(4, 0, 2, 1, &[255, 255]);
        assert_eq!(c.pixels[15..20], [7; 5]);
        assert_eq!(c.pixels[4], 0);
        assert_eq!(Canvas::from_pgm(&c.to_pgm()), Some(c));
    }
}
