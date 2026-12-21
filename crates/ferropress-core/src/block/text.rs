//! A body's words as plain text: all of them, to find an entry by ([`BlockTree::plaintext`]),
//! and the ones that read as its start, to show of it ([`BlockTree::summary_text`]).

use super::{Block, BlockKind, BlockTree, InlineRun};

/// Which words a walk collects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Words {
    /// Every word, a picture's alt text and caption included.
    All,
    /// The words outside pictures.
    Prose,
}

impl BlockTree {
    /// Flatten the tree to its plain reading text — the projection the persisted
    /// `plaintext` field carries for `@vectorize` semantic search and the keyword index.
    /// Every editor save re-derives this so the search index tracks the edited body. Prose
    /// runs (paragraph / heading / quote / list items), code, an image's alt text and
    /// caption, and a button's label contribute; structural-only kinds (`List` and `Gallery`
    /// wrappers, `Separator`, `More`, `Embed`, `Custom`) do not (their prose, if any, rides
    /// on child blocks). Blocks are separated by newlines; a line break inside a block (a
    /// `\n` in a run, see [`InlineRun`]) stays a newline, which reads as the same
    /// whitespace.
    ///
    /// For finding an entry, not for showing one: see [`Self::summary_text`].
    pub fn plaintext(&self) -> String {
        self.words(Words::All)
    }

    /// The text an excerpt or a description of the entry is cut from: [`Self::plaintext`]
    /// without its pictures' alt texts and captions, which would run into the sentences
    /// around them. A body with no other words is described by one picture's own: the first
    /// caption, else the first alt text. Empty when it has none either.
    pub fn summary_text(&self) -> String {
        let prose = self.words(Words::Prose);
        if !prose.is_empty() {
            return prose;
        }
        let mut alt = None;
        first_caption(&self.blocks, &mut alt)
            .or(alt)
            .unwrap_or_default()
    }

    fn words(&self, which: Words) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            block.push_words(which, &mut out);
        }
        out.trim().to_owned()
    }
}

fn push_runs(runs: &[InlineRun], out: &mut String) {
    for run in runs {
        out.push_str(&run.text);
    }
    out.push('\n');
}

/// The first caption with words among the pictures in `blocks`, trimmed; `alt` gets the
/// first alt text with words before it.
fn first_caption(blocks: &[Block], alt: &mut Option<String>) -> Option<String> {
    let words = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    blocks.iter().find_map(|block| {
        if let BlockKind::Image {
            alt: own, caption, ..
        } = &block.kind
        {
            let mut text = String::new();
            push_runs(caption, &mut text);
            if let Some(caption) = words(&text) {
                return Some(caption);
            }
            if alt.is_none() {
                *alt = words(own);
            }
        }
        first_caption(&block.children, alt)
    })
}

impl Block {
    /// Append this block's words (then recurse into children) to `out`.
    fn push_words(&self, which: Words, out: &mut String) {
        match &self.kind {
            BlockKind::Paragraph { runs, .. }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs } => push_runs(runs, out),
            BlockKind::Code { source, .. } => {
                out.push_str(source);
                out.push('\n');
            }
            BlockKind::Button { label, .. } => {
                out.push_str(label);
                out.push('\n');
            }
            BlockKind::Image { alt, caption, .. } => {
                if which == Words::All {
                    if !alt.is_empty() {
                        out.push_str(alt);
                        out.push('\n');
                    }
                    if !caption.is_empty() {
                        push_runs(caption, out);
                    }
                }
            }
            // `List` / `Gallery` / `Layout` / `Cell` hold their content as children;
            // `Separator` is a rule, `More` a break, and `Spacer` empty space;
            // `Embed`/`Custom` carry no prose to index (a URL / opaque plugin payload).
            BlockKind::List { .. }
            | BlockKind::Gallery { .. }
            | BlockKind::Layout { .. }
            | BlockKind::Cell { .. }
            | BlockKind::Spacer { .. }
            | BlockKind::Separator {}
            | BlockKind::More { .. }
            | BlockKind::Embed { .. }
            | BlockKind::Custom { .. } => {}
            // A form's inputs are not reading text (a field's label is the form's, not
            // the page's), and an embed only names a form.
            BlockKind::FormField { .. }
            | BlockKind::FormSubmit { .. }
            | BlockKind::FormEmbed { .. } => {}
        }
        for child in &self.children {
            child.push_words(which, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> InlineRun {
        InlineRun {
            text: text.to_owned(),
            marks: Vec::new(),
            href: None,
            new_window: false,
            color: None,
        }
    }

    fn block(kind: BlockKind, children: Vec<Block>) -> Block {
        Block {
            uid: String::new(),
            kind,
            children,
            style: None,
        }
    }

    fn paragraph(text: &str) -> Block {
        let kind = BlockKind::Paragraph {
            runs: vec![run(text)],
            align: None,
            font_size: None,
        };
        block(kind, vec![])
    }

    fn image(alt: &str, caption: &str) -> Block {
        let caption = match caption {
            "" => Vec::new(),
            text => vec![run(text)],
        };
        let kind = BlockKind::Image {
            media: "m".to_owned(),
            alt: alt.to_owned(),
            caption,
            align: None,
            href: None,
            width: None,
            enlarge: false,
        };
        block(kind, vec![])
    }

    fn gallery(images: Vec<Block>) -> Block {
        let kind = BlockKind::Gallery {
            columns: None,
            enlarge: false,
        };
        block(kind, images)
    }

    #[test]
    fn a_summary_leaves_out_what_pictures_say_and_the_plain_text_keeps_it() {
        let tree = BlockTree::from_blocks(vec![
            paragraph("Before."),
            image("a gate", "The old gate"),
            gallery(vec![image("a wall", "")]),
            paragraph("After."),
        ]);
        assert_eq!(tree.summary_text(), "Before.\nAfter.");
        assert_eq!(
            tree.plaintext(),
            "Before.\na gate\nThe old gate\na wall\nAfter."
        );
    }

    #[test]
    fn a_body_of_pictures_is_summed_up_by_one_of_them() {
        let of = |blocks| BlockTree::from_blocks(blocks).summary_text();
        // The first caption, wherever it is, before any alt text.
        assert_eq!(
            of(vec![
                image("a gate", " "),
                gallery(vec![image("a wall", " The wall "), image("", "Later")]),
            ]),
            "The wall"
        );
        assert_eq!(
            of(vec![
                image("", ""),
                image("a gate", ""),
                image("a wall", "")
            ]),
            "a gate"
        );
        // Blank text is no prose.
        assert_eq!(of(vec![paragraph("\u{a0}"), image("a gate", "")]), "a gate");
        assert_eq!(of(vec![image("", "")]), "");
        assert_eq!(of(vec![]), "");
    }
}
