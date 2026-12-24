//! Writes PDF pages as PNGs, with the time each took.
//!
//! Usage: cargo run -p folio-pdf --example render -- <pdf> <out-dir>
//!
//! Every page as `page-NNN.png` (whole, thin margins), and `zoom2.png`, the
//! top of page 1 at twice the size. The `image` crate is a dev-dependency
//! used only here.

use std::path::Path;
use std::time::Instant;

use folio_pdf::{Margins, Pdf, SCREEN_H, SCREEN_W};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: {} <pdf> <out-dir>", args[0]);
        std::process::exit(2);
    }
    let out = Path::new(&args[2]);
    std::fs::create_dir_all(out)?;
    let t = Instant::now();
    let mut pdf = Pdf::open(Path::new(&args[1]))?;
    println!(
        "{} pages, title={:?} author={:?}, open {:?}",
        pdf.page_count(),
        pdf.title(),
        pdf.author(),
        t.elapsed()
    );
    let t = Instant::now();
    let picture = pdf.survey().is_picture_book();
    println!("margins {:?}, picture book: {picture}", t.elapsed());
    let (w, h) = (SCREEN_W as f32, SCREEN_H as f32);
    let mut save =
        |page: usize, zoom: f32, name: String| -> Result<(), Box<dyn std::error::Error>> {
            let f = pdf.frame(page, Margins::Thin, (SCREEN_W, SCREEN_H), &[])?;
            let at = f.place(zoom, 0.5, 0.0, w, h, false);
            let t = Instant::now();
            let v = pdf.render_placed(page, &at, SCREEN_W, SCREEN_H)?;
            println!("{name}: {:?}", t.elapsed());
            image::GrayImage::from_raw(v.w, v.h, v.pixels)
                .ok_or("size")?
                .save(out.join(name))?;
            Ok(())
        };
    let pages = Pdf::open(Path::new(&args[1]))?.page_count();
    for page in 0..pages {
        save(page, 1.0, format!("page-{:03}.png", page + 1))?;
    }
    save(0, 2.0, "zoom2.png".into())
}
