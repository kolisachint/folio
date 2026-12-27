//! Folio for the reMarkable 2 (milestone 1: read): library, EPUB/
//! Markdown/text reading, page turns, text size and remembered place,
//! talking to the separate Qt shell over the contract in
//! `remarkable/docs/ARCHITECTURE.md`.
//!
//! This crate never opens a device file: the screen arrives as a
//! shared frame file named by the shell and input arrives over a
//! unix socket. It reads the battery charge from sysfs (`device`,
//! `battery`).

pub mod app;
pub mod art;
pub mod battery;
pub mod book;
pub mod book_page;
pub mod counts;
pub mod device;
pub mod games;
pub mod gesture;
pub mod highlights;
pub mod ink;
pub mod kept;
pub mod kit;
pub mod libmeta;
pub mod librarian;
pub mod library;
pub mod link;
pub mod minimap;
pub mod paper;
pub mod pdf_reader;
pub mod pen;
pub mod proto;
pub mod reader;
pub mod receive;
pub mod receiver;
pub mod screens;
pub mod state;
pub mod wifi;
pub mod worksheet;
