//! What the New folder keyboard keys do to the typed name (spec: New folder).
//!
//! Pure logic, no device code. The keyboard lays out lowercase letters
//! (`Key::Char('q')`); this module decides the case of each letter that is
//! typed. Lowercase is the default and the first letter of an empty name is a
//! capital. The field starts with the prefilled name "New folder"; the first
//! key or Backspace replaces it (`fresh`).

use crate::naming::{self, NameError, MAX_FOLDER_CHARS};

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

/// Whether the next letter typed is a capital: the name is empty.
pub fn capitals_next(name: &str) -> bool {
    name.is_empty()
}

/// The character a letter key adds in the current case. Digits and punctuation
/// have no case and come back unchanged.
pub fn letter_for(ch: char, name: &str) -> char {
    if capitals_next(name) {
        ch.to_ascii_uppercase()
    } else {
        ch.to_ascii_lowercase()
    }
}

/// Apply one key press to the typed name and the prefilled state.
///
/// `Limit` is returned when the name is already at 40 characters and a letter
/// or space would go past it; the caller shows "Up to 40 characters".
/// `Toggle`, `Cancel` and `Create` are handled by the caller and change nothing here.
pub fn press(name: &mut String, fresh: &mut bool, key: Key) -> Result<(), NameError> {
    match key {
        Key::Char(ch) => {
            if *fresh {
                name.clear();
                *fresh = false;
            }
            if name.chars().count() >= MAX_FOLDER_CHARS {
                return Err(NameError::TooLong);
            }
            let c = letter_for(ch, name);
            name.push(c);
        }
        Key::Space => {
            if *fresh {
                name.clear();
                *fresh = false;
            }
            if name.chars().count() >= MAX_FOLDER_CHARS {
                return Err(NameError::TooLong);
            }
            name.push(' ');
        }
        Key::Back => {
            if *fresh {
                name.clear();
                *fresh = false;
            } else {
                name.pop();
            }
        }
        Key::Shift | Key::Toggle | Key::Cancel | Key::Create => {}
    }
    Ok(())
}

/// Check the typed name before it is used. Returns the trimmed name.
pub fn validate(name: &str) -> Result<String, NameError> {
    naming::check_folder_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_str(name: &mut String, fresh: &mut bool, text: &str) {
        for ch in text.chars() {
            let key = if ch == ' ' {
                Key::Space
            } else {
                Key::Char(ch.to_ascii_lowercase())
            };
            press(name, fresh, key).unwrap();
        }
    }

    #[test]
    fn letters_are_lowercase_by_default() {
        let (mut name, mut fresh) = (String::from("x"), false);
        type_str(&mut name, &mut fresh, "abc");
        assert_eq!(name, "xabc");
    }

    #[test]
    fn first_letter_of_empty_name_is_capital() {
        let (mut name, mut fresh) = (String::new(), false);
        type_str(&mut name, &mut fresh, "fiction");
        assert_eq!(name, "Fiction");
    }

    #[test]
    fn backspace_to_empty_capitalises_next_letter() {
        let (mut name, mut fresh) = (String::from("notes"), false);
        for _ in 0..5 {
            press(&mut name, &mut fresh, Key::Back).unwrap();
        }
        assert!(name.is_empty());
        type_str(&mut name, &mut fresh, "z");
        assert_eq!(name, "Z");
    }

    #[test]
    fn first_key_replaces_the_prefilled_name() {
        let (mut name, mut fresh) = (String::from("New folder"), true);
        type_str(&mut name, &mut fresh, "a");
        assert_eq!(name, "A");
        assert!(!fresh);
    }

    #[test]
    fn backspace_replaces_the_prefilled_name() {
        let (mut name, mut fresh) = (String::from("New folder"), true);
        press(&mut name, &mut fresh, Key::Back).unwrap();
        assert_eq!(name, "");
        assert!(!fresh);
        press(&mut name, &mut fresh, Key::Back).unwrap();
        assert_eq!(name, "");
    }

    #[test]
    fn space_replaces_the_prefilled_name_too() {
        let (mut name, mut fresh) = (String::from("New folder"), true);
        press(&mut name, &mut fresh, Key::Space).unwrap();
        assert_eq!(name, " ");
        assert!(!fresh);
    }

    #[test]
    fn symbol_and_digit_keys_type_as_they_are() {
        let (mut name, mut fresh) = (String::from("a"), false);
        for ch in ['7', '-', '_', '.', ',', '!', '(', ')', '@', '\''] {
            press(&mut name, &mut fresh, Key::Char(ch)).unwrap();
        }
        assert_eq!(name, "a7-_.,!()@'");
    }

    #[test]
    fn digit_and_space_still_type() {
        let (mut name, mut fresh) = (String::from("a"), false);
        press(&mut name, &mut fresh, Key::Char('7')).unwrap();
        assert_eq!(name, "a7");
        press(&mut name, &mut fresh, Key::Space).unwrap();
        assert_eq!(name, "a7 ");
    }

    #[test]
    fn typing_stops_at_40_characters_with_the_error() {
        let (mut name, mut fresh) = (String::new(), false);
        type_str(&mut name, &mut fresh, &"a".repeat(40));
        assert_eq!(name.chars().count(), 40);
        assert_eq!(
            press(&mut name, &mut fresh, Key::Char('b')),
            Err(NameError::TooLong)
        );
        assert_eq!(name.chars().count(), 40, "the 41st letter is not added");
        assert_eq!(
            press(&mut name, &mut fresh, Key::Space),
            Err(NameError::TooLong)
        );
        assert_eq!(name.chars().count(), 40);
        // Backspace makes room again.
        press(&mut name, &mut fresh, Key::Back).unwrap();
        assert!(press(&mut name, &mut fresh, Key::Char('b')).is_ok());
        assert_eq!(name.chars().count(), 40);
    }

    #[test]
    fn toggle_cancel_create_do_not_edit_the_name() {
        let (mut name, mut fresh) = (String::from("keep"), false);
        for key in [Key::Toggle, Key::Cancel, Key::Create] {
            press(&mut name, &mut fresh, key).unwrap();
        }
        assert_eq!(name, "keep");
        assert!(!fresh);
    }

    #[test]
    fn validation_refuses_empty_and_unsafe_names() {
        assert_eq!(validate(""), Err(NameError::Empty));
        assert_eq!(validate("   "), Err(NameError::Empty));
        assert_eq!(validate("..."), Err(NameError::Empty));
        assert_eq!(validate(".hidden"), Err(NameError::LeadingDot));
        assert_eq!(validate("__MACOSX"), Err(NameError::Invalid));
        assert_eq!(validate("a:b"), Err(NameError::Invalid));
        assert_eq!(
            validate(&"x".repeat(MAX_FOLDER_CHARS + 1)),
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
        let (mut name, mut fresh) = (String::new(), false);
        type_str(&mut name, &mut fresh, "sci fi");
        type_str(&mut name, &mut fresh, "t");
        assert_eq!(name, "Sci fit");
        assert_eq!(validate(&name), Ok("Sci fit".to_string()));
    }
}
