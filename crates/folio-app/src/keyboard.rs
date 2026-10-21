//! What the New folder keyboard keys do to the typed name (spec: New folder).
//!
//! Pure logic, no device code. The keyboard lays out capitals (`Key::Char('Q')`);
//! this module decides the case of each letter that is typed. Lowercase is the
//! default, the first letter of an empty name is a capital, and Shift is a
//! one-shot capital for the next letter.

use crate::naming::{self, NameError, MAX_NAME_BYTES};
use crate::zones::Key;

/// Whether the next letter typed is a capital: Shift is on, or the name is empty.
pub fn capitals_next(name: &str, shift: bool) -> bool {
    shift || name.is_empty()
}

/// The character a letter key adds in the current case. Digits and punctuation
/// have no case and come back unchanged.
pub fn letter_for(ch: char, name: &str, shift: bool) -> char {
    if capitals_next(name, shift) {
        ch.to_ascii_uppercase()
    } else {
        ch.to_ascii_lowercase()
    }
}

/// Apply one key press to the typed name and the Shift state.
///
/// `Toggle`, `Cancel` and `Create` are handled by the caller and change nothing here.
pub fn press(name: &mut String, shift: &mut bool, key: Key) {
    match key {
        Key::Char(ch) => {
            let c = letter_for(ch, name, *shift);
            if name.len() + c.len_utf8() <= MAX_NAME_BYTES {
                name.push(c);
                // One-shot: Shift applies to this letter only.
                *shift = false;
            }
        }
        Key::Space => {
            if name.len() < MAX_NAME_BYTES {
                name.push(' ');
            }
        }
        Key::Back => {
            name.pop();
        }
        Key::Shift => *shift = !*shift,
        Key::Toggle | Key::Cancel | Key::Create => {}
    }
}

/// Check the typed name before it is used. Returns the trimmed name.
pub fn validate(name: &str) -> Result<String, NameError> {
    naming::check_folder_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_str(name: &mut String, shift: &mut bool, text: &str) {
        for ch in text.chars() {
            let key = if ch == ' ' {
                Key::Space
            } else {
                Key::Char(ch.to_ascii_uppercase())
            };
            press(name, shift, key);
        }
    }

    #[test]
    fn letters_are_lowercase_by_default() {
        let (mut name, mut shift) = (String::from("x"), false);
        type_str(&mut name, &mut shift, "ABC");
        assert_eq!(name, "xabc");
    }

    #[test]
    fn first_letter_of_empty_name_is_capital() {
        let (mut name, mut shift) = (String::new(), false);
        type_str(&mut name, &mut shift, "fiction");
        assert_eq!(name, "Fiction");
    }

    #[test]
    fn backspace_to_empty_capitalises_next_letter() {
        let (mut name, mut shift) = (String::from("notes"), false);
        for _ in 0..5 {
            press(&mut name, &mut shift, Key::Back);
        }
        assert!(name.is_empty());
        type_str(&mut name, &mut shift, "z");
        assert_eq!(name, "Z");
    }

    #[test]
    fn shift_is_a_one_shot_capital() {
        let (mut name, mut shift) = (String::from("a"), false);
        press(&mut name, &mut shift, Key::Shift);
        assert!(shift);
        type_str(&mut name, &mut shift, "b");
        assert!(!shift, "Shift clears after one letter");
        type_str(&mut name, &mut shift, "c");
        assert_eq!(name, "aBc");
    }

    #[test]
    fn shift_tapped_twice_is_off() {
        let (mut name, mut shift) = (String::from("a"), false);
        press(&mut name, &mut shift, Key::Shift);
        press(&mut name, &mut shift, Key::Shift);
        assert!(!shift);
        type_str(&mut name, &mut shift, "b");
        assert_eq!(name, "ab");
    }

    #[test]
    fn shift_on_empty_name_is_still_capital() {
        let (mut name, mut shift) = (String::new(), true);
        type_str(&mut name, &mut shift, "q");
        assert_eq!(name, "Q");
    }

    #[test]
    fn digit_uses_up_shift_and_space_still_types() {
        let (mut name, mut shift) = (String::from("a"), true);
        press(&mut name, &mut shift, Key::Char('7'));
        assert!(!shift, "any typed character uses up the one-shot Shift");
        assert_eq!(name, "a7");
        press(&mut name, &mut shift, Key::Space);
        assert_eq!(name, "a7 ");
    }

    #[test]
    fn typing_stops_at_the_length_limit() {
        let mut name = "a".repeat(MAX_NAME_BYTES);
        let mut shift = false;
        press(&mut name, &mut shift, Key::Char('B'));
        press(&mut name, &mut shift, Key::Space);
        assert_eq!(name.len(), MAX_NAME_BYTES);
        assert!(!name.ends_with('B'));
    }

    #[test]
    fn toggle_cancel_create_do_not_edit_the_name() {
        let (mut name, mut shift) = (String::from("keep"), false);
        for key in [Key::Toggle, Key::Cancel, Key::Create] {
            press(&mut name, &mut shift, key);
        }
        assert_eq!(name, "keep");
    }

    #[test]
    fn validation_refuses_empty_and_unsafe_names() {
        assert_eq!(validate(""), Err(NameError::Empty));
        assert_eq!(validate("   "), Err(NameError::Empty));
        assert_eq!(validate(".hidden"), Err(NameError::Invalid));
        assert_eq!(validate("__MACOSX"), Err(NameError::Invalid));
        assert_eq!(validate("a:b"), Err(NameError::Invalid));
        assert_eq!(
            validate(&"x".repeat(MAX_NAME_BYTES + 1)),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn validation_trims_and_keeps_mixed_case() {
        assert_eq!(
            validate("  Science Fiction (2) "),
            Ok("Science Fiction (2)".to_string())
        );
    }

    #[test]
    fn typed_mixed_case_name_validates() {
        let (mut name, mut shift) = (String::new(), false);
        type_str(&mut name, &mut shift, "sci fi");
        press(&mut name, &mut shift, Key::Shift);
        type_str(&mut name, &mut shift, "t");
        assert_eq!(name, "Sci fiT");
        assert_eq!(validate(&name), Ok("Sci fiT".to_string()));
    }
}
