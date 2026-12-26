//! The 32-byte shell/core messages (remarkable/docs/ARCHITECTURE.md).
//!
//! Every message is eight little-endian 4-byte fields: field 0 is the
//! type (`u32`), fields 1..7 are `i32` and 0 when unused. Pure: no I/O.

pub const VERSION: i32 = 1;
pub const HELLO: u32 = 1;
pub const READY: u32 = 2;
pub const PRESENT: u32 = 3;
pub const PRESENTED: u32 = 4;
pub const TOUCH: u32 = 5;
pub const PEN: u32 = 6;
pub const INK: u32 = 7;
pub const QUIT: u32 = 8;
pub const STOP: u32 = 9;
/// Rectangles where a touch counts as on a button, not on the writing
/// surface (Undo, Writing tools, Show question, the page map standing
/// inside an INK area). A new type, not a new INK field value: an older
/// shell ignores unknown types, while LiveInk::set would read any INK
/// value other than 2 as a new ink area with garbled style/width.
pub const TOUCHAREAS: u32 = 10;
/// The phone page is open or a PDF is being made: the shell counts it as a
/// touch, so its idle quit does not cut a transfer. An older shell ignores it.
pub const ACTIVE: u32 = 11;
/// The tablet is about to suspend; field 0 is why: 0 idle, 1 the power
/// button. Answered with ASLEEP.
pub const SLEEP: u32 = 12;
/// Field 0: 1 = saved and the rest screen has been PRESENTED; 0 = busy,
/// do not sleep.
pub const ASLEEP: u32 = 13;
/// Field 0: 0 slept and woke, 1 did not sleep; field 1 seconds slept.
pub const WAKE: u32 = 14;

/// Touch/pen phases.
pub const PHASE_DOWN: i32 = 0;
pub const PHASE_MOVE: i32 = 1;
pub const PHASE_UP: i32 = 2;
pub const PHASE_CANCEL: i32 = 3;

/// PRESENT modes. Content: a page. Full: a page, and the panel cleans
/// its ghosts. Ui: a small quick change (a button, a mark). Animation:
/// one step of movement (Sweep, the opening cover), black and white and
/// fast; always follow the last step with a content or full PRESENT.
pub const MODE_CONTENT: i32 = 0;
pub const MODE_FULL: i32 = 1;
pub const MODE_UI: i32 = 2;
pub const MODE_ANIMATION: i32 = 3;

/// HELLO field 2: PRESENT field 7 counts the PEN ups its picture holds.
pub const HELLO_PEN_UPS: i32 = 1;
/// HELLO field 2: PEN fields 6 and 7 carry the place in 1/256 pixel
/// (screen places times 256). A shell that does not send it leaves them
/// 0 and the places are the whole pixels in fields 2 and 3, as before;
/// a core that does not know the flag ignores the fields entirely.
pub const HELLO_SUBPIXEL: i32 = 2;

/// INK styles (field 6 of the INK message). The eraser draws nothing.
pub const INK_STYLE_PEN: i32 = 0;
pub const INK_STYLE_HIGHLIGHTER: i32 = 1;
pub const INK_STYLE_ERASER: i32 = 2;

/// INK field 1: ink off, on (one rectangle, replaces all before), or one
/// more rectangle beside those already set.
pub const INK_OFF: i32 = 0;
pub const INK_ON: i32 = 1;
pub const INK_MORE: i32 = 2;
/// The shell keeps this many INK rectangles; further ones are ignored.
pub const INK_RECTS_MAX: usize = 4;
/// TOUCHAREAS field 1: none, this rectangle replaces all before, or one
/// more rectangle beside those already set (as INK field 1).
pub const TOUCHAREAS_OFF: i32 = 0;
pub const TOUCHAREAS_ON: i32 = 1;
pub const TOUCHAREAS_MORE: i32 = 2;
/// The shell keeps this many touch-area rectangles; further ones are ignored.
pub const TOUCH_RECTS_MAX: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Msg {
    pub ty: u32,
    pub f: [i32; 7],
}

impl Msg {
    pub fn new(ty: u32) -> Self {
        Msg { ty, f: [0; 7] }
    }
    pub fn hello() -> Self {
        let mut m = Msg::new(HELLO);
        m.f[0] = VERSION;
        m.f[1] = HELLO_PEN_UPS | HELLO_SUBPIXEL;
        m
    }
    pub fn present(seq: i32, x: i32, y: i32, w: i32, h: i32, mode: i32) -> Self {
        let mut m = Msg::new(PRESENT);
        m.f = [seq, x, y, w, h, mode, 0];
        m
    }
    /// `self`, a PRESENT, made after `ups` PEN ups (field 7).
    pub fn with_pen_ups(mut self, ups: u32) -> Self {
        self.f[6] = ups as i32;
        self
    }
    /// Live ink over `rects` (x, y, w, h), at most [`INK_RECTS_MAX`]: a
    /// stroke stays inside the rectangle it starts in. `width` is in
    /// screen pixels (page units times the zoom); 0 = the style's own
    /// default. No rectangles = off.
    pub fn ink_tool(rects: &[(i32, i32, i32, i32)], style: i32, width: i32) -> Vec<Self> {
        if rects.is_empty() {
            return vec![Self::ink_off()];
        }
        let mut out = Vec::new();
        for (i, r) in rects.iter().take(INK_RECTS_MAX).enumerate() {
            let mut m = Msg::new(INK);
            let on = if i == 0 { INK_ON } else { INK_MORE };
            m.f = [on, r.0, r.1, r.2, r.3, style, width];
            out.push(m);
        }
        out
    }
    pub fn ink(enabled: bool, x: i32, y: i32, w: i32, h: i32, style: i32) -> Self {
        let mut m = Msg::new(INK);
        m.f = [enabled as i32, x, y, w, h, style, 0];
        m
    }
    /// The highlighter live ink over `rect` (x, y, w, h).
    pub fn ink_highlighter(rect: (i32, i32, i32, i32)) -> Self {
        Self::ink(true, rect.0, rect.1, rect.2, rect.3, INK_STYLE_HIGHLIGHTER)
    }
    /// Touch areas (x, y, w, h), at most [`TOUCH_RECTS_MAX`]: buttons
    /// floating inside an INK area, which the shell's palm filter must
    /// judge as outside the ink. No rectangles = none.
    pub fn touch_areas(rects: &[(i32, i32, i32, i32)]) -> Vec<Self> {
        if rects.is_empty() {
            let mut m = Msg::new(TOUCHAREAS);
            m.f[0] = TOUCHAREAS_OFF;
            return vec![m];
        }
        let mut out = Vec::new();
        for (i, r) in rects.iter().take(TOUCH_RECTS_MAX).enumerate() {
            let mut m = Msg::new(TOUCHAREAS);
            let on = if i == 0 {
                TOUCHAREAS_ON
            } else {
                TOUCHAREAS_MORE
            };
            m.f = [on, r.0, r.1, r.2, r.3, 0, 0];
            out.push(m);
        }
        out
    }
    /// Live ink off (style 0, empty rectangle).
    pub fn ink_off() -> Self {
        Self::ink(false, 0, 0, 0, 0, INK_STYLE_PEN)
    }
    pub fn quit() -> Self {
        Msg::new(QUIT)
    }
    pub fn is_known(&self) -> bool {
        (1..=14).contains(&self.ty)
    }
}

pub fn encode(m: &Msg) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[0..4].copy_from_slice(&m.ty.to_le_bytes());
    for (i, v) in m.f.iter().enumerate() {
        out[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode(bytes: &[u8; 32]) -> Msg {
    let ty = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let mut f = [0i32; 7];
    for (i, slot) in f.iter_mut().enumerate() {
        *slot = i32::from_le_bytes(bytes[4 + i * 4..8 + i * 4].try_into().unwrap());
    }
    Msg { ty, f }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_all_types() {
        let cases = [
            Msg::hello(),
            Msg {
                ty: READY,
                f: [1, 1404, 1872, 226, 0, 0, 0],
            },
            Msg::present(7, 0, 0, 1404, 1872, 1),
            Msg {
                ty: PRESENTED,
                f: [7, 0, 0, 0, 0, 0, 0],
            },
            Msg {
                ty: TOUCH,
                f: [PHASE_DOWN, 3, 100, 200, 12345, 0, 0],
            },
            Msg {
                ty: PEN,
                f: [PHASE_UP, 500, 600, 1023, 999, 0, 0],
            },
            Msg::ink(true, 10, 20, 300, 400, INK_STYLE_HIGHLIGHTER),
            Msg::ink_highlighter((1, 2, 3, 4)),
            Msg::touch_areas(&[(1, 2, 3, 4)])[0],
            Msg::touch_areas(&[])[0],
            Msg::ink_off(),
            Msg::present(8, 1, 2, 3, 4, MODE_ANIMATION).with_pen_ups(77),
            Msg::quit(),
            Msg::new(STOP),
            Msg {
                ty: TOUCH,
                f: [-1, -2, -300, 0, i32::MAX, i32::MIN, 42],
            },
        ];
        for m in cases {
            assert_eq!(decode(&encode(&m)), m);
            assert_eq!(encode(&m).len(), 32);
        }
    }

    #[test]
    fn unused_fields_encode_zero_and_layout_is_little_endian() {
        let b = encode(&Msg::hello());
        assert_eq!(&b[0..4], &1u32.to_le_bytes());
        assert_eq!(&b[4..8], &1i32.to_le_bytes());
        assert_eq!(&b[8..12], &(HELLO_PEN_UPS | HELLO_SUBPIXEL).to_le_bytes());
        assert!(b[12..].iter().all(|&v| v == 0));
        let b = encode(&Msg::present(-1, 0, 0, 1404, 1872, 2));
        assert_eq!(&b[4..8], &(-1i32).to_le_bytes());
        assert_eq!(&b[16..20], &1404i32.to_le_bytes());
        assert_eq!(&b[24..28], &2i32.to_le_bytes());
    }

    #[test]
    fn ink_tool_sends_one_message_per_rectangle() {
        let two = Msg::ink_tool(
            &[(0, 124, 1404, 650), (0, 866, 1404, 1006)],
            INK_STYLE_PEN,
            9,
        );
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].f, [INK_ON, 0, 124, 1404, 650, INK_STYLE_PEN, 9]);
        assert_eq!(two[1].f, [INK_MORE, 0, 866, 1404, 1006, INK_STYLE_PEN, 9]);
        assert_eq!(
            Msg::ink_tool(&[], INK_STYLE_ERASER, 0),
            vec![Msg::ink_off()]
        );
        assert_eq!(Msg::ink_tool(&[(0, 0, 9, 9); 9], 0, 1).len(), INK_RECTS_MAX);
        // The old one-rectangle form is the same message, width 0.
        assert_eq!(
            Msg::ink_tool(&[(1, 2, 3, 4)], INK_STYLE_HIGHLIGHTER, 0),
            vec![Msg::ink_highlighter((1, 2, 3, 4))]
        );
    }

    #[test]
    fn touch_areas_send_one_message_per_rectangle() {
        let two = Msg::touch_areas(&[(776, 1724, 220, 104), (1017, 1724, 343, 104)]);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].f, [TOUCHAREAS_ON, 776, 1724, 220, 104, 0, 0]);
        assert_eq!(two[0].ty, TOUCHAREAS);
        assert_eq!(two[1].f, [TOUCHAREAS_MORE, 1017, 1724, 343, 104, 0, 0]);
        let off = Msg::touch_areas(&[]);
        assert_eq!(off.len(), 1);
        assert_eq!(off[0].f, [TOUCHAREAS_OFF, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Msg::touch_areas(&[(0, 0, 9, 9); 9]).len(), TOUCH_RECTS_MAX);
    }

    #[test]
    fn unknown_types_decode_and_are_flagged_unknown() {
        for ty in [0, 15, 999, u32::MAX] {
            let m = Msg {
                ty,
                f: [1, 2, 3, 4, 5, 6, 7],
            };
            assert!(!m.is_known());
            assert_eq!(decode(&encode(&m)), m, "unknown type {ty} round-trips");
        }
        for ty in 1..=14 {
            assert!(Msg::new(ty).is_known());
        }
    }
}
