//! Shared helpers: block builders, the round-trip normalization, and a tiny
//! deterministic generator of lossless trees.

#![allow(dead_code)] // Each test binary uses a different subset.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_markdown::{markdown_to_tree, tree_to_markdown};

pub const UUID: &str = "0b9c1f7e-3d2a-4c8b-9e6f-1a2b3c4d5e6f";

pub fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
    }
}

pub fn text(t: &str) -> InlineRun {
    marked(t, &[])
}

pub fn marked(t: &str, marks: &[&str]) -> InlineRun {
    InlineRun {
        text: t.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: None,
    }
}

pub fn link(t: &str, marks: &[&str], href: &str) -> InlineRun {
    InlineRun {
        href: Some(href.to_owned()),
        ..marked(t, marks)
    }
}

pub fn para(runs: Vec<InlineRun>) -> Block {
    block(BlockKind::Paragraph { runs }, vec![])
}

pub fn p(t: &str) -> Block {
    para(vec![text(t)])
}

pub fn heading(level: u8, runs: Vec<InlineRun>) -> Block {
    block(BlockKind::Heading { level, runs }, vec![])
}

pub fn quote(runs: Vec<InlineRun>) -> Block {
    block(BlockKind::Quote { runs }, vec![])
}

pub fn list(ordered: bool, children: Vec<Block>) -> Block {
    block(BlockKind::List { ordered }, children)
}

pub fn code(language: Option<&str>, source: &str) -> Block {
    block(
        BlockKind::Code {
            language: language.map(str::to_owned),
            source: source.to_owned(),
        },
        vec![],
    )
}

pub fn image(media: &str, alt: &str) -> Block {
    block(
        BlockKind::Image {
            media: media.to_owned(),
            alt: alt.to_owned(),
        },
        vec![],
    )
}

pub fn tree(blocks: Vec<Block>) -> BlockTree {
    BlockTree::from_blocks(blocks)
}

/// Parse, panicking with the error, and blank the uids.
pub fn parse(md: &str) -> BlockTree {
    let mut tree = markdown_to_tree(md).unwrap_or_else(|e| panic!("{md:?} failed: {e}"));
    tree.blocks.iter_mut().for_each(blank_uids);
    tree
}

fn blank_uids(block: &mut Block) {
    block.uid.clear();
    block.children.iter_mut().for_each(blank_uids);
}

/// The form a lossless tree comes back in (see the crate docs): no uids, mark
/// aliases renamed, marks deduplicated and sorted, empty runs dropped, equal
/// neighbours merged, `Some("")` languages as `None`.
pub fn normalize(tree: &BlockTree) -> BlockTree {
    BlockTree::from_blocks(tree.blocks.iter().map(normalize_block).collect())
}

fn normalize_block(b: &Block) -> Block {
    let kind = match &b.kind {
        BlockKind::Paragraph { runs } => BlockKind::Paragraph {
            runs: normalize_runs(runs),
        },
        BlockKind::Heading { level, runs } => BlockKind::Heading {
            level: *level,
            runs: normalize_runs(runs),
        },
        BlockKind::Quote { runs } => BlockKind::Quote {
            runs: normalize_runs(runs),
        },
        BlockKind::Code { language, source } => BlockKind::Code {
            language: language.clone().filter(|l| !l.is_empty()),
            source: source.clone(),
        },
        other => other.clone(),
    };
    Block {
        uid: String::new(),
        kind,
        children: b.children.iter().map(normalize_block).collect(),
    }
}

fn rank(mark: &str) -> usize {
    ["bold", "italic", "strike", "code"]
        .iter()
        .position(|m| *m == mark)
        .expect("lossless trees use known marks")
}

fn normalize_runs(runs: &[InlineRun]) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let mut marks: Vec<String> = run
            .marks
            .iter()
            .map(|m| match m.as_str() {
                "strong" => "bold".to_owned(),
                "em" => "italic".to_owned(),
                "strikethrough" => "strike".to_owned(),
                other => other.to_owned(),
            })
            .collect();
        marks.sort_by_key(|m| rank(m));
        marks.dedup();
        match out.last_mut() {
            Some(last) if last.marks == marks && last.href == run.href => {
                last.text.push_str(&run.text);
            }
            _ => out.push(InlineRun {
                text: run.text.clone(),
                marks,
                href: run.href.clone(),
            }),
        }
    }
    out
}

/// Assert `t` writes losslessly and parses back to its normalized form.
pub fn assert_round_trip(t: &BlockTree) {
    let rendered = tree_to_markdown(t);
    assert!(
        rendered.lossless,
        "expected lossless, dropped {:?}\nmarkdown:\n{}",
        rendered.dropped, rendered.markdown
    );
    let back = markdown_to_tree(&rendered.markdown).unwrap_or_else(|e| {
        panic!(
            "written markdown failed to parse: {e}\nmarkdown:\n{}\ntree: {t:#?}",
            rendered.markdown
        )
    });
    let mut back = back;
    back.blocks.iter_mut().for_each(blank_uids);
    let want = normalize(t);
    if back != want {
        let (path, got, expected) = first_difference(&back.blocks, &want.blocks, String::new());
        panic!(
            "round trip changed block {path}\nmarkdown:\n{}\nparsed:   {got:?}\nexpected: {expected:?}",
            rendered.markdown
        );
    }
}

/// The path to the deepest differing block, and the two versions of it.
fn first_difference(
    got: &[Block],
    want: &[Block],
    path: String,
) -> (String, Option<Block>, Option<Block>) {
    let i = (0..got.len().max(want.len()))
        .find(|&i| got.get(i) != want.get(i))
        .unwrap_or_default();
    let path = format!("{path}/{}", i + 1);
    match (got.get(i), want.get(i)) {
        (Some(g), Some(w)) if g.kind == w.kind => first_difference(&g.children, &w.children, path),
        (g, w) => (path, g.cloned(), w.cloned()),
    }
}

/// A small xorshift generator, so the property test is deterministic and needs
/// no extra dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// Characters chosen to stress escaping: every Markdown-significant ASCII
/// punctuation, digits, whitespace of several kinds, letters and non-ASCII.
const ALPHABET: &[char] = &[
    'a', 'b', 'Z', 'x', '1', '9', '0', ' ', ' ', ' ', '\t', '\n', '*', '_', '~', '`', '[', ']',
    '(', ')', '<', '>', '!', '#', '&', ';', '|', '\\', '-', '+', '=', '.', ':', '"', '\'', '/',
    '{', '}', '^', '$', '%', '@', '?', ',', 'é', '“', '”', '\u{a0}', '\u{3000}', '😀', '\r',
    '\u{1}',
];

const HREFS: &[&str] = &[
    "https://example.com/",
    "https://example.com/a_b*c?q=1&r=2#frag",
    "/relative/path",
    "a b",
    "(parens)",
    "<angle>",
    "back\\slash",
    "&amp;",
    "",
    "mailto:someone@example.com",
    "line\nbreak",
    "日本",
];

const LANGUAGES: &[Option<&str>] = &[
    None,
    Some("rust"),
    Some("c++"),
    Some("a`b"),
    Some("x\\y"),
    Some("&amp;"),
    Some("~"),
];

pub fn gen_text(rng: &mut Rng, max: usize) -> String {
    let len = 1 + rng.below(max);
    (0..len).map(|_| *rng.pick(ALPHABET)).collect()
}

pub fn gen_runs(rng: &mut Rng, nonempty: bool) -> Vec<InlineRun> {
    let count = if nonempty { 1 } else { 0 } + rng.below(5);
    (0..count)
        .map(|_| {
            let mut marks = Vec::new();
            for mark in ["bold", "italic", "strike", "code", "strong", "em"] {
                if rng.chance(25) {
                    marks.push(mark.to_owned());
                }
            }
            let mut text = gen_text(rng, 8);
            if marks.iter().any(|m| m == "code") {
                // A line break inside inline code is lossy by design.
                text.retain(|c| c != '\n' && c != '\r');
                if text.is_empty() {
                    text.push('c');
                }
            }
            let href = rng.chance(20).then(|| (*rng.pick(HREFS)).to_owned());
            InlineRun { text, marks, href }
        })
        .collect()
}

fn gen_code_source(rng: &mut Rng) -> String {
    let mut s = gen_text(rng, 30);
    s.retain(|c| c != '\r');
    if rng.chance(20) {
        s.push_str("\n```\n~~~~\n");
    }
    s
}

/// A block that can stand inside a list (`depth` bounds nesting).
fn gen_list_child(rng: &mut Rng, depth: usize) -> Block {
    match rng.below(if depth > 0 { 6 } else { 5 }) {
        0 | 1 => para(gen_runs(rng, false)),
        2 => image(UUID, &gen_text(rng, 6)),
        3 => code(*rng.pick(LANGUAGES), &gen_code_source(rng)),
        4 => quote(gen_runs(rng, false)),
        _ => gen_list(rng, depth - 1),
    }
}

fn gen_list(rng: &mut Rng, depth: usize) -> Block {
    let count = 1 + rng.below(4);
    let ordered = rng.chance(50);
    list(
        ordered,
        (0..count).map(|_| gen_list_child(rng, depth)).collect(),
    )
}

/// A random tree using only what Markdown can express.
pub fn gen_tree(rng: &mut Rng) -> BlockTree {
    let count = rng.below(6);
    let blocks = (0..count)
        .map(|_| match rng.below(7) {
            0 => para(gen_runs(rng, true)),
            1 => heading(1 + rng.below(6) as u8, gen_runs(rng, false)),
            2 => quote(gen_runs(rng, false)),
            3 => code(*rng.pick(LANGUAGES), &gen_code_source(rng)),
            4 => image(UUID, &gen_text(rng, 6)),
            _ => gen_list(rng, 2),
        })
        .collect();
    tree(blocks)
}
