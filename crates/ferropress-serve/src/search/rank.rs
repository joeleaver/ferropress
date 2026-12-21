//! Matching and ranking a query against the [`KeywordIndex`]
//! (`docs/design/keyword-search.md`, "Matching and ranking").
//!
//! Every query word must match, in the title or the text. A word of [`MIN_PREFIX_CHARS`] or
//! more characters also matches the indexed words it begins, at most [`MAX_EXPANSIONS`] of
//! them, scoring [`PREFIX_WEIGHT`] of an exact match. Entries matching more query words in
//! their title come first; then the score (rarity × title bonus plus a BM25 text term);
//! then the newest; then the key, so the order never depends on hash order.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Bound;

use super::index::{EntryKey, EntryShown, KeywordIndex, Uses};
use super::words::words;

/// The longest query kept, in characters; the rest is ignored.
pub const MAX_QUERY_CHARS: usize = 200;
/// The most distinct query words that count; the rest are ignored.
pub const MAX_QUERY_WORDS: usize = 8;
/// The most results ranked and kept for one query.
pub const MAX_RESULTS: usize = 100;
/// The shortest query word that also matches the words it begins.
pub(crate) const MIN_PREFIX_CHARS: usize = 3;
/// The most indexed words one query word's prefix expands to, besides itself.
pub(crate) const MAX_EXPANSIONS: usize = 64;
/// What a prefix match scores, relative to the exact word.
const PREFIX_WEIGHT: f64 = 0.7;
/// What a word in the title adds, in units of one text use at the average length.
const TITLE_WEIGHT: f64 = 3.0;
/// BM25's term-frequency saturation and length normalization.
const K1: f64 = 1.2;
const B: f64 = 0.75;

/// A visitor's query, as it is matched: cut to [`MAX_QUERY_CHARS`], trimmed, and its
/// distinct words, at most [`MAX_QUERY_WORDS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// The text as kept (what the results page shows back).
    pub text: String,
    pub words: Vec<String>,
}

impl Query {
    /// Parse `raw`.
    pub fn parse(raw: &str) -> Self {
        let cut: String = raw.chars().take(MAX_QUERY_CHARS).collect();
        let text = cut.trim().to_owned();
        let mut kept: Vec<String> = Vec::new();
        for word in words(&text) {
            if kept.len() == MAX_QUERY_WORDS {
                break;
            }
            if !kept.contains(&word) {
                kept.push(word);
            }
        }
        Query { text, words: kept }
    }
}

/// One result.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub key: EntryKey,
    pub shown: EntryShown,
}

impl Hit {
    /// Where a visitor finds the entry, unencoded: `/` for the page shown as the front page
    /// (`front_page_id`, the live setting), which is served there, else its own path. Every
    /// surface that links a result (the results page, `/api/search`, MCP) uses this.
    pub fn public_path(&self, front_page_id: Option<u64>) -> &str {
        if self.key.kind == super::index::EntryKind::Page && front_page_id == Some(self.key.id) {
            "/"
        } else {
            &self.shown.path
        }
    }
}

/// A query's answer: how many entries match, and the best [`MAX_RESULTS`] of them in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ranked {
    pub total: usize,
    pub hits: Vec<Hit>,
}

/// How one entry matched one query word.
#[derive(Clone, Copy)]
struct WordMatch {
    in_title: bool,
    score: f64,
}

/// One candidate's standing.
struct Standing {
    key: EntryKey,
    title_words: usize,
    score: f64,
    published_at: Option<i64>,
}

impl KeywordIndex {
    /// Rank `query` (see the module docs). A query with no words matches nothing.
    pub fn rank(&self, query: &Query) -> Ranked {
        if query.words.is_empty() || self.entries.is_empty() {
            return Ranked::default();
        }
        let average = (self.total_text_words as f64 / self.entries.len() as f64).max(1.0);
        let count = self.entries.len() as f64;

        // Each word's matches, rarest first, so the intersection shrinks fastest.
        let mut per_word: Vec<HashMap<EntryKey, WordMatch>> = query
            .words
            .iter()
            .map(|word| self.matches(word, average, count))
            .collect();
        per_word.sort_by_key(HashMap::len);
        let Some((first, rest)) = per_word.split_first() else {
            return Ranked::default();
        };

        let mut standings: Vec<Standing> = first
            .iter()
            .filter_map(|(key, m)| {
                let mut title_words = usize::from(m.in_title);
                let mut score = m.score;
                for other in rest {
                    let m = other.get(key)?;
                    title_words += usize::from(m.in_title);
                    score += m.score;
                }
                Some(Standing {
                    key: *key,
                    title_words,
                    score,
                    published_at: self.entries.get(key)?.shown.published_at,
                })
            })
            .collect();
        let total = standings.len();
        if standings.len() > MAX_RESULTS {
            standings.select_nth_unstable_by(MAX_RESULTS - 1, order);
            standings.truncate(MAX_RESULTS);
        }
        standings.sort_unstable_by(order);
        let hits = standings
            .into_iter()
            .filter_map(|s| {
                Some(Hit {
                    key: s.key,
                    shown: self.entries.get(&s.key)?.shown.clone(),
                })
            })
            .collect();
        Ranked { total, hits }
    }

    /// Every entry `word` matches, exactly or (long enough) as a prefix, with how well.
    fn matches(&self, word: &str, average: f64, count: f64) -> HashMap<EntryKey, WordMatch> {
        let mut lists: Vec<(&HashMap<EntryKey, Uses>, f64)> = Vec::new();
        if let Some(list) = self.words.get(word) {
            lists.push((list, 1.0));
        }
        if word.chars().count() >= MIN_PREFIX_CHARS {
            let expansions = self
                .words
                .range::<str, _>((Bound::Excluded(word), Bound::Unbounded))
                .take_while(|(w, _)| w.starts_with(word))
                .take(MAX_EXPANSIONS);
            lists.extend(expansions.map(|(_, list)| (list, PREFIX_WEIGHT)));
        }

        // Which entries match at all decides the word's rarity.
        let mut found: HashMap<EntryKey, (Uses, f64)> = HashMap::new();
        for (list, weight) in &lists {
            for (key, uses) in *list {
                let best = found.entry(*key).or_insert((*uses, *weight));
                if best_of(*uses, *weight, average, self.text_len(key))
                    > best_of(best.0, best.1, average, self.text_len(key))
                {
                    *best = (*uses, *weight);
                }
            }
        }
        let df = found.len() as f64;
        let idf = (1.0 + (count - df + 0.5) / (df + 0.5)).ln();
        found
            .into_iter()
            .map(|(key, (uses, weight))| {
                let len = self.text_len(&key);
                (
                    key,
                    WordMatch {
                        in_title: uses.title > 0,
                        score: idf * best_of(uses, weight, average, len),
                    },
                )
            })
            .collect()
    }

    /// The text length of `key`, in words.
    fn text_len(&self, key: &EntryKey) -> f64 {
        self.entries
            .get(key)
            .map_or(0.0, |entry| f64::from(entry.text_words))
    }
}

/// One word's score in one entry before its rarity: the title bonus plus BM25's text term,
/// times `weight` (exact or prefix).
fn best_of(uses: Uses, weight: f64, average: f64, len: f64) -> f64 {
    let tf = f64::from(uses.text);
    let text = if tf > 0.0 {
        tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * len / average))
    } else {
        0.0
    };
    let title = if uses.title > 0 { TITLE_WEIGHT } else { 0.0 };
    weight * (title + text)
}

/// The result order: more title words, then a higher score, then newer, then the key.
fn order(a: &Standing, b: &Standing) -> Ordering {
    b.title_words
        .cmp(&a.title_words)
        .then_with(|| b.score.total_cmp(&a.score))
        .then_with(|| b.published_at.cmp(&a.published_at))
        .then_with(|| a.key.cmp(&b.key))
}
