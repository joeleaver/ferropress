//! Markdown in and out costs time and memory linear in the input.
//!
//! Anyone holding an API token can send Markdown, or store a block tree that is
//! written back as Markdown (and read back, to check it) on every read, so no
//! input may make the conversion do more than a constant amount of work per byte.
//! Each growth test builds an input at two sizes four times apart and compares the
//! bytes the conversion allocates (counted by this binary's global allocator):
//! linear work allocates about four times as much for the larger input, quadratic
//! work sixteen. A byte count doesn't depend on the machine's speed the way a
//! wall-clock bound does. The tests take turns, so a count holds one test's
//! allocations only.

use std::alloc::System;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cap::Cap;
use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_editor_bridge::markdown::{
    MAX_REPEATED_BYTES, MarkdownInError, block_tree_to_markdown, markdown_to_block_tree,
};

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

/// Held for the whole of each test, so the allocation counts don't mix.
static TURN: Mutex<()> = Mutex::new(());

fn take_turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `f` returns, and the bytes allocated while it ran.
fn allocated_by<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATOR.total_allocated();
    let out = f();
    (out, ALLOCATOR.total_allocated() - before)
}

/// The input size of the smaller run; the larger is four times this.
const N: usize = 10_000;

/// Run `convert` on the inputs `build` makes for `N` and `4 * N`, and fail unless
/// the larger allocated at most six times what the smaller did.
fn assert_linear<I, T>(build: impl Fn(usize) -> I, convert: impl Fn(&I) -> T) {
    let small_input = build(N);
    let large_input = build(4 * N);
    let (_, small) = allocated_by(|| convert(&small_input));
    let (_, large) = allocated_by(|| convert(&large_input));
    assert!(
        large <= 6 * small,
        "{small} bytes allocated for size {N}, but {large} for size {} (linear would be about \
         four times as much)",
        4 * N
    );
}

fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: href.map(str::to_owned),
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

fn para(runs: Vec<InlineRun>) -> Block {
    block(
        BlockKind::Paragraph {
            runs,
            align: None,
            font_size: None,
        },
        Vec::new(),
    )
}

fn p(text: &str) -> Block {
    para(vec![run(text, &[], None)])
}

fn list(children: Vec<Block>) -> Block {
    block(BlockKind::List { ordered: false }, children)
}

fn tree(blocks: Vec<Block>) -> BlockTree {
    BlockTree::from_blocks(blocks)
}

/// A link target of about `n` bytes.
fn long_target(n: usize) -> String {
    format!("http://x/{}", "a".repeat(n))
}

/// The deepest a list nests in these tests: what the admin's 2 MiB body allows
/// for many levels is far more, but each level indents every line under it, and
/// sixteen is deep enough to show any cost per level.
const DEPTH: usize = 16;

/// A paragraph of `lines` lines, inside `depth` lists, each level an item `x`
/// followed by the next level.
fn nested(lines: usize, depth: usize) -> BlockTree {
    let mut nested = list(vec![para(vec![run(
        &format!("{}a", "a\n".repeat(lines)),
        &[],
        None,
    )])]);
    for _ in 1..depth {
        nested = list(vec![p("x"), nested]);
    }
    tree(vec![nested])
}

#[test]
fn a_two_megabyte_body_nested_sixteen_deep_costs_what_its_markdown_does() {
    let _turn = take_turn();
    // Each line is written once, already at its full depth, and read once: what
    // the nesting adds is about the indentation it writes, beyond what the same
    // paragraph costs on its own.
    const LINES: usize = 700_000;
    let deep = nested(LINES, DEPTH);
    let size = deep.to_json_value().expect("serializes").to_string().len();
    assert!((2 << 20..3 << 20).contains(&size), "a {size}-byte tree");
    let flat = tree(vec![para(vec![run(
        &format!("{}a", "a\n".repeat(LINES)),
        &[],
        None,
    )])]);

    let started = Instant::now();
    let (flat_out, flat_written) = allocated_by(|| block_tree_to_markdown(&flat));
    let (deep_out, deep_written) = allocated_by(|| block_tree_to_markdown(&deep));
    assert!(
        flat_out.complete && deep_out.complete,
        "{:?}",
        deep_out.omits
    );
    let indentation = deep_out.markdown.len() - flat_out.markdown.len();
    let added = deep_written.saturating_sub(flat_written);
    eprintln!(
        "write: flat {flat_written} deep {deep_written} indentation {indentation} md {}",
        deep_out.markdown.len()
    );
    assert!(
        added <= WRITE_FACTOR * indentation,
        "nesting added {added} bytes of allocation to write {indentation} bytes of indentation"
    );

    let (flat_read, flat_reading) = allocated_by(|| markdown_to_block_tree(&flat_out.markdown));
    let (deep_read, deep_reading) = allocated_by(|| markdown_to_block_tree(&deep_out.markdown));
    flat_read.expect("the flat Markdown reads back");
    deep_read.expect("the nested Markdown reads back");
    let added = deep_reading.saturating_sub(flat_reading);
    eprintln!("read: flat {flat_reading} deep {deep_reading}");
    assert!(
        added <= READ_FACTOR * indentation,
        "nesting added {added} bytes of allocation to read {indentation} bytes of indentation"
    );
    let took = started.elapsed();
    eprintln!("took {took:?}");
    // Generous enough for a debug build on a slow machine; a quadratic pass over
    // 700 000 lines would take hours.
    assert!(took < Duration::from_secs(120), "took {took:?}");
}

/// Bytes of allocation per byte of indentation the nesting may add: a string that
/// grows by doubling, and the pieces it's built from. A writer that re-prefixes
/// every line once per list level (rinch before joeleaver/rinch#3198) adds ~89×
/// here; writing each line once at its depth adds about nothing.
const WRITE_FACTOR: usize = 8;
const READ_FACTOR: usize = 8;

#[test]
fn deep_nesting_writes_and_reads_in_linear_memory() {
    let _turn = take_turn();
    assert_linear(|n| nested(n, DEPTH), block_tree_to_markdown);
    assert_linear(
        |n| block_tree_to_markdown(&nested(n, DEPTH)).markdown,
        |md: &String| markdown_to_block_tree(md),
    );
}

/// A short link target, as links ordinarily have.
const TARGET: &str = "https://example.com/a/path";

#[test]
fn a_link_over_many_line_breaks_costs_linear_memory() {
    let _turn = take_turn();
    let build = |n: usize| {
        tree(vec![para(vec![run(
            &format!("{}a", "a\n".repeat(n)),
            &[],
            Some(TARGET),
        )])])
    };
    let out = block_tree_to_markdown(&build(3));
    assert!(out.complete, "{:?}", out.omits);
    assert_linear(build, block_tree_to_markdown);
    assert_linear(
        |n| format!("[{}a]({TARGET})", "a\\\n".repeat(n)),
        |md: &String| markdown_to_block_tree(md),
    );
}

#[test]
fn links_that_repeat_a_long_target_too_often_are_refused_cheaply() {
    let _turn = take_turn();
    // The editor document keeps a link's target on every piece of text in it, so
    // a short body could ask for one quadratic in its size: 300 lines of a 64 KiB
    // target are 19 MiB of copies, past the 8 MiB bound; 100 lines stay under it.
    let target = long_target(64 << 10);
    let lines = |n: usize| format!("{}a", "a\n".repeat(n));

    let md = format!("[{}a]({target})", "a\\\n".repeat(300));
    let (read, allocated) = allocated_by(|| markdown_to_block_tree(&md));
    match read {
        Err(MarkdownInError::Repeats { bytes }) => assert!(bytes > MAX_REPEATED_BYTES),
        other => panic!("{other:?}"),
    }
    assert!(
        allocated <= 64 * md.len(),
        "{allocated} bytes allocated refusing it"
    );

    let stored = tree(vec![para(vec![run(&lines(300), &[], Some(&target))])]);
    let (out, allocated) = allocated_by(|| block_tree_to_markdown(&stored));
    assert!(!out.complete && out.markdown.is_empty());
    assert!(
        out.omits[0].starts_with("the whole body: its links repeat their targets"),
        "{:?}",
        out.omits
    );
    assert!(
        allocated <= 1 << 20,
        "{allocated} bytes allocated declining it"
    );

    let under = tree(vec![para(vec![run(&lines(100), &[], Some(&target))])]);
    let out = block_tree_to_markdown(&under);
    assert!(out.complete, "{:?}", out.omits);
    markdown_to_block_tree(&out.markdown).expect("within the bound");
}

#[test]
fn many_formatting_changes_cost_linear_memory() {
    let _turn = take_turn();
    let build = |n: usize| {
        tree(vec![para(
            (0..n)
                .map(|i| run("a", if i % 2 == 0 { &["bold"] } else { &[] }, None))
                .collect(),
        )])
    };
    assert_linear(build, block_tree_to_markdown);
    assert_linear(
        |n| "**a** b ".repeat(n),
        |md: &String| markdown_to_block_tree(md),
    );
}

#[test]
fn deeply_nested_emphasis_reads_in_linear_time() {
    let _turn = take_turn();
    let n = 100_000;
    let md = format!("{}x{}", "*a ".repeat(n), "*".repeat(n));
    let started = Instant::now();
    let read = markdown_to_block_tree(&md).expect("nested emphasis is valid Markdown");
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(10),
        "{n} nested emphases took {took:?}"
    );
    assert_eq!(read.blocks.len(), 1);
}

#[test]
fn many_unknown_marks_are_reported_in_linear_time() {
    let _turn = take_turn();
    let runs = (0..100_000)
        .map(|i| run("a", &[&format!("mark{i}")], None))
        .collect();
    let input = tree(vec![para(runs)]);
    let started = Instant::now();
    let out = block_tree_to_markdown(&input);
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(10),
        "100000 distinct marks took {took:?}"
    );
    // One report for the block, naming the first mark it can't keep.
    assert_eq!(
        out.omits.len(),
        1,
        "{:?}",
        &out.omits[..out.omits.len().min(3)]
    );
    assert!(
        out.omits[0].starts_with("block 1: the `mark0` formatting"),
        "{:?}",
        out.omits
    );
}
