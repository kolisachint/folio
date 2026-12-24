//! Folio for the reMarkable 2 (milestone 1: read): library, EPUB/
//! Markdown/text reading, page turns, text size and remembered place,
//! talking to the separate Qt shell over the contract in
//! `remarkable/docs/ARCHITECTURE.md`.
//!
//! This crate never opens a device file: the screen arrives as a
//! shared frame file named by the shell and input arrives over a
//! unix socket. It reads the battery charge from sysfs (`device`).

pub mod app;
pub mod art;
pub mod book;
pub mod book_page;
pub mod device;
pub mod draw;
pub mod gesture;
pub mod highlights;
pub mod icons;
pub mod ink;
pub mod libmeta;
pub mod library;
pub mod link;
pub mod minimap;
pub mod pdf_reader;
pub mod proto;
pub mod reader_view;
pub mod receive;
pub mod receiver;
pub mod screens;
pub mod spread;
pub mod state;
pub mod ui;
pub mod worksheet;
