//! Home.

use super::App;
use crate::art::DayPart;
use crate::kit::text::digits;
use crate::link::Link;
use crate::reader::Reader;
use crate::screens::home::{self, HomeData, Lead, Other, State as Shown};
use crate::screens::Drawn;

impl<L: Link> App<L> {
    /// Home, with a fresh look at the books folder.
    pub(super) fn enter_home(&mut self) {
        self.rescan();
        self.lib.want_home(&self.root, &self.state);
    }

    pub(super) fn draw_home(&mut self) -> Drawn {
        let (date, tod) = today();
        let d = HomeData {
            date,
            battery: crate::device::battery_percent(),
            tod,
            sky: self.motion.sky(),
            lead: self.lib.lead(&self.state).map(|i| self.lead(i)),
            others: self
                .lib
                .others(&self.state)
                .into_iter()
                .map(|i| Other {
                    book: self.lib.face(i, None),
                    fresh: self.lib.entries[i].opened == 0,
                })
                .collect(),
        };
        self.sky_drawn(home::sky_of(&d));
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
            book: self.lib.face(i, Some(self.lib.home_size(&self.state))),
            state,
            share: self.state.read_fraction(&e.rel),
            written: self.has_writing(&e.rel),
        }
    }

    /// "Chapter Seven · page 41 / 84"; what was saved when the book is not
    /// open or its pages are not counted yet.
    fn where_is(&self, rel: &str) -> String {
        match self.text().filter(|r| r.rel == rel) {
            Some(r) => where_in(r).unwrap_or_else(|| r.chapter_label()),
            None => self.state.place(rel).label,
        }
    }
}

/// "Chapter Seven · page 41 / 84", once the pages are counted.
pub(super) fn where_in(r: &Reader) -> Option<String> {
    let (page, all) = r.page_numbers()?;
    let deva = r.devanagari();
    let (page, all) = (digits(page, deva), digits(all, deva));
    let word = if deva { "पृष्ठ" } else { "page" };
    Some(format!("{} · {word} {page} / {all}", r.chapter_label()))
}

/// The date as Home writes it, and the part of the day.
fn today() -> (String, DayPart) {
    let Some(now) = crate::device::local_now() else {
        return (String::new(), DayPart::Morning);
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
    let name = |l: &[&'static str], i: u32| l.get(i as usize).copied().unwrap_or("");
    let date = format!(
        "{} {} {}",
        name(&days, now.weekday),
        now.day,
        name(&months, now.month.wrapping_sub(1))
    );
    (date, DayPart::at_hour(now.hour))
}
