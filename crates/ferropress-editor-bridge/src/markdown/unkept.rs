//! What a document read from Markdown holds that a block tree can't: found by
//! comparing the document with what the tree gives back, and named for the agent.

use rinch_editor_core::serialize::{DocNode, JsonAttr};

use crate::{SENTINEL_CUSTOM, SENTINEL_EMBED, SENTINEL_FORM, SENTINEL_MORE};

/// `doc` with what doesn't change its meaning taken out: a numbered list's
/// `start` of 1, which the reader writes and the bridge leaves to its default, the
/// spelling of a text colour (`#3CC`, `rgb(51,204,204)` are `#33cccc`), and the
/// spacing, key order and string escapes of an embed's or plugin block's JSON
/// ([`super::canon_json`]).
pub(super) fn normal(mut doc: DocNode) -> DocNode {
    for mark in doc.marks.iter_mut().filter(|m| m.mark_type == "text_color") {
        if let Some(JsonAttr::Str(c)) = mark.attrs.get_mut("color")
            && let Some(kept) = crate::color::run_color(c)
        {
            *c = kept;
        }
    }
    if doc.node_type == "ordered_list" && doc.attrs.get("start") == Some(&JsonAttr::Int(1)) {
        doc.attrs.remove("start");
    }
    if sentinel(&doc) == Some(SENTINEL_MORE) {
        // Its link text, not JSON; the space around it is not part of it.
        let text = crate::from_doc::code_text(&doc.content);
        let text = text.trim();
        doc.content.truncate(1);
        match doc.content.first_mut() {
            Some(child) if !text.is_empty() => child.text = Some(text.to_owned()),
            _ => doc.content.clear(),
        }
        return doc;
    }
    if sentinel(&doc).is_some() {
        let source = crate::from_doc::code_text(&doc.content);
        // Kept exactly (no digit or duplicate key lost), or left as written and
        // then refused as unlike what the block gives back.
        if let Some(compact) = super::canon_json::canonical(&source) {
            for (i, child) in doc.content.iter_mut().enumerate() {
                child.text = Some(if i == 0 {
                    compact.clone()
                } else {
                    String::new()
                });
            }
            doc.content
                .retain(|c| c.text.as_deref().is_some_and(|t| !t.is_empty()));
        }
        return doc;
    }
    doc.content = doc.content.into_iter().map(normal).collect();
    doc
}

/// The sentinel language of a fenced block that parks an embed or plugin block.
fn sentinel(node: &DocNode) -> Option<&'static str> {
    if node.node_type != "code_block" {
        return None;
    }
    match node.attrs.get("language") {
        Some(JsonAttr::Str(l)) if l == SENTINEL_EMBED => Some(SENTINEL_EMBED),
        Some(JsonAttr::Str(l)) if l == SENTINEL_CUSTOM => Some(SENTINEL_CUSTOM),
        Some(JsonAttr::Str(l)) if l == SENTINEL_FORM => Some(SENTINEL_FORM),
        Some(JsonAttr::Str(l)) if l == SENTINEL_MORE => Some(SENTINEL_MORE),
        _ => None,
    }
}

/// The first `fp:embed` / `fp:custom` fence in `read` whose JSON isn't the block
/// it stands for (it would be kept as a code block, not as the embed it means).
pub(super) fn unrevived(read: &DocNode) -> Option<(String, String)> {
    fn walk(node: &DocNode, path: &mut Vec<String>) -> Option<(String, String)> {
        if sentinel(node).is_some() {
            let source = crate::from_doc::code_text(&node.content);
            let revived = match sentinel(node) {
                Some(SENTINEL_EMBED) => crate::from_doc::revive_embed(&source),
                Some(SENTINEL_MORE) => Some(crate::from_doc::revive_more(&source)),
                Some(SENTINEL_FORM) => crate::from_doc::revive_form(&source),
                _ => crate::from_doc::revive_custom(&source),
            };
            return revived
                .is_none()
                .then(|| (path.join(" > "), describe(node, None)));
        }
        for (i, child) in node.content.iter().enumerate() {
            let label = match node.node_type.as_str() {
                "doc" => Some(format!("block {}", i + 1)),
                "bullet_list" | "ordered_list" | "task_list" => Some(format!("item {}", i + 1)),
                _ => None,
            };
            let pushed = label.map(|l| path.push(l)).is_some();
            let found = walk(child, path);
            if pushed {
                path.pop();
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }
    walk(read, &mut Vec::new())
}

/// Where `read` (the document as read) first differs from `kept` (what the block
/// tree gives back), and what is there: `None` when the tree keeps all of it.
pub(super) fn first(read: &DocNode, kept: &DocNode) -> Option<(String, String)> {
    let (path, node, counterpart) = differs(read, kept, &mut Vec::new())?;
    let at = if path.is_empty() {
        "the document".to_owned()
    } else {
        path.join(" > ")
    };
    Some((at, describe(node, counterpart)))
}

/// A node of `read`, its path, and what `kept` has in its place (`None` when
/// `kept` has nothing there).
type Found<'a, 'b> = (Vec<String>, &'a DocNode, Option<&'b DocNode>);

/// The first node of `read` that `kept` doesn't match, with its path and its
/// counterpart in `kept`. A node whose children `kept` splits or merges (a list
/// item or quote of several blocks, a paragraph with an image in it) is the one
/// reported, not the child.
fn differs<'a, 'b>(
    read: &'a DocNode,
    kept: &'b DocNode,
    path: &mut Vec<String>,
) -> Option<Found<'a, 'b>> {
    if read == kept {
        return None;
    }
    let same_node = read.node_type == kept.node_type
        && read.attrs == kept.attrs
        && read.text == kept.text
        && read.marks == kept.marks;
    // A fenced embed is one thing: its JSON is not looked into.
    if !same_node || sentinel(read).is_some() {
        return Some((path.clone(), read, Some(kept)));
    }
    for (i, child) in read.content.iter().enumerate() {
        let Some(other) = kept.content.get(i) else {
            break;
        };
        if child == other {
            continue;
        }
        // A changed child of the same type is looked into, unless the container
        // itself was reshaped (a paragraph split around an image: its first piece
        // matches in type but the rest went elsewhere).
        if child.node_type != other.node_type || read.content.len() != kept.content.len() {
            break;
        }
        let label = match read.node_type.as_str() {
            "doc" => Some(format!("block {}", i + 1)),
            "bullet_list" | "ordered_list" | "task_list" => Some(format!("item {}", i + 1)),
            _ => None,
        };
        let pushed = label.map(|l| path.push(l)).is_some();
        let found = differs(child, other, path);
        if pushed {
            path.pop();
        }
        return found;
    }
    // The children differ in number or kind: name the first one that has no match,
    // or the container when it is the container that can't hold them.
    let i = read
        .content
        .iter()
        .zip(&kept.content)
        .position(|(a, b)| a != b)
        .unwrap_or(kept.content.len().min(read.content.len()));
    match (read.node_type.as_str(), read.content.get(i)) {
        ("doc", Some(child)) => {
            path.push(format!("block {}", i + 1));
            let found = (path.clone(), child, kept.content.get(i));
            path.pop();
            Some(found)
        }
        ("bullet_list" | "ordered_list" | "task_list", Some(child)) => {
            path.push(format!("item {}", i + 1));
            let found = (path.clone(), child, kept.content.get(i));
            path.pop();
            Some(found)
        }
        _ => Some((path.clone(), read, Some(kept))),
    }
}

/// What `node` is, why a block tree can't hold it, and what to do instead.
/// `kept` is what the block tree gives back in its place, if anything.
fn describe(node: &DocNode, kept: Option<&DocNode>) -> String {
    if sentinel(node) == Some(SENTINEL_MORE) {
        return format!(
            "a ```{SENTINEL_MORE} fence: it holds the read-more break's link text ({}), or \
             nothing",
            ferropress_core::MORE_TEXT_RULE
        );
    }
    if let Some(tag) = sentinel(node) {
        let shape = if tag == SENTINEL_EMBED {
            "{\"provider\": \"…\", \"url\": \"…\"}: two strings"
        } else if tag == SENTINEL_FORM {
            "{\"type\": \"form_embed\", \"form\": \"…\"}: a form's uuid"
        } else {
            "{\"plugin\": \"…\", \"name\": \"…\", \"data\": …}: two strings and any JSON"
        };
        return format!("a ```{tag} fence whose JSON isn't {shape}, and nothing else");
    }
    let excerpt = excerpt(node);
    // What the tree has in this node's place, when it is a node of the same kind.
    let same = kept.filter(|k| k.node_type == node.node_type);
    let dropped = dropped_attrs(node, same);
    let what = match node.node_type.as_str() {
        "table" | "table_row" | "table_cell" | "table_header_cell" => {
            "a table (posts and pages have no tables)".to_owned()
        }
        "task_list" | "task_item" => {
            "a task list (`- [ ]`): posts and pages have plain lists only".to_owned()
        }
        "list_item" => "a list item of more than one block: an item is one paragraph, \
                        heading, quote, code block or image, followed by at most one \
                        nested list"
            .to_owned(),
        "blockquote" => "a quote of more than one paragraph, or holding other blocks: a \
                         quote is one paragraph (use a line break, `\\` at the end of a \
                         line, inside it)"
            .to_owned(),
        "ordered_list" if node.attrs.contains_key("start") => {
            "a numbered list that doesn't start at 1 (lists are numbered from 1)".to_owned()
        }
        "paragraph" | "heading" if has_image(node) => {
            "an image inside text: an image is a block of its own, alone in its \
             paragraph (`![alt](/media/<id>)`)"
                .to_owned()
        }
        "image" => "an image that isn't an uploaded Media file: upload it with \
                    upload_media and use the url it returns (`/media/<id>`)"
            .to_owned(),
        "text" | "paragraph" | "heading" if foreign_mark(node).is_some() => {
            match foreign_mark(node) {
                Some(Foreign::Mark(mark)) => format!(
                    "`{mark}` formatting: posts and pages keep bold, italic, underline, \
                     strikethrough, code, links and text colour only"
                ),
                Some(Foreign::Color) => "a text colour that is neither a theme colour's \
                                         name (lowercase letters only) nor an exact colour \
                                         (`#rrggbb`)"
                    .to_owned(),
                _ => "a link title: links keep their URL only".to_owned(),
            }
        }
        "paragraph" | "heading" | "code_block" if !dropped.is_empty() => format!(
            "a {} with attributes posts and pages don't keep ({dropped})",
            node.node_type.replace('_', " "),
        ),
        // The tree has a node of this kind here, but not the same one: say what
        // changed, not that posts have no place for it.
        other => match same {
            Some(kept) => format!(
                "a {} that a post or page body would keep changed ({}): send this \
                 block as block_tree JSON instead, and report the difference as a \
                 Ferropress bug",
                other.replace('_', " "),
                changes(node, kept)
            ),
            None => format!("a `{other}`, which posts and pages have no place for"),
        },
    };
    match excerpt {
        Some(text) => format!("{what}, at “{text}”"),
        None => what,
    }
}

/// How `kept` differs from `node`, a node of the same type: its attributes by
/// name and value, then its text, formatting or contents.
fn changes(node: &DocNode, kept: &DocNode) -> String {
    let mut out = Vec::new();
    let keys: std::collections::BTreeSet<&String> =
        node.attrs.keys().chain(kept.attrs.keys()).collect();
    for key in keys {
        let (was, now) = (node.attrs.get(key), kept.attrs.get(key));
        if was != now {
            out.push(format!(
                "`{key}` {} becomes {}",
                attr_value(was),
                attr_value(now)
            ));
        }
    }
    if node.text != kept.text {
        out.push("its text".to_owned());
    }
    if node.marks != kept.marks {
        out.push("its formatting".to_owned());
    }
    if node.content != kept.content {
        out.push("its contents".to_owned());
    }
    out.join(", ")
}

/// An attribute's value as JSON, or "unset".
fn attr_value(value: Option<&JsonAttr>) -> String {
    match value {
        None => "unset".to_owned(),
        Some(v) => serde_json::to_string(v).unwrap_or_else(|_| format!("{v:?}")),
    }
}

/// A mark in `node` or under it that a block tree doesn't keep.
enum Foreign<'a> {
    /// A mark it has no name for (`highlight`, `text_color`, …).
    Mark(&'a str),
    /// A link with more than its `href` (a title).
    LinkAttrs,
    /// A text colour that is no colour a run keeps.
    Color,
}

fn foreign_mark(node: &DocNode) -> Option<Foreign<'_>> {
    for mark in &node.marks {
        if mark.mark_type == "link" {
            if mark.attrs.keys().any(|k| k != "href") {
                return Some(Foreign::LinkAttrs);
            }
        } else if mark.mark_type == "text_color" {
            let color = match mark.attrs.get("color") {
                Some(JsonAttr::Str(c)) => crate::color::run_color(c),
                _ => None,
            };
            if color.is_none() {
                return Some(Foreign::Color);
            }
        } else if crate::to_doc::simple_mark(&mark.mark_type).is_none() {
            return Some(Foreign::Mark(&mark.mark_type));
        }
    }
    node.content.iter().find_map(foreign_mark)
}

fn has_image(node: &DocNode) -> bool {
    node.content.iter().any(|n| n.node_type == "image")
}

/// The attributes of `node` that `same`, the tree's node of the same kind in its
/// place, doesn't have at all (all of them when there is no such node).
fn dropped_attrs(node: &DocNode, same: Option<&DocNode>) -> String {
    node.attrs
        .iter()
        .filter(|(k, _)| same.is_none_or(|s| !s.attrs.contains_key(*k)))
        .map(|(k, v)| match v {
            JsonAttr::Str(s) => format!("{k} {s}"),
            _ => k.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The first few words of `node`'s text, to find it by.
fn excerpt(node: &DocNode) -> Option<String> {
    let mut text = String::new();
    collect(node, &mut text);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let mut cut: String = text.chars().take(40).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    Some(cut)
}

fn collect(node: &DocNode, out: &mut String) {
    if out.len() > 200 {
        return;
    }
    if let Some(text) = &node.text {
        out.push_str(text);
        out.push(' ');
    }
    for child in &node.content {
        collect(child, out);
    }
}
