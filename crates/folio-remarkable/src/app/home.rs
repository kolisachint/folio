//! Home.

use super::App;
use crate::link::Link;
use crate::screens::covers::{tod, Tod};
use crate::screens::home::{self, HomeData, Lead, Other, State as Shown};
use crate::screens::Drawn;

impl<L: Link> App<L> {
    /// Home, with a fresh look at the books folder.
    pub(super) fn enter_home(&mut self) {
        self.rescan();
        self.lib.want_home_covers(&self.root, &self.state);
    }

    pub(super) fn draw_home(&mut self) -> Drawn {
        let (date, tod) = today();
        let d = HomeData {
            date,
            tod,
            lead: self.lib.lead(&self.state).map(|i| self.lead(i)),
            others: self
                .lib
                .others(&self.state)
                .into_iter()
                .map(|i| Other {
                    book: self.lib.face(i),
                    thick: self.lib.thick(i),
                    fresh: self.lib.entries[i].opened == 0,
                })
                .collect(),
        };
        home::draw(&mut self.fonts, &d)
    }

    fn lead(&self, i: usize) -> Lead {
        let e = &self.lib.entries[i];
        let state = if self.state.finished(&e.rel) {
            Shown::Finished
        } else if e.opened == 0 {
            Shown::New
        } else {
            Shown::Reading(self.where_is(&e.rel))
        };
        Lead {
            book: self.lib.face(i),
            state,
            share: self.state.read_fraction(&e.rel),
            written: self.has_writing(&e.rel),
        }
    }

    /// "Chapter Seven · page 41 / 84"; what was saved when the book is not
    /// open or its pages are not counted yet.
    fn where_is(&self, rel: &str) -> String {
        match self.text().filter(|r| r.rel == rel) {
            Some(r) => match r.page_numbers() {
                Some((page, all)) => format!("{} · page {page} / {all}", r.chapter_label()),
                None => r.chapter_label(),
            },
            None => self.state.place(rel).label,
        }
    }
}

/// The date as Home writes it, and the part of the day.
fn today() -> (String, Tod) {
    // SAFETY: `tm` is plain data and both pointers are valid for the call.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return (String::new(), Tod::Morning);
        }
        tm
    };
    let days = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let name = |l: &[&'static str], i: i32| l.get(i.max(0) as usize).copied().unwrap_or("");
    let date = format!(
        "{} {} {}",
        name(&days, tm.tm_wday),
        tm.tm_mday,
        name(&months, tm.tm_mon)
    );
    (date, tod(tm.tm_hour.max(0) as u32 % 24))
}
