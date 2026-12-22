//! The drawing kit the v6 screens are built from.
//!
//! - `vector`: SVG path data drawn anti-aliased into a gray canvas, with the
//!   placement [`vector::Xf`] and the rounded shapes
//! - `icons`: the prototype's icon set and the battery
//! - `art`: the library covers and the sleep picture
//! - `widgets`: buttons, rows, status line, progress bar and bubble, each with
//!   the touch area it pushes into a scene
//! - `sheet`: the contact sheet that checks all of the above (tests only)
//!
//! The drawing is checked against the prototype on the host, with pixel
//! comparisons of the contact sheets. It has not been seen on the Kindle (verify).

pub mod art;
pub mod icons;
pub mod vector;
pub mod widgets;

#[cfg(test)]
mod sheet;
