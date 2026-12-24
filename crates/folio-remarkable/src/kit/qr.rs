//! QR codes, in whole pixels.

use folio_layout::Canvas;
use qrcode::bits::Bits;
use qrcode::{Color, EcLevel, QrCode, Version};

/// The modules of a QR code (true is black), row by row, and its width.
/// Version 4, level M, bytes: room for the longest address and its key.
/// A longer text gets the smallest larger version it needs. `None` for
/// text no code can hold.
pub fn modules(text: &str) -> Option<(Vec<bool>, usize)> {
    let exact = || {
        let mut bits = Bits::new(Version::Normal(4));
        bits.push_byte_data(text.as_bytes()).ok()?;
        bits.push_terminator(EcLevel::M).ok()?;
        QrCode::with_bits(bits, EcLevel::M).ok()
    };
    let code = exact().or_else(|| QrCode::with_error_correction_level(text, EcLevel::M).ok())?;
    let dark = code.to_colors().iter().map(|&c| c == Color::Dark).collect();
    Some((dark, code.width()))
}

/// Draws the code in the middle of a square of `size` px. The caller
/// keeps 4 modules of white around it.
pub fn draw(c: &mut Canvas, text: &str, x: i32, y: i32, size: i32) {
    let Some((dark, n)) = modules(text) else {
        return;
    };
    // Whole pixels only; what is left over goes around the code.
    let m = (size / n as i32).max(1);
    let off = (size - m * n as i32) / 2;
    for (i, _) in dark.iter().enumerate().filter(|(_, d)| **d) {
        let (cx, cy) = ((i % n) as i32, (i / n) as i32);
        c.fill_rect(x + off + cx * m, y + off + cy * m, m as u32, m as u32, 0);
    }
}
