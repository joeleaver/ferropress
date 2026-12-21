//! Edits the admin's figure cards make to the blocks a [`Figures`](crate::Figures)
//! store holds: a new image from a picked media URL, and a caption edited as plain
//! text that keeps the formatting of the text it didn't touch.
//!
//! A caption is inline runs (bold, links, line breaks as `\n`), but the card edits
//! it in a plain textarea. [`recaption`] maps the textarea's new text back onto the
//! runs: the unchanged start and end keep their runs exactly, and the typed text
//! takes the marks and link of the text just before it (as typing in the editor
//! does), so fixing a typo in a caption with a link in it keeps the link.

use ferropress_core::block::{Block, BlockKind, InlineRun};

use crate::from_doc::new_block;

/// A new `Image` block for the media at `url` (a `/media/…` URL, as the media
/// picker gives it), with `alt`, and nothing else set. `None` when `url` doesn't
/// name uploaded media.
pub fn image_from_media_url(url: &str, alt: &str) -> Option<Block> {
    let media = ferropress_core::media_token_from_url(url)?;
    Some(new_block(BlockKind::image(media, alt), Vec::new()))
}

/// A new `Gallery` block holding `images`, `columns` unset (the theme's choice).
pub fn gallery_of(images: Vec<Block>) -> Block {
    new_block(
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        images,
    )
}

/// The caption as the card's textarea shows it: its runs' text, line breaks as
/// newlines.
pub fn caption_text(runs: &[InlineRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

/// `runs` with their text changed to `text` (see the module docs): the common
/// start and end keep their runs; what changed between them takes the marks and
/// link of the character before it (or, at the very start, of the first run).
/// Empty runs are dropped and neighbours with the same marks and link are joined.
pub fn recaption(runs: &[InlineRun], text: &str) -> Vec<InlineRun> {
    let old = caption_text(runs);
    let prefix = common_prefix(&old, text);
    // The suffix may not reach back into the prefix, in either string.
    let suffix = common_suffix(&old[prefix..], &text[prefix..]);
    let inserted = &text[prefix..text.len() - suffix];

    let mut out = Vec::new();
    out.extend(slice(runs, 0, prefix));
    if !inserted.is_empty() {
        let style = style_at(runs, prefix);
        out.push(InlineRun {
            text: inserted.to_owned(),
            marks: style.map(|r| r.marks.clone()).unwrap_or_default(),
            href: style.and_then(|r| r.href.clone()),
            new_window: style.is_some_and(|r| r.new_window),
            color: style.and_then(|r| r.color.clone()),
        });
    }
    out.extend(slice(runs, old.len() - suffix, old.len()));
    join(out)
}

/// Byte length of the longest common start of `a` and `b`, on a char boundary.
fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or_else(|| a.len().min(b.len()), |((i, _), _)| i)
}

/// Byte length of the longest common end of `a` and `b`, on a char boundary.
fn common_suffix(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum()
}

/// The run whose style text typed at byte `at` takes: the one holding the
/// character before it, or the first run at the very start.
fn style_at(runs: &[InlineRun], at: usize) -> Option<&InlineRun> {
    let mut start = 0;
    for run in runs {
        let end = start + run.text.len();
        if at > start && at <= end {
            return Some(run);
        }
        start = end;
    }
    runs.iter().find(|r| !r.text.is_empty())
}

/// The runs' text between bytes `from` and `to` (both on char boundaries), each
/// piece keeping its run's marks and link.
fn slice(runs: &[InlineRun], from: usize, to: usize) -> Vec<InlineRun> {
    let mut out = Vec::new();
    let mut start = 0;
    for run in runs {
        let end = start + run.text.len();
        let (a, b) = (from.max(start), to.min(end));
        if a < b {
            out.push(InlineRun {
                text: run.text[a - start..b - start].to_owned(),
                marks: run.marks.clone(),
                href: run.href.clone(),
                new_window: run.new_window,
                color: run.color.clone(),
            });
        }
        start = end;
    }
    out
}

/// Drop empty runs and join neighbours with the same marks, link and colour.
fn join(runs: Vec<InlineRun>) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::new();
    for run in runs.into_iter().filter(|r| !r.text.is_empty()) {
        match out.last_mut() {
            Some(last)
                if last.marks == run.marks
                    && last.href == run.href
                    && last.new_window == run.new_window
                    && last.color == run.color =>
            {
                last.text.push_str(&run.text);
            }
            _ => out.push(run),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
        InlineRun {
            text: text.to_owned(),
            marks: marks.iter().map(|m| (*m).to_owned()).collect(),
            href: href.map(str::to_owned),
            new_window: false,
            color: None,
        }
    }

    /// The caption's link, which opens a new window.
    fn ann(text: &str) -> InlineRun {
        InlineRun {
            new_window: true,
            ..run(text, &["bold"], Some("https://example.com/ann"))
        }
    }

    fn caption() -> Vec<InlineRun> {
        vec![
            run("Photo by ", &[], None),
            ann("Ann"),
            run(", 2026", &[], None),
        ]
    }

    #[test]
    fn unchanged_text_keeps_every_run() {
        let runs = caption();
        assert_eq!(recaption(&runs, &caption_text(&runs)), runs);
    }

    #[test]
    fn a_typo_fixed_outside_the_link_keeps_the_link() {
        let got = recaption(&caption(), "Photo by Ann, 2025");
        assert_eq!(
            got,
            vec![
                run("Photo by ", &[], None),
                ann("Ann"),
                run(", 2025", &[], None),
            ]
        );
    }

    #[test]
    fn text_typed_at_the_end_of_a_link_continues_it() {
        let got = recaption(&caption(), "Photo by Anna, 2026");
        assert_eq!(got[1], ann("Anna"));
    }

    #[test]
    fn text_typed_at_the_start_takes_the_first_runs_style() {
        let runs = vec![run("bold", &["bold"], None)];
        assert_eq!(
            recaption(&runs, "very bold"),
            vec![run("very bold", &["bold"], None)]
        );
    }

    #[test]
    fn deleting_a_whole_run_drops_it_and_joins_the_rest() {
        let got = recaption(&caption(), "Photo by , 2026");
        assert_eq!(got, vec![run("Photo by , 2026", &[], None)]);
    }

    #[test]
    fn links_that_differ_only_in_their_window_stay_apart() {
        let same = InlineRun {
            new_window: false,
            ..ann(" Lee")
        };
        let runs = vec![ann("Ann"), same.clone()];
        assert_eq!(recaption(&runs, "Anna Lee"), vec![ann("Anna"), same]);
    }

    #[test]
    fn a_newline_is_a_line_break_and_multibyte_text_is_safe() {
        let runs = vec![run("café ☕", &[], None)];
        let got = recaption(&runs, "café\n☕ ☕");
        assert_eq!(caption_text(&got), "café\n☕ ☕");
        assert_eq!(recaption(&[], "new"), vec![run("new", &[], None)]);
        assert!(recaption(&runs, "").is_empty());
    }

    #[test]
    fn a_repeated_character_does_not_overlap_prefix_and_suffix() {
        let runs = vec![run("aa", &[], None)];
        assert_eq!(caption_text(&recaption(&runs, "aaa")), "aaa");
        assert_eq!(caption_text(&recaption(&runs, "a")), "a");
    }

    #[test]
    fn a_picked_media_url_is_an_image_and_another_url_is_not() {
        let block = image_from_media_url("/media/0a1b-2c3d", "a cat").unwrap();
        let BlockKind::Image { media, alt, .. } = &block.kind else {
            panic!("{block:?}");
        };
        assert_eq!((media.as_str(), alt.as_str()), ("0a1b-2c3d", "a cat"));
        assert!(image_from_media_url("https://elsewhere.test/cat.png", "").is_none());
        let gallery = gallery_of(vec![block]);
        assert_eq!(gallery.children.len(), 1);
    }
}
