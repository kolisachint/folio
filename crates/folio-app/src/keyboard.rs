//! What the New folder keyboard keys do to the typed name (spec: New folder).
//!
//! Pure logic, no device code. The keyboard lays out lowercase letters
//! (`Key::Char('q')`); the `upper` flag decides the case of the next letter.
//! The rules follow the v6 prototype's `key()`:
//!
//! - a letter or sign clears `upper`, a space sets it;
//! - Shift toggles it;
//! - when the name becomes empty (Backspace, or the 123 page switch) it is set.
//!
//! So the first letter of a name is a capital, and the field starts empty.

use crate::naming::{NameError, MAX_FOLDER_CHARS};

/// A key on the on-screen keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Back,
    Space,
    /// Capital or small letters.
    Shift,
    /// Switch between the letter page and the 123 page.
    Toggle,
    Cancel,
    Create,
}

/// The character a letter key adds in the current case. Digits and signs have
/// no case and come back unchanged.
pub fn letter_for(ch: char, upper: bool) -> char {
    if upper {
        ch.to_ascii_uppercase()
    } else {
        ch.to_ascii_lowercase()
    }
}

/// Apply one key press to the typed name and the case flag.
///
/// Returns [`NameError::TooLong`] when the name already has
/// [`MAX_FOLDER_CHARS`] characters and a letter or space would go past it.
/// `Toggle`, `Cancel` and `Create` are handled by the caller; `Toggle` only
/// sets the case flag here, as the prototype does when the page changes.
pub fn press(name: &mut String, upper: &mut bool, key: Key) -> Result<(), NameError> {
    match key {
        Key::Char(ch) => {
            if name.chars().count() >= MAX_FOLDER_CHARS {
                return Err(NameError::TooLong);
            }
            name.push(letter_for(ch, *upper));
            *upper = false;
        }
        Key::Space => {
            if name.chars().count() >= MAX_FOLDER_CHARS {
                return Err(NameError::TooLong);
            }
            name.push(' ');
            *upper = true;
        }
        Key::Back => {
            name.pop();
            *upper = name.is_empty();
        }
        Key::Shift => *upper = !*upper,
        Key::Toggle => *upper = name.is_empty(),
        Key::Cancel | Key::Create => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::naming;

    /// Types `text` as the keyboard does: spaces as Space, the rest as
    /// lowercase letter keys, so the case comes from the flag alone.
    fn type_str(name: &mut String, upper: &mut bool, text: &str) {
        for ch in text.chars() {
            let key = if ch == ' ' {
                Key::Space
            } else {
                Key::Char(ch.to_ascii_lowercase())
            };
            press(name, upper, key).unwrap();
        }
    }

    #[test]
    fn a_new_name_starts_empty_with_a_capital_first_letter() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, "fiction");
        assert_eq!(name, "Fiction");
    }

    #[test]
    fn letters_after_the_first_are_lowercase() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, "a");
        assert!(!upper, "a letter clears the flag");
        type_str(&mut name, &mut upper, "bc");
        assert_eq!(name, "Abc");
    }

    #[test]
    fn space_sets_the_capital_for_the_next_letter() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, "sci fi");
        assert_eq!(name, "Sci Fi");
        type_str(&mut name, &mut upper, "t");
        assert_eq!(name, "Sci Fit");
    }

    #[test]
    fn shift_toggles_the_case() {
        let (mut name, mut upper) = (String::new(), true);
        press(&mut name, &mut upper, Key::Char('a')).unwrap();
        assert!(!upper);
        press(&mut name, &mut upper, Key::Shift).unwrap();
        assert!(upper);
        press(&mut name, &mut upper, Key::Char('b')).unwrap();
        assert_eq!(name, "AB", "the letter after Shift is a capital");
        press(&mut name, &mut upper, Key::Shift).unwrap();
        press(&mut name, &mut upper, Key::Shift).unwrap();
        assert!(!upper, "two Shift presses cancel out");
    }

    #[test]
    fn backspace_to_empty_sets_the_capital() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, "notes");
        for _ in 0..5 {
            press(&mut name, &mut upper, Key::Back).unwrap();
        }
        assert!(name.is_empty());
        assert!(upper);
        type_str(&mut name, &mut upper, "z");
        assert_eq!(name, "Z");
    }

    #[test]
    fn backspace_that_leaves_text_keeps_the_case() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, "ab");
        press(&mut name, &mut upper, Key::Back).unwrap();
        assert_eq!(name, "A");
        assert!(!upper);
    }

    #[test]
    fn toggle_sets_the_flag_to_name_is_empty() {
        let (mut name, mut upper) = (String::from("x"), true);
        press(&mut name, &mut upper, Key::Toggle).unwrap();
        assert!(!upper, "a name that is not empty clears the flag");
        name.clear();
        press(&mut name, &mut upper, Key::Toggle).unwrap();
        assert!(upper, "an empty name sets the flag");
    }

    #[test]
    fn symbol_and_digit_keys_type_as_they_are() {
        let (mut name, mut upper) = (String::from("a"), false);
        for ch in ['7', '-', '_', '.', ',', '!', '(', ')', '@', '\''] {
            press(&mut name, &mut upper, Key::Char(ch)).unwrap();
        }
        assert_eq!(name, "a7-_.,!()@'");
    }

    #[test]
    fn digit_and_space_still_type() {
        let (mut name, mut upper) = (String::from("a"), false);
        press(&mut name, &mut upper, Key::Char('7')).unwrap();
        assert_eq!(name, "a7");
        press(&mut name, &mut upper, Key::Space).unwrap();
        assert_eq!(name, "a7 ");
        assert!(upper);
    }

    #[test]
    fn typing_stops_at_30_characters_with_the_error() {
        let (mut name, mut upper) = (String::new(), true);
        type_str(&mut name, &mut upper, &"a".repeat(30));
        assert_eq!(name.chars().count(), 30);
        assert_eq!(
            press(&mut name, &mut upper, Key::Char('b')),
            Err(NameError::TooLong)
        );
        assert_eq!(name.chars().count(), 30, "the 31st letter is not added");
        assert_eq!(
            press(&mut name, &mut upper, Key::Space),
            Err(NameError::TooLong)
        );
        assert_eq!(name.chars().count(), 30);
        // Backspace makes room again.
        press(&mut name, &mut upper, Key::Back).unwrap();
        assert!(press(&mut name, &mut upper, Key::Char('b')).is_ok());
        assert_eq!(name.chars().count(), 30);
    }

    #[test]
    fn devanagari_marks_are_typed_as_given() {
        let (mut name, mut upper) = (String::new(), true);
        for ch in "हिंदी".chars() {
            press(&mut name, &mut upper, Key::Char(ch)).unwrap();
        }
        assert_eq!(name, "हिंदी");
        assert_eq!(naming::check_folder_name(&name), Ok("हिंदी".to_string()));
    }

    #[test]
    fn cancel_and_create_do_not_edit_the_name() {
        let (mut name, mut upper) = (String::from("keep"), false);
        for key in [Key::Cancel, Key::Create] {
            press(&mut name, &mut upper, key).unwrap();
        }
        assert_eq!(name, "keep");
        assert!(!upper);
    }

    #[test]
    fn validation_refuses_empty_and_unsafe_names() {
        assert_eq!(naming::check_folder_name(""), Err(NameError::Empty));
        assert_eq!(naming::check_folder_name("   "), Err(NameError::Empty));
        assert_eq!(naming::check_folder_name("..."), Err(NameError::Empty));
        assert_eq!(
            naming::check_folder_name(".hidden"),
            Err(NameError::LeadingDot)
        );
        assert_eq!(
            naming::check_folder_name("__MACOSX"),
            Err(NameError::Invalid)
        );
        assert_eq!(naming::check_folder_name("a:b"), Err(NameError::Invalid));
        assert_eq!(
            naming::check_folder_name(&"x".repeat(MAX_FOLDER_CHARS + 1)),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn validation_trims_and_keeps_mixed_case() {
        assert_eq!(
            naming::check_folder_name("  Science Fiction (2) "),
            Ok("Science Fiction (2)".to_string())
        );
    }
}
