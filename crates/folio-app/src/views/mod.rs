//! The v6 screens. Each function draws one screen, or a layer over one, into
//! the canvas and records its touch areas in the scene. The size of the canvas
//! gives the orientation: wider than tall is landscape.

pub mod home;
pub mod reader;
pub mod screens;
pub mod sheets;

#[cfg(test)]
mod sheet_shots;
