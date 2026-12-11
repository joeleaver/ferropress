//! Slug derivation from arbitrary text, following WordPress: [`slugify`] and the
//! reuse-by-slug rule built on it, [`reusable_term`].
//!
//! WordPress makes a slug with `sanitize_title`: `remove_accents` folds accented
//! Latin letters to their base letters (`Café` → `cafe`), and
//! `sanitize_title_with_dashes` lowercases, keeps the letters and digits of every
//! other script (`日本語` stays `日本語`), and turns the rest into dashes. This is
//! the same behavior, derived from Unicode itself rather than WordPress's table:
//! a Latin letter whose compatibility decomposition (NFKD) is ASCII letters and
//! digits plus combining marks folds to those letters, and the few Latin letters
//! that do not decompose at all (`ß`, `æ`, `ø`, `ł`, …) come from
//! [`latin_special`]'s short list.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Derive a URL-safe single-segment slug from arbitrary text, the way WordPress's
/// `sanitize_title` does. `None` when nothing survives (an all-symbol or all-emoji
/// input, say).
///
/// - Accented Latin letters fold to their base letters, and ligatures and the
///   Latin letters without a decomposition to their usual spelling: `Café` →
///   `cafe`, `Ünïcödé` → `unicode`, `ß` → `ss`, `Æ` → `ae`, `ø` → `o`, `Ł` → `l`,
///   `ﬁ` → `fi`.
/// - Letters and digits of every other script are kept, lowercased, with the
///   combining marks that belong to them (`日本語`, `привет`, `ελληνικά`, `हिन्दी`).
/// - Invisible format characters (zero-width joiners and spaces, soft hyphens,
///   direction marks, the byte-order mark) are dropped without splitting a word,
///   as WordPress drops them.
/// - Everything else (spaces, punctuation, symbols, emoji) is a separator: each
///   run becomes a single `-`, and leading and trailing ones are trimmed.
///
/// Two deliberate differences from WordPress: `ß` is `ss` (WordPress's German
/// locales; its default locale writes `s`), and an apostrophe separates like any
/// other punctuation (`Ada's` → `ada-s`) rather than vanishing, as Ferropress's
/// slugs always have. The output is stable: `slugify(slugify(x)) == slugify(x)`.
///
/// The LOCKSTEP function every "does this text match an existing slug?" decision
/// must share: `ferropress-http`'s admin surfaces (media filenames, menu names,
/// term names — including the inline tag-creation reuse-by-slug decision,
/// `posts/terms.rs`'s `apply_terms`, through [`reusable_term`]; post and page slugs
/// derived from a title, `content_ops::resolve_slug`), the WordPress importer, and
/// the wasm admin-SPA client (the editor's slug that follows the title while
/// untouched, which must equal what the server would derive; and matching a typed
/// tag name against the loaded vocabulary BEFORE save, so the "will be created"
/// chip is never a lie the server's own slug match then contradicts). Never
/// re-implement this — import it.
pub fn slugify(text: &str) -> Option<String> {
    /// What the last character written (or skipped as a separator) was, which
    /// decides whether a following combining mark is kept.
    #[derive(PartialEq)]
    enum Last {
        /// Nothing yet, or a separator.
        Separator,
        /// ASCII written (a Latin letter folded, or an ASCII letter or digit).
        Latin,
        /// A letter or digit of another script, kept as it is.
        Other,
    }

    let mut slug = String::new();
    let mut pending_dash = false;
    let mut last = Last::Separator;
    // Composed first (as `remove_accents` does), so `e` + U+0301 is the one
    // letter `é` and folds like it.
    for ch in text.nfc() {
        if is_invisible_format(ch) {
            continue;
        }
        if is_combining_mark(ch) {
            // A mark belongs to the letter before it: kept on another script's
            // letter (Devanagari vowel signs, Japanese voicing marks), dropped
            // with a folded Latin letter's accents, and never a separator.
            if last == Last::Other {
                slug.push(ch);
            }
            continue;
        }
        let folded = if ch.is_ascii_alphanumeric() {
            Some(ch.to_ascii_lowercase().to_string())
        } else if ch.is_alphanumeric() {
            fold_latin(ch)
        } else {
            // A separator: not a letter or digit (`latin_special` holds letters only).
            None
        };
        let kept_other = folded.is_none() && ch.is_alphanumeric();
        if folded.is_none() && !kept_other {
            if !slug.is_empty() {
                pending_dash = true;
            }
            last = Last::Separator;
            continue;
        }
        if pending_dash {
            slug.push('-');
            pending_dash = false;
        }
        match folded {
            Some(ascii) => {
                slug.push_str(&ascii);
                last = Last::Latin;
            }
            None => {
                // Lowercased below, as a whole string.
                slug.push(ch);
                last = Last::Other;
            }
        }
    }
    if slug.is_empty() {
        return None;
    }
    // The kept letters are lowercased as one string, not one by one, so a final
    // sigma is `ς` (`ΟΔΟΣ` → `οδος`, as `Οδος` gives). Lowercasing can leave a
    // letter + mark pair that has a composed form (`Ϊ́` → `ϊ` + U+0301 → `ΐ`);
    // recompose so the slug is in the form its own second `slugify` would give.
    Some(slug.to_lowercase().nfc().collect())
}

/// Which existing term a new tag called `name`, slugged `slug`, reuses, among
/// `candidates` given as `(id, stored slug, name)`: the term whose stored slug IS
/// `slug`; else the one (lowest id first, so the answer never depends on iteration
/// order) whose name is `name` ([`same_term_name`]). `None` → create a new term.
///
/// The name half is what keeps a new tag from duplicating an older term of the same
/// name whose slug was made differently: one an author gave a slug of their own, and
/// every term slugged before [`slugify`] folded accents, when `Café` became `caf` (a
/// new `Café`, slug `cafe`, reuses it rather than minting a second `Café`).
/// WordPress's `wp_insert_term` matches names the same way. Names that merely slugify
/// alike are different tags (`C++` and `C#` both slugify to `c`).
///
/// LOCKSTEP like [`slugify`]: the server's inline tag creation decides reuse with
/// this (`posts/terms.rs`), and the admin SPA predicts that decision with it, so its
/// "will be created" chip agrees with what the save then does.
pub fn reusable_term<'a, K: Ord + Copy>(
    name: &str,
    slug: &str,
    candidates: impl IntoIterator<Item = (K, &'a str, &'a str)>,
) -> Option<K> {
    let mut by_name: Option<K> = None;
    for (id, stored_slug, candidate_name) in candidates {
        if stored_slug == slug {
            return Some(id);
        }
        if same_term_name(candidate_name, name) && by_name.is_none_or(|b| id < b) {
            by_name = Some(id);
        }
    }
    by_name
}

/// Whether two term names are the same name, as WordPress compares them
/// (`strtolower($a) === strtolower($b)`): equal once trimmed, lowercased and
/// composed (NFC, so a decomposed `é` is the composed one). Accents and punctuation
/// count: `Café` is not `Cafe`, and `C++` is not `C#`.
pub fn same_term_name(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> String { s.trim().to_lowercase().nfc().collect() };
    norm(a) == norm(b)
}

/// A term name or slug as the tag-suggestion search compares it: trimmed, composed
/// (NFC) and lowercased, with every Latin letter folded to its ASCII spelling as
/// [`slugify`] folds it (`Café` → `cafe`). Everything else is kept as it is:
/// punctuation, spaces and the letters of other scripts. So `cafe` finds `Café`,
/// but `C#` does not find `C++`, as a slug-form comparison would (both slugify to
/// `c`). WordPress's tag suggestions (`name LIKE '%…%'`) compare the same way under
/// MySQL's accent- and case-insensitive collation.
pub fn term_search_key(s: &str) -> String {
    let mut out = String::new();
    for ch in s.trim().nfc() {
        match fold_latin(ch) {
            Some(folded) => out.push_str(&folded),
            None => out.extend(ch.to_lowercase()),
        }
    }
    out
}

/// A Latin letter's ASCII spelling: its lowercase form's compatibility
/// decomposition with the combining marks dropped, each remaining character an ASCII
/// letter or digit or one of [`latin_special`]'s letters (so `ǽ`, `æ` with an acute,
/// is `ae`). `None` when any is not — the letter is another script's, kept as it is.
/// Lowercasing first is what makes the result stable: an uppercase letter folds
/// exactly as the lowercase one a second `slugify` would see.
fn fold_latin(ch: char) -> Option<String> {
    let mut out = String::new();
    for lower in ch.to_lowercase() {
        if let Some(s) = latin_special(lower) {
            out.push_str(s);
            continue;
        }
        for d in lower.nfkd().filter(|d| !is_combining_mark(*d)) {
            if d.is_ascii_alphanumeric() {
                out.push(d.to_ascii_lowercase());
            } else {
                out.push_str(latin_special(d)?);
            }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// The lowercase Latin letters Unicode gives no decomposition to ASCII, with the
/// spelling WordPress's `remove_accents` gives them, except `ß` as `ss` (see
/// [`slugify`]). Their uppercase forms reach here lowercased (`ẞ` → `ß`, `Ǝ` → `ǝ`).
fn latin_special(ch: char) -> Option<&'static str> {
    Some(match ch {
        'æ' => "ae",
        'œ' => "oe",
        'ø' => "o",
        'ð' | 'đ' => "d",
        'þ' => "th",
        'ß' => "ss",
        'ł' => "l",
        'ħ' => "h",
        'ı' => "i",
        'ĸ' => "k",
        // `ŀ` decomposes to `l` + a middle dot, which is not a mark.
        'ŀ' => "l",
        // `ŉ` decomposes to a modifier apostrophe + `n`.
        'ŉ' => "n",
        'ŋ' => "n",
        'ŧ' => "t",
        // Schwa (`Ə` lowercases to `ə`) and turned e (`Ǝ` to `ǝ`).
        'ə' | 'ǝ' => "e",
        _ => return None,
    })
}

/// The invisible format characters WordPress's `sanitize_title_with_dashes` strips
/// rather than turning into a dash, so a word written with them stays one word
/// (Persian and Indic text use the zero-width (non-)joiner inside words): the soft
/// hyphen, the zero-width space, (non-)joiner and word joiner, the direction marks,
/// embeddings, overrides and isolates, the invisible operators, the byte-order mark
/// and the object replacement character.
fn is_invisible_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFFC}'
    )
}

#[cfg(test)]
#[path = "slug_tests.rs"]
mod tests;
