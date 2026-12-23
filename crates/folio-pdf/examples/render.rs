//! Writes PDF pages as PNGs, with the render time of each page.
//!
//! Usage: cargo run -p folio-pdf --example render -- <pdf> <out-dir>
//!
//! Every page is written as `page-NNN.png` (screen fit, trimmed),
//! plus `page-001-zoom2.png`, a zoom-2 region of page 1. The `image`
//! crate is a dev-dependency used only here.

use std::path::Path;
use std::time::Instant;

use folio_pdf::{Pdf, Point, SCREEN_H, SCREEN_W};

fn save(view: &folio_pdf::View, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let img = image::GrayImage::from_raw(view.image.w, view.image.h, view.image.pixels.clone())
        .ok_or("image buffer size mismatch")?;
    img.save(path)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: {} <pdf> <out-dir>", args[0]);
        std::process::exit(2);
    }
    let pdf_path = Path::new(&args[1]);
    let out = Path::new(&args[2]);
    std::fs::create_dir_all(out)?;

    let mut pdf = Pdf::open(pdf_path)?;
    println!(
        "{}: {} pages, title={:?} author={:?}",
        pdf_path.display(),
        pdf.page_count(),
        pdf.title(),
        pdf.author()
    );
    for page in 0..pdf.page_count() {
        let (pw, ph) = pdf.page_size(page)?;
        let t = Instant::now();
        let view = pdf.render_fit(page, SCREEN_W, SCREEN_H, true)?.clone();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let dest = out.join(format!("page-{:03}.png", page + 1));
        save(&view, &dest)?;
        let ink = view.image.pixels.iter().filter(|&&v| v < 128).count();
        println!(
            "page {} ({pw:.0}x{ph:.0} pt): {ms:.1} ms -> {} (ink {ink})",
            page + 1,
            dest.display()
        );
    }
    if pdf.page_count() > 0 {
        let t = Instant::now();
        let view = pdf
            .render_region(0, 2.0, 0.0, 0.0, SCREEN_W, SCREEN_H, true)?
            .clone();
        let dest = out.join("page-001-zoom2.png");
        save(&view, &dest)?;
        let corner = view
            .transform
            .screen_to_page(Point::new(0.0, 0.0))
            .unwrap_or(Point::new(f32::NAN, f32::NAN));
        println!(
            "page 1 zoom2 region: {:.1} ms -> {} (top-left page pt {:.1},{:.1})",
            t.elapsed().as_secs_f64() * 1e3,
            dest.display(),
            corner.x,
            corner.y
        );
    }
    Ok(())
}
