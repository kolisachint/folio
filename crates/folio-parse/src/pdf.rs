//! PDF books: page count, metadata and page rasterization (DESIGN §7.2).
//!
//! The rasterizer is hayro (pure Rust, no `unsafe`). Encrypted files are
//! refused: hayro cannot decrypt them, and v1 has no password UI.
//! CMaps for CJK text are not embedded (English-only v1); files using
//! non-embedded Latin fonts fall back to hayro's embedded fonts.
//!
//! Parsing is owned: [`PdfDoc`] keeps the whole file, and pages render on
//! demand. Callers cache rendered pages; a fresh [`RenderCache`] per render
//! is the documented slower path, bought back by that cache.

use std::fmt;

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::LoadPdfError;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings};

/// A PDF that parsed. Owns the file bytes.
pub struct PdfDoc {
    pdf: Pdf,
}

impl fmt::Debug for PdfDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PdfDoc")
            .field("pages", &self.page_count())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfError {
    /// Not a readable PDF (truncated, broken xref, empty, …).
    Invalid,
    /// Encrypted. v1 has no password UI.
    Encrypted,
}

impl PdfDoc {
    /// Validates `data` as a PDF. Refuses empty files and zero-page files
    /// here so callers never see a book with no pages.
    pub fn open(data: Vec<u8>) -> Result<PdfDoc, PdfError> {
        if data.is_empty() {
            return Err(PdfError::Invalid);
        }
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => PdfError::Encrypted,
            LoadPdfError::Invalid => PdfError::Invalid,
        })?;
        if pdf.pages().is_empty() {
            return Err(PdfError::Invalid);
        }
        Ok(PdfDoc { pdf })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Document title and author from the Info dict, if present.
    pub fn meta(&self) -> (Option<String>, Option<String>) {
        let m = self.pdf.metadata();
        (decode_text(&m.title), decode_text(&m.author))
    }

    /// Renders page `index` to 8-bit gray, scaled so the longer side is at
    /// most `max_side` pixels. White background; callers downscale further.
    pub fn render_page(&self, index: usize, max_side: u32) -> Result<PdfPage, PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (pw, ph) = page.render_dimensions();
        if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
            return Err(PdfError::Invalid);
        }
        let scale = f32::from(max_side as u16) / pw.max(ph);
        let pix = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        to_page(&pix)
    }

    /// Size of page `index` in points (crop box, rotation applied): the
    /// size [`PdfDoc::render_page`] scales.
    pub fn page_size(&self, index: usize) -> Result<(f32, f32), PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (pw, ph) = page.render_dimensions();
        if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
            return Err(PdfError::Invalid);
        }
        Ok((pw, ph))
    }

    /// Renders only a `w` x `h` region of page `index` scaled by `scale`
    /// (pixels per point). `(x, y)` is the region's top-left in pixels of
    /// the whole scaled page. Lets a zoomed or trimmed view render just
    /// what it shows.
    pub fn render_region(
        &self,
        index: usize,
        scale: f32,
        (x, y): (f32, f32),
        (w, h): (u32, u32),
    ) -> Result<PdfPage, PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (w, h) = (
            u16::try_from(w).map_err(|_| PdfError::Invalid)?,
            u16::try_from(h).map_err(|_| PdfError::Invalid)?,
        );
        if w == 0 || h == 0 || !(scale.is_finite() && scale > 0.0) {
            return Err(PdfError::Invalid);
        }
        let mut ctx = RenderContext::new(w, h);
        let transform = Affine::translate((-f64::from(x), -f64::from(y)))
            * Affine::scale(f64::from(scale))
            * page.initial_transform(true).to_kurbo();
        hayro::render_into(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &mut ctx,
            transform,
        );
        ctx.flush();
        let mut pix = Pixmap::new(w, h);
        ctx.render_with(
            &mut pix,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        to_page(&pix)
    }
}

fn to_page(pix: &Pixmap) -> Result<PdfPage, PdfError> {
    let w = u32::from(pix.width());
    let h = u32::from(pix.height());
    if w == 0 || h == 0 {
        return Err(PdfError::Invalid);
    }
    let rgba = pix.data_as_u8_slice();
    if rgba.len() != w as usize * h as usize * 4 {
        return Err(PdfError::Invalid);
    }
    Ok(PdfPage {
        w,
        h,
        gray: over_white_to_luma(rgba),
    })
}

/// Premultiplied RGBA over the white background, down to Rec. 601 luma.
fn over_white_to_luma(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b, a) = (
            u32::from(px[0]),
            u32::from(px[1]),
            u32::from(px[2]),
            u32::from(px[3]),
        );
        // Straight colour over opaque white: c + 255 * (1 - a/255).
        let over = |c: u32| c + (255 * (255 - a)) / 255;
        let (r, g, b) = (over(r), over(g), over(b));
        out.push(((77 * r + 150 * g + 29 * b) >> 8).min(255) as u8);
    }
    out
}

/// PDF text string: UTF-16BE with BOM, else bytes as-is. Empty means absent.
fn decode_text(raw: &Option<Vec<u8>>) -> Option<String> {
    let bytes = raw.as_ref()?;
    let s = if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[derive(Debug)]
pub struct PdfPage {
    pub w: u32,
    pub h: u32,
    /// Row-major 8-bit gray, `w * h` bytes.
    pub gray: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal valid PDF: Helvetica text, one content stream per
    /// page, plus an Info dict. Offsets are computed, not guessed.
    fn sample_pdf(title: &str, page_texts: &[&str]) -> Vec<u8> {
        // Object numbers: 1 catalog, 2 pages, 3 info, then per page
        // (page, contents), then one shared font.
        let mut objs: Vec<Vec<u8>> = Vec::new();
        objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids: String = (0..page_texts.len())
            .map(|i| format!("{} 0 R ", 4 + i * 2))
            .collect();
        objs.push(
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids,
                page_texts.len()
            )
            .into_bytes(),
        );
        objs.push(
            format!("<< /Title ({}) /Author (Folio Test) >>", pdf_escape(title)).into_bytes(),
        );
        for (i, text) in page_texts.iter().enumerate() {
            let cont_obj = 5 + i * 2;
            objs.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                     /Resources << /Font << /F1 {} 0 R >> >> /Contents {} 0 R >>",
                    4 + page_texts.len() * 2,
                    cont_obj
                )
                .into_bytes(),
            );
            let stream = format!("BT /F1 24 Tf 72 720 Td ({}) Tj ET", pdf_escape(text));
            objs.push(
                format!(
                    "<< /Length {} >>\nstream\n{}\nendstream",
                    stream.len(),
                    stream
                )
                .into_bytes(),
            );
        }
        let font_obj = 4 + page_texts.len() * 2;
        objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        assert_eq!(objs.len(), font_obj);

        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for (i, body) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_at = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets.iter().skip(1) {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn pdf_escape(s: &str) -> String {
        s.replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)")
    }

    #[test]
    fn opens_counts_and_reads_meta() {
        let data = sample_pdf("Hello Title", &["Hello PDF", "Second page"]);
        let doc = PdfDoc::open(data).unwrap();
        assert_eq!(doc.page_count(), 2);
        assert_eq!(
            doc.meta(),
            (
                Some("Hello Title".to_string()),
                Some("Folio Test".to_string())
            )
        );
    }

    #[test]
    fn renders_ink_on_second_page() {
        let data = sample_pdf("T", &["First", "Second"]);
        let doc = PdfDoc::open(data).unwrap();
        // Longer side capped at 300: US Letter (612x792) scales to ~232x300.
        let p = doc.render_page(1, 300).unwrap();
        assert!((230..=234).contains(&p.w), "w {}", p.w);
        assert!((298..=302).contains(&p.h), "h {}", p.h);
        assert_eq!(p.gray.len(), p.w as usize * p.h as usize);
        // "Second" at ~9 pt effective size is only a few dozen dark pixels.
        let ink = p.gray.iter().filter(|&&v| v < 128).count();
        assert!(ink > 10, "page has no text ink");
        let bg = p.gray.iter().filter(|&&v| v > 240).count();
        assert!(bg > p.gray.len() / 2, "background is not white");
    }

    #[test]
    fn render_caps_long_side_not_short_side() {
        let data = sample_pdf("T", &["Hi"]);
        let doc = PdfDoc::open(data).unwrap();
        let p = doc.render_page(0, 1200).unwrap();
        assert!((925..=930).contains(&p.w), "w {}", p.w);
        assert!((1198..=1202).contains(&p.h), "h {}", p.h);
    }

    #[test]
    fn region_matches_the_same_part_of_the_whole_page() {
        let doc = PdfDoc::open(sample_pdf("T", &["Hello region"])).unwrap();
        let (pw, ph) = doc.page_size(0).unwrap();
        assert_eq!((pw, ph), (612.0, 792.0));
        let full = doc.render_page(0, 792).unwrap();
        // Scale 1: the text line near the top-left, 72 pt in.
        let r = doc.render_region(0, 1.0, (50.0, 40.0), (300, 60)).unwrap();
        assert_eq!((r.w, r.h), (300, 60));
        let mut diff = 0u64;
        for y in 0..60 {
            for x in 0..300 {
                let a = r.gray[(y * 300 + x) as usize] as i64;
                let b = full.gray[((y + 40) * full.w + x + 50) as usize] as i64;
                diff += a.abs_diff(b);
            }
        }
        assert!(r.gray.iter().any(|&v| v < 128), "region has the text");
        assert!(diff < 300 * 60, "region differs from the page: {diff}");
        assert!(doc.render_region(0, 1.0, (0.0, 0.0), (0, 10)).is_err());
    }

    #[test]
    fn rejects_junk_empty_and_bad_index() {
        assert!(matches!(
            PdfDoc::open(b"not a pdf".to_vec()),
            Err(PdfError::Invalid)
        ));
        assert!(matches!(PdfDoc::open(Vec::new()), Err(PdfError::Invalid)));
        let doc = PdfDoc::open(sample_pdf("T", &["Hi"])).unwrap();
        assert!(matches!(doc.render_page(7, 300), Err(PdfError::Invalid)));
    }

    #[test]
    fn decode_text_handles_bom_and_empty() {
        assert_eq!(decode_text(&None), None);
        assert_eq!(decode_text(&Some(vec![])), None);
        assert_eq!(decode_text(&Some(b"  ".to_vec())), None);
        assert_eq!(
            decode_text(&Some(b"Plain".to_vec())),
            Some("Plain".to_string())
        );
        let mut utf16 = vec![0xFE, 0xFF];
        for u in "Héllo".encode_utf16() {
            utf16.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_text(&Some(utf16)), Some("Héllo".to_string()));
    }
}
