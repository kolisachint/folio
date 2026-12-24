//! Export: a PDF with its writing, to a phone or computer.

use std::io;

use super::App;
use crate::link::Link;
use crate::screens::export::{self, Act, ExportData};
use crate::screens::Drawn;

#[derive(Default)]
pub(super) struct Export {
    data: ExportData,
}

impl<L: Link> App<L> {
    /// CALL SITE: start the server that gives the file out, and draw the
    /// small pages in idle slices.
    pub(super) fn enter_export(&mut self) {
        self.export = Export::default();
    }

    /// CALL SITE: stop that server.
    pub(super) fn leave_export(&mut self) {
        self.export = Export::default();
    }

    pub(super) fn draw_export(&mut self) -> Drawn {
        export::draw(&mut self.fonts, &self.export.data)
    }

    pub(super) fn export_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Back => return self.after_export(),
            Act::AnswersOnly(v) => self.export.data.answers_only = v,
            Act::GrayPrint(v) => self.export.data.gray_print = v,
            Act::Retry => self.enter_export(),
        }
        self.update()
    }
}
