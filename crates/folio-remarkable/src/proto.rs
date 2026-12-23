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

/// Touch/pen phases.
pub const PHASE_DOWN: i32 = 0;
pub const PHASE_MOVE: i32 = 1;
pub const PHASE_UP: i32 = 2;
pub const PHASE_CANCEL: i32 = 3;

/// PRESENT modes.
pub const MODE_CONTENT: i32 = 0;
pub const MODE_FULL: i32 = 1;
pub const MODE_UI: i32 = 2;

/// INK styles (field 6 of the INK message).
pub const INK_STYLE_PEN: i32 = 0;
pub const INK_STYLE_HIGHLIGHTER: i32 = 1;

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
        m
    }
    pub fn present(seq: i32, x: i32, y: i32, w: i32, h: i32, mode: i32) -> Self {
        let mut m = Msg::new(PRESENT);
        m.f = [seq, x, y, w, h, mode, 0];
        m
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
    /// Live ink off (style 0, empty rectangle).
    pub fn ink_off() -> Self {
        Self::ink(false, 0, 0, 0, 0, INK_STYLE_PEN)
    }
    pub fn quit() -> Self {
        Msg::new(QUIT)
    }
    pub fn is_known(&self) -> bool {
        (1..=9).contains(&self.ty)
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
            Msg::ink_off(),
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
        assert!(b[8..].iter().all(|&v| v == 0));
        let b = encode(&Msg::present(-1, 0, 0, 1404, 1872, 2));
        assert_eq!(&b[4..8], &(-1i32).to_le_bytes());
        assert_eq!(&b[16..20], &1404i32.to_le_bytes());
        assert_eq!(&b[24..28], &2i32.to_le_bytes());
    }

    #[test]
    fn unknown_types_decode_and_are_flagged_unknown() {
        for ty in [0, 10, 999, u32::MAX] {
            let m = Msg {
                ty,
                f: [1, 2, 3, 4, 5, 6, 7],
            };
            assert!(!m.is_known());
            assert_eq!(decode(&encode(&m)), m, "unknown type {ty} round-trips");
        }
        for ty in 1..=9 {
            assert!(Msg::new(ty).is_known());
        }
    }
}
