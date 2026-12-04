//! Both directions cost time and memory linear in their input.
//!
//! Anyone holding an API token can send Markdown, or a block tree that is written
//! back as Markdown on every read, so no input may make the conversion do more
//! than a constant amount of work per byte. Each test here builds an input that
//! was quadratic before, at two sizes four times apart, and compares the bytes
//! the conversion allocates (counted by this binary's global allocator): linear
//! work allocates about four times as much for the larger input, quadratic work
//! sixteen. A byte count does not depend on the machine's speed the way a
//! wall-clock bound does. The tests take turns, so a count holds one test's
//! allocations only.

mod common;

use std::alloc::System;
use std::sync::{Mutex, MutexGuard, PoisonError};

use cap::Cap;
use common::*;
use ferropress_core::BlockTree;
use ferropress_markdown::{MAX_LIST_DEPTH, markdown_to_tree, tree_to_markdown};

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

/// A link target of about `n` bytes.
fn long_target(n: usize) -> String {
    format!("http://x/{}", "a".repeat(n))
}

#[test]
fn a_link_over_many_line_breaks_parses_in_linear_memory() {
    let _turn = take_turn();
    // Each soft break used to take its own copy of the link's target.
    let build = |n: usize| format!("[{}]({})", "a\n".repeat(n), long_target(n));
    let tree = markdown_to_tree(&build(3)).expect("a link is valid Markdown");
    let want = vec![para(vec![link("a a a ", &[], &long_target(3))])];
    assert_eq!(normalize(&tree), normalize(&common::tree(want)));
    assert_linear(build, |md| markdown_to_tree(md));
}

#[test]
fn a_link_over_many_line_breaks_writes_in_linear_memory() {
    let _turn = take_turn();
    // Written back, the breaks are hard breaks, and the read-back check used to
    // copy the target onto each of them.
    let build = |n: usize| {
        common::tree(vec![para(vec![link(
            &format!("{}a", "a\n".repeat(n)),
            &[],
            &long_target(n),
        )])])
    };
    let rendered = tree_to_markdown(&build(3));
    assert!(rendered.lossless, "{:?}", rendered.dropped);
    assert_linear(build, |tree: &BlockTree| tree_to_markdown(tree));
}

#[test]
fn a_linked_code_run_with_many_line_breaks_writes_in_linear_memory() {
    let _turn = take_turn();
    // The run splits at each line break (code spans can't hold one), and each
    // piece used to take its own copy of the target.
    let build = |n: usize| {
        common::tree(vec![para(vec![link(
            &"a\n".repeat(n),
            &["code"],
            &long_target(n),
        )])])
    };
    assert_linear(build, |tree: &BlockTree| tree_to_markdown(tree));
}

#[test]
fn many_distinct_unknown_marks_are_reported_in_linear_time() {
    let _turn = take_turn();
    // Each report used to be checked against every earlier one. Nothing extra is
    // allocated for that, so this one is timed, with a generous bound: the
    // quadratic check took over 30 seconds here.
    let runs = (0..100_000)
        .map(|i| marked("a", &[&format!("mark{i}")]))
        .collect();
    let input = common::tree(vec![para(runs)]);
    let started = std::time::Instant::now();
    let rendered = tree_to_markdown(&input);
    let took = started.elapsed();
    assert!(
        took < std::time::Duration::from_secs(5),
        "100000 distinct marks took {took:?}"
    );
    assert_eq!(rendered.dropped.len(), 100_000);
    assert_eq!(
        rendered.dropped[7],
        "block 1: the `mark7` mark (the text is kept)"
    );
}

/// `[*a*b*a*b…](target)`: `pairs` formatting changes inside one link, each run
/// keeping a copy of `target`.
fn link_with_formatting_changes(pairs: usize, target: &str) -> String {
    format!("[{}]({target})", "*a*b".repeat(pairs))
}

#[test]
fn links_that_repeat_a_long_target_too_often_are_refused() {
    let _turn = take_turn();
    // The block model keeps a link's target on every run of its text, so a short
    // input could ask for a tree quadratic in its size. 200 runs of a 64 KiB
    // target pass the 8 MiB floor; 100 runs stay under it.
    let target = format!("http://x/{}", "a".repeat(64 << 10));
    let refused = link_with_formatting_changes(100, &target);
    let (result, allocated) = allocated_by(|| markdown_to_tree(&refused));
    let error = result.expect_err("too many copies of the target");
    assert_eq!((error.line, error.column), (1, 1));
    assert!(
        error.message.contains("repeat their targets") && error.message.contains("8388608"),
        "{}",
        error.message
    );
    assert!(allocated <= 9 << 20, "{allocated} bytes allocated");

    let accepted = link_with_formatting_changes(50, &target);
    let tree = markdown_to_tree(&accepted).expect("within the limit");
    let ferropress_core::BlockKind::Paragraph { runs } = &tree.blocks[0].kind else {
        panic!("a paragraph");
    };
    assert_eq!(runs.len(), 100);
    assert!(runs.iter().all(|run| run.href.as_deref() == Some(&*target)));
}

#[test]
fn lists_nested_past_the_parse_limit_are_dropped_and_write_in_linear_memory() {
    let _turn = take_turn();
    // Every level indents each line under it, so a deep list over many lines
    // used to write a multiple of the tree's size per level. Sixty levels is
    // about what the 128-level JSON nesting limit lets a stored tree hold.
    let build = |n: usize| {
        let mut nested = list(
            true,
            vec![para(vec![text(&format!("{}a", "a\n".repeat(n)))])],
        );
        for _ in 0..60 {
            nested = list(true, vec![p("x"), nested]);
        }
        common::tree(vec![nested])
    };
    let rendered = tree_to_markdown(&build(3));
    let deepest_kept = format!("block 1{}", " > item 2".repeat(MAX_LIST_DEPTH));
    assert_eq!(
        rendered.dropped,
        [format!(
            "{deepest_kept}: a list nested more than {MAX_LIST_DEPTH} levels deep (Markdown \
             lists nest at most {MAX_LIST_DEPTH} levels)"
        )]
    );
    let read_back = markdown_to_tree(&rendered.markdown).expect("what was written parses back");
    assert_eq!(read_back.blocks.len(), 1);
    // The bound itself, rather than growth: the old writer was linear in the
    // tree too, but with a factor of the nesting depth.
    let tree = build(N);
    let size = tree.to_json_value().expect("serializes").to_string().len();
    let (_, allocated) = allocated_by(|| tree_to_markdown(&tree));
    assert!(
        allocated <= 64 * size,
        "{allocated} bytes allocated writing a {size}-byte tree"
    );
}
