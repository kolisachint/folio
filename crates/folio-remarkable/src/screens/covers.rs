//! What the screens show of a book, and its cover and spine. The drawing
//! itself is in [`crate::art`].

use std::rc::Rc;

use folio_layout::{Canvas, Fonts, GrayImage};

use crate::art::{self, ArtBook};
use crate::kit::Rect;

/// What a cover or a spine shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookFace {
    pub rel: String,
    pub title: String,
    /// The author, or "PDF, 2 pages".
    pub author: String,
    /// How thick its spine is; 0 while not known.
    pub thick: f32,
    /// The book's own cover, made for the box it goes into.
    pub image: Option<Rc<GrayImage>>,
}

impl BookFace {
    pub fn art(&self) -> ArtBook<'_> {
        ArtBook {
            title: &self.title,
            author: &self.author,
            thick: self.thick,
            note: None,
            photo: self.image.as_deref(),
        }
    }

    /// With `note` in place of the author on its spine.
    pub fn noted<'a>(&'a self, note: &'a str) -> ArtBook<'a> {
        ArtBook {
            note: Some(note),
            ..self.art()
        }
    }
}

/// A cover in `r`.
pub fn cover(f: &mut Fonts, c: &mut Canvas, r: Rect, b: &BookFace) {
    art::draw_cover(c, f, &b.art(), r);
}
