//! One file's diff as the screens draw it: numbered lines on both sides, the
//! added and removed ones tinted, hunk headers between (the mockup's `.dl`
//! rows), or a line saying what a non-text file was and became.

use rinch::prelude::*;

use super::patch::{self, LineKind};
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
    {
        let hex = sha.rsplit(':').next().unwrap_or(sha);
        if hex.len() > 10 {
            text.push_str(&format!(
                " \u{00B7} sha256:{}\u{2026}{}",
                &hex[..6],
                &hex[hex.len() - 4..]
            ));
        }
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
        let text = binary
            .as_ref()
            .map(|b| binary_text(b, &from, &to))
            .unwrap_or_else(|| "No changes to show.".to_owned());
        rsx! { div { class: "diff__binary", {text} } }
    }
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
