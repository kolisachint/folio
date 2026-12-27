//! The words of the word games. `words/common.txt` holds words a child may
//! know, `words/more.txt` rarer ones that are right too. Each file has a
//! line for every length from 3 to 8, the words in order and without
//! spaces. They come from SCOWL and ENABLE (see `THIRD_PARTY.md`); rude and
//! grim words were taken out.

const COMMON: &str = include_str!("words/common.txt");
const MORE: &str = include_str!("words/more.txt");

fn line(list: &'static str, n: usize) -> &'static str {
    let k = n.checked_sub(3).filter(|k| *k < 6);
    k.and_then(|k| list.lines().nth(k)).unwrap_or("")
}

/// The common words of `n` letters, in small letters and in order.
pub fn common(n: usize) -> impl Iterator<Item = &'static str> {
    words(COMMON, n)
}

/// The rarer words of `n` letters.
pub fn more(n: usize) -> impl Iterator<Item = &'static str> {
    words(MORE, n)
}

fn words(list: &'static str, n: usize) -> impl Iterator<Item = &'static str> {
    let l = line(list, n);
    (0..l.len() / n.max(1)).filter_map(move |i| l.get(i * n..(i + 1) * n))
}

fn within(list: &'static str, w: &str) -> bool {
    let n = w.len();
    let l = line(list, n).as_bytes();
    let (mut a, mut b) = (0, l.len() / n.max(1));
    while a < b {
        let mid = (a + b) / 2;
        match l[mid * n..(mid + 1) * n].cmp(w.as_bytes()) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => a = mid + 1,
            std::cmp::Ordering::Greater => b = mid,
        }
    }
    false
}

/// `w`, in small letters, is a common word.
pub fn is_common(w: &str) -> bool {
    within(COMMON, w)
}

/// `w`, in small letters, is a word.
pub fn is_word(w: &str) -> bool {
    is_common(w) || within(MORE, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_are_in_order_and_words_are_found() {
        for list in [COMMON, MORE] {
            assert_eq!(list.lines().count(), 6);
            for n in 3..=8 {
                assert_eq!(line(list, n).len() % n, 0);
                let all: Vec<&str> = words(list, n).collect();
                assert!(all.windows(2).all(|w| w[0] < w[1]));
                for w in all.iter().step_by(97) {
                    assert!(is_word(w) && w.bytes().all(|b| b.is_ascii_lowercase()));
                }
            }
        }
        for w in ["cat", "colour", "color", "mum", "elephant", "zoo"] {
            assert!(is_common(w), "{w}");
        }
        for w in ["", "a", "zzz", "elephants", "catt"] {
            assert!(!is_word(w), "{w}");
        }
    }

    #[test]
    fn rude_words_are_not_in_the_lists() {
        for w in ["ass", "damn", "hell", "sex", "kill", "drunk", "bloody"] {
            assert!(!is_word(w), "{w}");
        }
    }
}
