//! One file's diff as the screens draw it: numbered lines on both sides, the
//! added and removed ones tinted, hunk headers between (the mockup's `.dl`
//! rows), or a line saying what a non-text file was and became. Unified
//! ([`diff_body`]) or side by side ([`side_by_side_body`], the mockup's `.sl`
//! rows, laid out by [`super::side_by_side`]).

use rinch::prelude::*;

use super::patch::{self, LineKind};
use super::side_by_side::{self as sbs, Cell, Row};
use crate::api::themes::BinaryDiff;

/// A size as the screens write it: bytes, then KB and MB with one decimal.
pub(crate) fn size_text(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// A binary file's change in a file list's delta column: "binary, 184.0 KB →
/// 96.0 KB", "binary, new 96.0 KB", "binary, was 184.0 KB".
pub(crate) fn binary_sizes(binary: Option<&BinaryDiff>) -> String {
    match binary.map(|b| (b.old_size, b.new_size)) {
        Some((Some(old), Some(new))) => {
            format!("binary, {} \u{2192} {}", size_text(old), size_text(new))
        }
        Some((None, Some(new))) => format!("binary, new {}", size_text(new)),
        Some((Some(old), None)) => format!("binary, was {}", size_text(old)),
        Some((None, None)) | None => "binary".to_owned(),
    }
}

/// A hash as the screens write it: "sha256:3f9a0c…e41b" (`None` for one too
/// short to shorten).
pub(crate) fn short_sha(sha: &str) -> Option<String> {
    let hex = sha.rsplit(':').next().unwrap_or(sha);
    (hex.len() > 10 && hex.is_ascii())
        .then(|| format!("sha256:{}\u{2026}{}", &hex[..6], &hex[hex.len() - 4..]))
}

/// What a non-text file's diff says: "absent at r32 → 148.2 KB at r36".
pub(crate) fn binary_text(binary: &BinaryDiff, from: &str, to: &str) -> String {
    let side = |size: Option<u64>, at: &str| match size {
        Some(n) => format!("{} at {at}", size_text(n)),
        None => format!("absent at {at}"),
    };
    let mut text = format!(
        "{} \u{2192} {}",
        side(binary.old_size, from),
        side(binary.new_size, to)
    );
    if let Some(sha) = binary
        .new_sha256
        .as_deref()
        .or(binary.old_sha256.as_deref())
        .and_then(short_sha)
    {
        text.push_str(&format!(" \u{00B7} {sha}"));
    }
    text
}

/// A diff's body: the patch's lines, or the binary note. `from` and `to` name
/// the two sides for the note ("live", "r32").
#[component]
pub(crate) fn diff_body(
    patch_text: Option<String>,
    binary: Option<BinaryDiff>,
    from: String,
    to: String,
) -> NodeHandle {
    if let Some(p) = patch_text {
        let lines: Vec<NodeHandle> = patch::parse(&p)
            .into_iter()
            .map(|line| {
                let num = |n: Option<usize>| n.map(|n| n.to_string()).unwrap_or_default();
                match line.kind {
                    LineKind::Hunk => {
                        rsx! { div { class: "dl dl--hunk", span { {line.text.clone()} } } }
                    }
                    kind => {
                        let (class, marker) = match kind {
                            LineKind::Add => ("dl dl--add", "+"),
                            LineKind::Del => ("dl dl--del", "\u{2212}"),
                            _ => ("dl", ""),
                        };
                        rsx! {
                            div { class: class,
                                b { {num(line.old)} }
                                b { {num(line.new)} }
                                i { {marker} }
                                span { {line.text.clone()} }
                            }
                        }
                    }
                }
            })
            .collect();
        rsx! { div { class: "diff__body", {lines} } }
    } else {
        binary_note(__scope, binary, from, to)
    }
}

/// What a diff without a patch shows: the non-text file's two sides, or that
/// nothing changed.
#[component]
fn binary_note(binary: Option<BinaryDiff>, from: String, to: String) -> NodeHandle {
    let text = binary
        .as_ref()
        .map(|b| binary_text(b, &from, &to))
        .unwrap_or_else(|| "No changes to show.".to_owned());
    rsx! { div { class: "diff__binary", {text} } }
}

/// A side-by-side cell's class and number, and its text.
fn cell_parts(cell: Cell) -> (&'static str, String, String) {
    match cell {
        Cell::Same(n, text) => ("", n.to_string(), text),
        Cell::Del(n, text) => ("is-del", n.to_string(), text),
        Cell::Add(n, text) => ("is-add", n.to_string(), text),
        Cell::Gap => ("is-gap", String::new(), String::new()),
    }
}

/// [`diff_body`] side by side: the old file left, the new one right, each
/// change's removed lines beside the added lines that replaced them.
#[component]
pub(crate) fn side_by_side_body(
    patch_text: Option<String>,
    binary: Option<BinaryDiff>,
    from: String,
    to: String,
) -> NodeHandle {
    let Some(p) = patch_text else {
        return binary_note(__scope, binary, from, to);
    };
    let rows: Vec<NodeHandle> = sbs::pair(&patch::parse(&p))
        .into_iter()
        .map(|row| match row {
            Row::Hunk(text) => rsx! { div { class: "sl sl--hunk", span { {text} } } },
            Row::Pair(left, right) => {
                let (lc, ln, lt) = cell_parts(left);
                let (rc, rn, rt) = cell_parts(right);
                rsx! {
                    div { class: "sl",
                        b { class: lc, {ln} }
                        span { class: lc, {lt} }
                        b { class: rc, {rn} }
                        span { class: rc, {rt} }
                    }
                }
            }
        })
        .collect();
    rsx! { div { class: "diff__body", {rows} } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binary_change_in_a_file_list_reads_as_its_sizes() {
        let sizes = |old, new| BinaryDiff {
            old_size: old,
            new_size: new,
            ..BinaryDiff::default()
        };
        assert_eq!(
            binary_sizes(Some(&sizes(Some(188_416), Some(98_304)))),
            "binary, 184.0 KB \u{2192} 96.0 KB"
        );
        assert_eq!(
            binary_sizes(Some(&sizes(None, Some(10)))),
            "binary, new 10 B"
        );
        assert_eq!(
            binary_sizes(Some(&sizes(Some(10), None))),
            "binary, was 10 B"
        );
        assert_eq!(binary_sizes(None), "binary");
    }

    #[test]
    fn sizes_and_binary_notes_read_as_the_mockup_writes_them() {
        assert_eq!(size_text(900), "900 B");
        assert_eq!(size_text(151_757), "148.2 KB");
        assert_eq!(size_text(3 * 1_048_576), "3.0 MB");
        let added = BinaryDiff {
            old_size: None,
            new_size: Some(151_757),
            new_sha256: Some("sha256:3f9a0c11112222e41b".into()),
            ..BinaryDiff::default()
        };
        assert_eq!(
            binary_text(&added, "r32", "r36"),
            "absent at r32 \u{2192} 148.2 KB at r36 \u{00B7} sha256:3f9a0c\u{2026}e41b"
        );
    }
}
