//! Writing on a PDF: the bar, answer pages, the question over the paper
//! ("split"), and Done.
//!
//! What is here: the state of the bar and the sheets, and every transition
//! between them. What is not here yet, each marked CALL SITE: keeping
//! strokes, the eraser, undo, answer pages in the document, and the two
//! halves of the split.

use std::io;

use folio_layout::Canvas;

use super::{App, LiveInk, Sheet};
use crate::kit::{Rect, H, W};
use crate::link::{rect_union, Link};
use crate::proto::{INK_STYLE_HIGHLIGHTER, INK_STYLE_PEN, MODE_CONTENT, PHASE_UP};
use crate::screens::write::{self, Act, AddPages, Bar, Tool, BAR, BETWEEN, QUESTION};
use crate::screens::{Hits, Screen};

#[derive(Default)]
pub(super) struct Write {
    /// The bar is up and the pen writes.
    pub on: bool,
    bar: Bar,
    add: AddPages,
    split: bool,
    /// Question on show in the split.
    question: usize,
    half: usize,
    /// Changes Undo can take back.
    done: Vec<Change>,
    /// A stroke is under way.
    down: bool,
}

/// CALL SITE: a stroke drawn, strokes rubbed out, a page added or removed.
enum Change {}

impl<L: Link> App<L> {
    pub(super) fn start_writing(&mut self) -> io::Result<()> {
        if self.pdf().is_none() {
            return Ok(());
        }
        self.sheet = None;
        self.read.undo = None;
        self.write.on = true;
        self.write.split = false;
        self.show(MODE_CONTENT)
    }

    fn stop_writing(&mut self) -> io::Result<()> {
        self.write.on = false;
        self.write.split = false;
        self.sheet = None;
        self.show(MODE_CONTENT)
    }

    /// Draws the bar, and the split, over the page.
    pub(super) fn draw_writing(&mut self, c: &mut Canvas, hits: &mut Hits) {
        let (page, pages) = self.pdf().map_or((0, 1), |r| (r.page(), r.page_count()));
        self.write.bar.page = page;
        self.write.bar.pages = pages;
        self.write.bar.name = format!("Page {}", page + 1);
        self.write.bar.can_undo = !self.write.done.is_empty();
        // CALL SITE: true on the last answer page.
        self.write.bar.last_answer = false;
        write::bar(&mut self.fonts, c, hits, &self.write.bar);
        if self.write.split {
            write::between(
                &mut self.fonts,
                c,
                hits,
                self.write.question,
                self.write.half,
            );
        }
    }

    pub(super) fn draw_write_sheet(&mut self, c: &mut Canvas, s: &Sheet) -> Hits {
        match s {
            Sheet::AddPages => write::add_pages(&mut self.fonts, c, &self.write.add),
            _ => {
                let counts = self.rel().and_then(|r| self.writing_counts(&r));
                write::done(&mut self.fonts, c, &counts.unwrap_or_default())
            }
        }
    }

    pub(super) fn write_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Tool(t) => {
                self.write.bar.tool = t;
                self.update()
            }
            Act::Pen(i) => {
                self.write.bar.tool = Tool::Pen;
                self.write.bar.pen = i;
                self.update()
            }
            Act::Undo => self.write_undo(),
            Act::Turn(by) => {
                let Some((r, _)) = self.pdf_parts() else {
                    return Ok(());
                };
                let to = r.page().saturating_add_signed(by as isize);
                if to >= r.page_count() || !r.go_to_page(to) {
                    return Ok(());
                }
                self.note_place();
                self.show(MODE_CONTENT)
            }
            // CALL SITE: adds `self.write.add.many` pages at once.
            Act::AddPage | Act::AddNow => {
                self.sheet = None;
                self.update()
            }
            Act::More => self.open_sheet(Sheet::AddPages),
            Act::Paper(p) => {
                self.write.add.paper = p;
                self.update_sheet()
            }
            Act::Many(n) => {
                self.write.add.many = n;
                self.update_sheet()
            }
            Act::AtEnd(v) => {
                self.write.add.at_end = v;
                self.update_sheet()
            }
            // CALL SITE: takes the answer page on screen out.
            Act::RemovePage => {
                self.sheet = None;
                self.update()
            }
            Act::Split(v) => {
                self.write.split = v;
                self.update()
            }
            Act::Question(by) => {
                let all = self.pdf().map_or(1, |r| r.page_count());
                let q = self.write.question.saturating_add_signed(by as isize);
                self.write.question = q.min(all - 1);
                self.update()
            }
            Act::Half(i) => {
                self.write.half = i;
                self.update()
            }
            Act::Done => match self.rel().is_some_and(|r| self.has_writing(&r)) {
                true => self.open_sheet(Sheet::Done),
                false => self.stop_writing(),
            },
            Act::Close => {
                self.stop_writing()?;
                self.save_before_slow();
                Ok(())
            }
        }
    }

    pub(super) fn write_undo(&mut self) -> io::Result<()> {
        match self.write.done.pop() {
            Some(c) => match c {},
            None => Ok(()),
        }
    }

    // ------------------------------------------------------------------ pen

    /// The paper: below the bar, or below the question.
    fn paper(&self) -> Rect {
        let top = match self.write.split {
            true => BAR + QUESTION + BETWEEN,
            false => BAR,
        };
        Rect::new(0, top, W, H - top)
    }

    /// Where the pen leaves ink now, and how it looks.
    ///
    /// CALL SITE: the width of the chosen pen times the zoom; one place for
    /// each half when an answer page is beside the page.
    pub(super) fn write_ink(&self) -> Option<LiveInk> {
        match self.write.bar.tool {
            Tool::Pen => Some((vec![self.paper()], INK_STYLE_PEN, 0)),
            Tool::Highlight => Some((vec![self.paper()], INK_STYLE_HIGHLIGHTER, 0)),
            // Rubbing out leaves no ink.
            Tool::Eraser => None,
        }
    }

    pub(super) fn write_pen_busy(&self) -> bool {
        self.write.down
    }

    /// The pen on the paper.
    pub(super) fn write_pen(
        &mut self,
        phase: i32,
        x: i32,
        y: i32,
        _pressure: i32,
        _ms: u64,
    ) -> io::Result<()> {
        self.write.down = phase != PHASE_UP && phase != crate::proto::PHASE_CANCEL;
        let dot = (x - 24, y - 24, 48, 48);
        self.ink_box = Some(self.ink_box.map_or(dot, |b| rect_union(b, dot)));
        if self.write.down {
            return Ok(());
        }
        // CALL SITE: keep the stroke and draw it. Until then its live ink
        // is taken off again, so nothing looks saved that is not.
        self.clear_ink()
    }

    // ---------------------------------------------------- what is written

    /// Whether a file has writing on it.
    pub(super) fn has_writing(&self, _rel: &str) -> bool {
        false
    }

    /// "2 questions, 3 answer pages" for a file with writing.
    pub(super) fn writing_counts(&self, _rel: &str) -> Option<String> {
        None
    }

    /// Takes all writing and answer pages off a file.
    pub(super) fn clear_writing(&mut self, _rel: &str) {}

    /// Back to the page after Export.
    pub(super) fn after_export(&mut self) -> io::Result<()> {
        self.go(Screen::Read)
    }
}
