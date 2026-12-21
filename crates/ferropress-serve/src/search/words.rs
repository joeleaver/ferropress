//! How text is cut into the words the keyword index keys on (`docs/design/keyword-search.md`).
//!
//! The same function cuts an entry's title and text when it is indexed and a visitor's query
//! when it is searched, so the two always agree:
//!
//! - Unicode NFKD, combining marks dropped, then lowercased: `Café`, `CAFÉ` and `cafe` are one
//!   word, and so are the full-width and ligature forms NFKD unfolds.
//! - A word is a run of letters and digits. An apostrophe between two of them is dropped, so
//!   `don't` is `dont`, as a visitor typing either form would mean.
//! - Each Han, Hiragana or Katakana character is a word of its own: those scripts don't put
//!   spaces between words, so a run would be a whole sentence no query could match.
//! - A word longer than [`MAX_WORD_CHARS`] characters is cut to that length.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The longest word kept, in characters. A longer run (a URL, a hash, a base64 blob pasted
/// into a post) is cut to this, so one entry can't put an unbounded key in the index.
pub(crate) const MAX_WORD_CHARS: usize = 40;

/// The words of `text`, in order, repeats included.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = 0usize;
    let flush = |word: &mut String, chars: &mut usize, out: &mut Vec<String>| {
        if !word.is_empty() {
            out.push(std::mem::take(word));
        }
        *chars = 0;
    };
    for c in text.nfkd().filter(|c| !is_combining_mark(*c)) {
        // An apostrophe neither ends a word nor joins it: the next letter or digit continues
        // the word it follows (`don't` is `dont`), anything else ends it.
        if is_apostrophe(c) {
            continue;
        }
        if !c.is_alphanumeric() {
            flush(&mut word, &mut chars, &mut out);
            continue;
        }
        if is_unspaced_script(c) {
            flush(&mut word, &mut chars, &mut out);
            out.push(c.to_lowercase().collect());
            continue;
        }
        if chars < MAX_WORD_CHARS {
            word.extend(c.to_lowercase());
            chars += 1;
        }
    }
    flush(&mut word, &mut chars, &mut out);
    out
}

/// A straight or typographic apostrophe.
fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{02BC}')
}

/// Whether `c` is in a script written without spaces between words: CJK ideographs and the
/// Japanese kana.
fn is_unspaced_script(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x309F      // Hiragana
        | 0x30A0..=0x30FF    // Katakana
        | 0x3400..=0x4DBF    // CJK Extension A
        | 0x4E00..=0x9FFF    // CJK Unified Ideographs
        | 0xF900..=0xFAFF    // CJK Compatibility Ideographs
        | 0x20000..=0x2FFFF  // CJK Extensions B on
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_and_diacritics() {
        assert_eq!(words("Café CAFÉ cafe"), ["cafe", "cafe", "cafe"]);
        assert_eq!(words("Ångström Straße"), ["angstrom", "straße"]);
    }

    #[test]
    fn splits_on_anything_but_letters_and_digits() {
        assert_eq!(
            words("Hello, world! 2024-03 (rust)"),
            ["hello", "world", "2024", "03", "rust"]
        );
        assert!(words("  — … !! ").is_empty());
        assert!(words("").is_empty());
    }

    #[test]
    fn an_apostrophe_inside_a_word_joins_it() {
        assert_eq!(words("don't Joe’s"), ["dont", "joes"]);
        // Not inside a word: a quote mark, a trailing possessive.
        assert_eq!(words("'quoted' dogs'"), ["quoted", "dogs"]);
    }

    #[test]
    fn unspaced_scripts_index_each_character() {
        assert_eq!(words("東京タワー"), ["東", "京", "タ", "ワ", "ー"]);
        assert_eq!(words("in 東京 now"), ["in", "東", "京", "now"]);
    }

    #[test]
    fn a_long_run_is_cut() {
        let long = "a".repeat(100);
        assert_eq!(words(&long), ["a".repeat(MAX_WORD_CHARS)]);
    }

    #[test]
    fn compatibility_forms_unfold() {
        // Full-width letters and the `ﬁ` ligature.
        assert_eq!(words("ＦＵＬＬ ﬁle"), ["full", "file"]);
    }
}
