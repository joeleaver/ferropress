//! Comments: each post's and page's comments, written by the moderator service with
//! their WordPress status, date, author and thread. A Ferropress comment is plain
//! text, so a body is converted like classic content and kept as its text.

use std::collections::{HashMap, HashSet};

use ferropress_core::block::{Block, BlockKind, BlockTree};
use ferropress_core::query::Edge;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{COMMENT_TYPE, CommentStatus};
use ferropress_import::content::{self as convert, Context, Resolve};
use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::{Comment, Item, PostDate};

use super::comment_records::{self, Earlier, Found};
use super::content::{Kind, Placed};
use super::ledger::{Did, Hasher, Plan};
use super::{Run, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::comments::Action;
use crate::admin::comments::create::{self as comments, CommentOn, CommentText, NewComment};
use crate::admin::comments::service::moderate;
use crate::admin::publish_date::site_zone;
use crate::comment_fields;
use crate::comment_fields::MAX_BODY_LEN;
use crate::fields::str_field;

pub(super) const KIND: &str = "comment";

/// The name a comment with no author name is shown under.
const ANONYMOUS: &str = "Anonymous";

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let zone = site_zone(run.state);
    // A WordPress user id → the account its author became.
    let users: HashMap<u64, ObjectId> = run
        .export
        .authors
        .iter()
        .filter_map(|a| Some((a.id?, *run.authors.get(&a.login)?)))
        .collect();
    let earlier = Earlier::of(run);
    let mut pings = 0usize;
    'items: for item in &run.export.items {
        if item.comments.is_empty() || !matches!(item.post_type.as_str(), "post" | "page") {
            continue;
        }
        let placed = run.items.get(&item.id).cloned();
        // WordPress comment id → the Ferropress comment it became, for replies.
        let mut made: HashMap<u64, u64> = HashMap::new();
        for c in parents_first(&item.comments) {
            if run.stopped() {
                // What it skipped before the stop is still said.
                break 'items;
            }
            if matches!(c.comment_type.as_str(), "pingback" | "trackback") {
                pings += 1;
                run.ledger.count(KIND, Did::Skipped);
                continue;
            }
            let Some(placed) = &placed else {
                // The post was not imported (reported there).
                run.ledger.count(KIND, Did::Skipped);
                continue;
            };
            let to = Target {
                item,
                placed,
                earlier: &earlier,
            };
            if let Some(id) = import_one(run, &to, c, &made, &users, &zone).await? {
                made.insert(c.id, id);
            }
        }
    }
    if pings > 0 {
        run.report.push(
            Level::Note,
            "pingback_skipped",
            Subject::site(),
            format!("{pings} pingback(s) and trackback(s); Ferropress has none"),
        );
    }
    Ok(())
}

/// Where a comment goes: its post or page, what that became, and the records of
/// earlier runs.
#[derive(Clone, Copy)]
struct Target<'a> {
    item: &'a Item,
    placed: &'a Placed,
    earlier: &'a Earlier,
}

async fn import_one(
    run: &mut Run<'_>,
    to: &Target<'_>,
    c: &Comment,
    made: &HashMap<u64, u64>,
    users: &HashMap<u64, ObjectId>,
    zone: &str,
) -> Result<Option<u64>, AdminError> {
    let Target {
        item,
        placed,
        earlier,
    } = *to;
    let subject = Subject::new(
        "comment",
        Some(c.id),
        format!("{} on {}", display_name(&c.author), item.title.trim()),
    );
    let text = comment_text(run, item, c, users, &subject);
    let status = status_of(&c.approved);
    let parent = match c.parent {
        0 => None,
        p => {
            let found = made.get(&p).copied();
            if found.is_none() {
                run.push(
                    Level::Warning,
                    "comment_parent_missing",
                    &subject,
                    format!("a reply to comment {p}, which was not imported; it is top-level"),
                );
            }
            found
        }
    };
    let fingerprint = fingerprint(item.id, c);
    let key = comment_records::key(item.id, c.id);
    let found = comment_records::find(run, earlier, item, placed, c, &subject).await?;
    let (recorded_as, current, plan) = match found {
        Found::Recorded { id, current } => {
            let plan = run.ledger.plan(
                &mut run.report,
                &subject,
                KIND,
                &id,
                &fingerprint,
                current.as_ref().map(|c| c.stamp.as_str()),
            );
            (Some(id), current, plan)
        }
        Found::New => (None, None, Plan::Create),
    };
    let (id, did) = match plan {
        Plan::Keep { target, adopted } => {
            run.ledger.count(
                KIND,
                if adopted {
                    Did::Adopted
                } else {
                    Did::Unchanged
                },
            );
            if let Some(legacy) = recorded_as.filter(|id| *id != key) {
                // Kept under the key of an earlier version: kept under this one now.
                comment_records::rekey(run, &legacy, &key).await?;
            }
            return Ok(Some(target));
        }
        Plan::Conflict => {
            return Ok(recorded_as
                .and_then(|id| run.ledger.record(KIND, &id))
                .map(|r| r.target_id)
                .filter(|_| current.is_some()));
        }
        Plan::Create if run.ledger.dry_run() => (run.placeholder(), Did::Created),
        Plan::Update { target } if run.ledger.dry_run() => (target, Did::Updated),
        Plan::Create => {
            let on = match placed.kind {
                Kind::Post => CommentOn::Post(placed.id),
                Kind::Page => CommentOn::Page(placed.id),
            };
            let new = NewComment {
                on,
                parent,
                text,
                status,
                created_at: created_at(&c.date, zone),
            };
            match comments::create(run.state, run.who, new).await {
                Ok(row) => (row.id, Did::Created),
                Err(e) => return failed(run, &subject, e),
            }
        }
        Plan::Update { target } => {
            let cur = current.expect("an updated comment exists");
            if let Err(e) = comments::edit(run.state, run.who, target, text).await {
                return failed(run, &subject, e);
            }
            if let Err(e) = move_status(run, target, &cur.status, status).await {
                return failed(run, &subject, e);
            }
            (target, Did::Updated)
        }
    };
    run.ledger.count(KIND, did);
    if !run.ledger.dry_run() {
        let stamp = current_stamp(run, id).await?;
        run.ledger
            .save(
                run.state,
                KIND,
                &key,
                COMMENT_TYPE,
                id,
                &fingerprint,
                &stamp,
                false,
            )
            .await?;
    }
    Ok(Some(id))
}

fn failed(run: &mut Run<'_>, subject: &Subject, e: AdminError) -> Result<Option<u64>, AdminError> {
    if is_fatal(&e) {
        return Err(e);
    }
    run.push(
        Level::Error,
        "comment_failed",
        subject,
        format!("not imported: {}", describe(&e)),
    );
    run.ledger.count(KIND, Did::Failed);
    Ok(None)
}

/// The author and text, with what Ferropress would not take from a visitor dropped.
fn comment_text(
    run: &mut Run<'_>,
    item: &Item,
    c: &Comment,
    users: &HashMap<u64, ObjectId>,
    subject: &Subject,
) -> CommentText {
    let mut keep =
        |field: &str, value: &str, check: fn(Option<&str>) -> Result<Option<&str>, String>| {
            match check(Some(value)) {
                Ok(v) => v.map(str::to_owned),
                Err(why) => {
                    run.report.push(
                        Level::Warning,
                        "comment_field_dropped",
                        subject.clone(),
                        format!("its {field} {value:?} was dropped: {why}"),
                    );
                    None
                }
            }
        };
    let author_email = keep("email", &c.author_email, comment_fields::author_email);
    let author_url = keep("URL", &c.author_url, comment_fields::author_url);
    let author_ip = keep("IP address", &c.author_ip, comment_fields::author_ip);
    let mut author_name = display_name(&c.author);
    if author_name.chars().count() > comment_fields::MAX_NAME_LEN {
        author_name = author_name
            .chars()
            .take(comment_fields::MAX_NAME_LEN)
            .collect();
        run.push(
            Level::Warning,
            "comment_field_dropped",
            subject,
            "its author name was cut to its first 100 characters",
        );
    }
    let (mut body, formatted) = body_text(run, item, &c.content);
    if body.chars().count() > MAX_BODY_LEN {
        body = body
            .chars()
            .take(MAX_BODY_LEN)
            .collect::<String>()
            .trim_end()
            .to_owned();
        run.push(
            Level::Warning,
            "comment_truncated",
            subject,
            format!("its text is cut to Ferropress's {MAX_BODY_LEN} characters"),
        );
    }
    if formatted {
        run.push(
            Level::Note,
            "comment_as_text",
            subject,
            "had links, formatting or images; Ferropress comments are plain text, so it keeps the text",
        );
    }
    CommentText {
        author_name,
        author_email,
        author_url,
        author_ip,
        user: (c.user_id != 0)
            .then(|| users.get(&c.user_id).copied())
            .flatten(),
        body,
    }
}

fn display_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let name = convert::plain_text(name.trim());
    if name.trim().is_empty() {
        ANONYMOUS.to_owned()
    } else {
        name.trim().to_owned()
    }
}

/// A resolver that rewrites nothing: a comment keeps only its text.
struct NoLinks;

impl Resolve for NoLinks {
    fn media(&self, _: u64) -> Option<String> {
        None
    }
    fn upload(&self, _: &str) -> Option<String> {
        None
    }
    fn item_path(&self, _: u64) -> Option<String> {
        None
    }
}

/// A comment body as plain text, paragraphs separated by a blank line, and whether it
/// had anything besides plain paragraphs (links, formatting, images, lists…).
fn body_text(run: &Run<'_>, item: &Item, content: &str) -> (String, bool) {
    let ctx = Context {
        urls: &run.urls,
        resolve: &NoLinks,
        attachments: &run.attachment_info,
        reusable: &run.reusable,
        item: item.id,
        footnotes: None,
        // A comment body keeps no blocks that wear a style.
        styles: &ferropress_import::content::NoStyles,
    };
    let converted = convert::convert_classic(content, &ctx);
    let formatted = converted.tree.blocks.iter().any(|b| !is_plain(b));
    let paragraphs: Vec<String> = converted
        .tree
        .blocks
        .into_iter()
        .map(|b| BlockTree::from_blocks(vec![b]).plaintext())
        .filter(|t| !t.is_empty())
        .collect();
    (paragraphs.join("\n\n"), formatted)
}

fn is_plain(b: &Block) -> bool {
    match &b.kind {
        BlockKind::Paragraph { runs, .. } => {
            b.children.is_empty() && runs.iter().all(|r| r.marks.is_empty() && r.href.is_none())
        }
        _ => false,
    }
}

fn status_of(approved: &str) -> CommentStatus {
    match approved.trim() {
        "1" | "approve" | "approved" => CommentStatus::Approved,
        "spam" => CommentStatus::Spam,
        "trash" | "post-trashed" => CommentStatus::Trash,
        _ => CommentStatus::Pending,
    }
}

/// When it was written: the GMT date, else the local one on the site's clock.
fn created_at(date: &PostDate, zone: &str) -> Option<i64> {
    if let Some(gmt) = date.gmt {
        return Some((gmt.assume_utc().unix_timestamp_nanos() / 1_000_000) as i64);
    }
    let local = date.local?;
    ferropress_serve::wallclock::parse_local(&super::content::wall_clock(local), zone).ok()
}

/// The comments in an order where each parent comes before its replies.
fn parents_first(comments: &[Comment]) -> Vec<&Comment> {
    let ids: HashSet<u64> = comments.iter().map(|c| c.id).collect();
    let mut placed: HashSet<u64> = HashSet::new();
    let mut out = Vec::with_capacity(comments.len());
    let mut rest: Vec<&Comment> = comments.iter().collect();
    while !rest.is_empty() {
        let before = rest.len();
        rest.retain(|c| {
            let ready = c.parent == 0 || !ids.contains(&c.parent) || placed.contains(&c.parent);
            if ready {
                placed.insert(c.id);
                out.push(*c);
            }
            !ready
        });
        if rest.len() == before {
            // A cycle: the rest in export order (their parents are reported missing).
            out.append(&mut rest);
        }
    }
    out
}

fn fingerprint(item: u64, c: &Comment) -> String {
    let mut h = Hasher::new(KIND);
    h.u64(item)
        .str(&c.author)
        .str(&c.author_email)
        .str(&c.author_url)
        .str(&c.author_ip)
        .str(&c.content)
        .str(&c.approved)
        .str(&c.comment_type)
        .u64(c.parent)
        .u64(c.user_id)
        .str(&format!("{:?}|{:?}", c.date.gmt, c.date.local));
    h.finish()
}

/// A comment as it stands.
pub(super) struct Current {
    pub(super) stamp: String,
    status: String,
    /// The post or page it is on.
    pub(super) on: Option<(Kind, u64)>,
}

pub(super) async fn current(run: &Run<'_>, id: u64) -> Result<Option<Current>, AdminError> {
    let obj = match run
        .state
        .store
        .get(&TypeName::from(COMMENT_TYPE), ObjectId(id))
        .await
    {
        Ok(obj) => obj,
        Err(ferropress_core::error::CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let links = |field: &'static str| async move {
        let found = run
            .state
            .store
            .get_links(&Edge {
                type_name: TypeName::from(COMMENT_TYPE),
                id: ObjectId(id),
                field: field.to_owned(),
            })
            .await?;
        Ok::<Vec<u64>, AdminError>(found.into_iter().map(|(id, _)| id.0).collect())
    };
    let author = links("author").await?;
    let on = match (links("post").await?.first(), links("page").await?.first()) {
        (Some(post), _) => Some((Kind::Post, *post)),
        (None, Some(page)) => Some((Kind::Page, *page)),
        (None, None) => None,
    };
    let status = str_field(&obj, "status").unwrap_or_default();
    let mut h = Hasher::new(KIND);
    for field in [
        "author_name",
        "author_email",
        "author_url",
        "author_ip",
        "body",
    ] {
        h.str(&str_field(&obj, field).unwrap_or_default());
    }
    h.str(&status).u64(author.first().copied().unwrap_or(0));
    Ok(Some(Current {
        stamp: h.finish(),
        status,
        on,
    }))
}

async fn current_stamp(run: &Run<'_>, id: u64) -> Result<String, AdminError> {
    Ok(current(run, id).await?.ok_or(AdminError::NotFound)?.stamp)
}

/// Move a comment from `from` to `to` through the moderation actions (a comment in
/// spam or the trash is restored first).
async fn move_status(
    run: &Run<'_>,
    id: u64,
    from: &str,
    to: CommentStatus,
) -> Result<(), AdminError> {
    let mut now = from.to_owned();
    // Restore, then at most one more move.
    for _ in 0..3 {
        if now == to.as_str() {
            return Ok(());
        }
        let action = match (now.as_str(), to) {
            ("spam" | "trash", _) => Action::Restore,
            (_, CommentStatus::Approved) => Action::Approve,
            (_, CommentStatus::Pending) => Action::Unapprove,
            (_, CommentStatus::Spam) => Action::Spam,
            (_, CommentStatus::Trash) => Action::Trash,
        };
        now = moderate(run.state, run.who, id, action)
            .await?
            .status
            .to_owned();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: u64, parent: u64) -> Comment {
        Comment {
            id,
            parent,
            ..Comment::default()
        }
    }

    #[test]
    fn replies_come_after_their_parents() {
        let cs = vec![comment(3, 2), comment(2, 1), comment(1, 0), comment(4, 99)];
        let order: Vec<u64> = parents_first(&cs).iter().map(|c| c.id).collect();
        assert_eq!(order, vec![1, 4, 2, 3]);
    }

    #[test]
    fn statuses_map() {
        assert_eq!(status_of("1"), CommentStatus::Approved);
        assert_eq!(status_of("0"), CommentStatus::Pending);
        assert_eq!(status_of("spam"), CommentStatus::Spam);
        assert_eq!(status_of("trash"), CommentStatus::Trash);
    }

    #[test]
    fn an_empty_name_is_anonymous() {
        assert_eq!(display_name("  "), ANONYMOUS);
        assert_eq!(display_name("Ann &amp; Bob"), "Ann & Bob");
    }
}
