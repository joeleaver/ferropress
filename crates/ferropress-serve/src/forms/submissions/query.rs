//! Finding, reading, marking and deleting submissions (module docs in `super`).

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::error::CoreError;
use ferropress_core::forms::{
    FORM_DEFINITION_TYPE, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, FORM_TYPE,
};
use ferropress_core::media_usage::WRITE_ATTEMPTS;
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::deliveries::{DeliveryRecord, deliveries_of};
use super::record::Row;
use super::{
    Mark, SEARCH_MAX, SUBMISSIONS_BATCH_MAX, SUBMISSIONS_PAGE_MAX, SubmissionRecord, Verdict,
};
use crate::forms::{FormError, StoredDefinition, get_form};

type Result<T> = std::result::Result<T, FormError>;

/// Which submissions: every condition given must hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubmissionFilter {
    /// Only this form's (its uuid).
    pub form: Option<String>,
    pub verdict: Option<Verdict>,
    pub read: Option<bool>,
    /// Posted at or after this time (epoch milliseconds).
    pub from: Option<i64>,
    /// Posted before this time (epoch milliseconds).
    pub to: Option<i64>,
}

/// A [`SubmissionFilter`], and optionally a value to find in them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubmissionQuery {
    pub filter: SubmissionFilter,
    /// Only submissions with a value containing this text, ignoring case (an email
    /// address, for a data subject's access or erasure request).
    pub contains: Option<String>,
}

/// One page of submissions, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmissionPage {
    pub items: Vec<SubmissionRecord>,
    /// What to pass for the next page; `None` on the last.
    pub next_cursor: Option<String>,
}

/// One column of a form's list or export.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Column {
    /// The field name the values are stored under.
    pub name: String,
    /// Its label: the current one, or for an earlier field the last it had.
    pub label: String,
    /// Only older versions of the form had it.
    pub earlier: bool,
}

/// How many submissions a form holds, by what the Forms screen shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct SubmissionCounts {
    pub total: usize,
    pub unread: usize,
    pub suspect: usize,
    pub spam: usize,
}

impl SubmissionQuery {
    /// The query's search text, trimmed and lower-cased; refused when it is empty or
    /// too long to be a value someone typed.
    fn needle(&self) -> Result<Option<String>> {
        let Some(text) = &self.contains else {
            return Ok(None);
        };
        let text = text.trim();
        if text.is_empty() {
            return Err(FormError::Invalid("give a value to find".to_owned()));
        }
        let chars = text.chars().count();
        if chars > SEARCH_MAX {
            return Err(FormError::Invalid(format!(
                "the value to find is {chars} characters; the most is {SEARCH_MAX}"
            )));
        }
        Ok(Some(text.to_lowercase()))
    }

    fn keeps(&self, row: &Row, needle: Option<&str>) -> bool {
        let f = &self.filter;
        f.verdict.is_none_or(|v| v == row.verdict)
            && f.read.is_none_or(|r| r == row.read)
            && f.from.is_none_or(|t| row.created_at >= t)
            && f.to.is_none_or(|t| row.created_at < t)
            && needle.is_none_or(|n| row.contains(n))
    }
}

fn type_name(name: &str) -> TypeName {
    TypeName::from(name)
}

fn edge(type_: &str, id: ObjectId, field: &str) -> Edge {
    Edge {
        type_name: type_name(type_),
        id,
        field: field.to_owned(),
    }
}

/// Every submission the query matches, newest first.
async fn matching_rows(store: &dyn RhypeStore, query: &SubmissionQuery) -> Result<Vec<Row>> {
    let needle = query.needle()?;
    let objects = match &query.filter.form {
        Some(uuid) => {
            let form = get_form(store, uuid).await?;
            let ids: Vec<ObjectId> = store
                .get_links(&edge(FORM_TYPE, form.id, "submissions"))
                .await?
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            store
                .get_many(&type_name(FORM_SUBMISSION_TYPE), &ids)
                .await?
        }
        None => store.scan(&type_name(FORM_SUBMISSION_TYPE)).await?,
    };
    let mut rows = Vec::with_capacity(objects.len());
    for object in &objects {
        let row = Row::from_object(object)?;
        if query.keeps(&row, needle.as_deref()) {
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    Ok(rows)
}

/// The id of the one row each of `ids` links to through `field`.
async fn single_links(
    store: &dyn RhypeStore,
    ids: &[ObjectId],
    field: &str,
) -> Result<Vec<Option<ObjectId>>> {
    Ok(store
        .get_links_many(&type_name(FORM_SUBMISSION_TYPE), ids, field)
        .await?
        .into_iter()
        .map(|links| links.into_iter().next())
        .collect())
}

/// `rows` with their forms and definition versions.
async fn resolve(store: &dyn RhypeStore, rows: Vec<Row>) -> Result<Vec<SubmissionRecord>> {
    let ids: Vec<ObjectId> = rows.iter().map(|r| r.id).collect();
    let forms = single_links(store, &ids, "form").await?;
    let definitions = single_links(store, &ids, "definition").await?;
    let wanted = |links: &[Option<ObjectId>]| -> Vec<ObjectId> {
        links
            .iter()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let form_uuids: BTreeMap<ObjectId, String> = store
        .get_many(&type_name(FORM_TYPE), &wanted(&forms))
        .await?
        .into_iter()
        .filter_map(|o| match o.get("uuid") {
            Some(Value::String(s)) => Some((o.id, s.clone())),
            _ => None,
        })
        .collect();
    let versions: BTreeMap<ObjectId, u32> = store
        .get_many(&type_name(FORM_DEFINITION_TYPE), &wanted(&definitions))
        .await?
        .into_iter()
        .filter_map(|o| match o.get("version") {
            Some(Value::U32(v)) => Some((o.id, *v)),
            _ => None,
        })
        .collect();
    rows.into_iter()
        .zip(forms.into_iter().zip(definitions))
        .map(|(row, (form, definition))| {
            let corrupt = || {
                FormError::Store(CoreError::Store(format!(
                    "FormSubmission #{}: its form or definition is missing",
                    row.id.0
                )))
            };
            let form_uuid = form.and_then(|f| form_uuids.get(&f)).ok_or_else(corrupt)?;
            let version = definition
                .and_then(|d| versions.get(&d))
                .ok_or_else(corrupt)?;
            Ok(SubmissionRecord {
                id: row.id,
                uuid: row.uuid,
                form_uuid: form_uuid.clone(),
                definition_version: *version,
                created_at: row.created_at,
                verdict: row.verdict,
                signals: row.signals,
                read: row.read,
                values: row.values,
                source_path: row.source_path,
            })
        })
        .collect()
}

/// The cursor after `row`: its time and id, which order the list.
fn cursor_of(row: &Row) -> String {
    format!("{}.{}", row.created_at, row.id.0)
}

fn parse_cursor(cursor: &str) -> Result<(i64, ObjectId)> {
    cursor
        .split_once('.')
        .and_then(|(at, id)| Some((at.parse().ok()?, ObjectId(id.parse().ok()?))))
        .ok_or_else(|| FormError::Invalid(format!("not a submissions cursor: {cursor:?}")))
}

/// Check a page size: 1 to [`SUBMISSIONS_PAGE_MAX`].
pub(super) fn check_limit(limit: usize) -> Result<usize> {
    if (1..=SUBMISSIONS_PAGE_MAX).contains(&limit) {
        Ok(limit)
    } else {
        Err(FormError::Invalid(format!(
            "a page is 1 to {SUBMISSIONS_PAGE_MAX} submissions"
        )))
    }
}

/// The rows of one page of `query`, after `cursor`, and the cursor after it.
pub(super) async fn page_rows(
    store: &dyn RhypeStore,
    query: &SubmissionQuery,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<(Vec<Row>, Option<String>)> {
    let limit = limit.map(check_limit).transpose()?;
    let after = cursor.map(parse_cursor).transpose()?;
    let mut rows = matching_rows(store, query).await?;
    if let Some((at, id)) = after {
        rows.retain(|r| (r.created_at, r.id) < (at, id));
    }
    let next = match limit {
        Some(limit) if rows.len() > limit => {
            rows.truncate(limit);
            rows.last().map(cursor_of)
        }
        _ => None,
    };
    Ok((rows, next))
}

/// One page of the submissions `query` matches, newest first: at most `limit`
/// (1 to [`SUBMISSIONS_PAGE_MAX`]), after `cursor` (from the page before).
pub async fn list_submissions(
    store: &dyn RhypeStore,
    query: &SubmissionQuery,
    cursor: Option<&str>,
    limit: usize,
) -> Result<SubmissionPage> {
    let (rows, next_cursor) = page_rows(store, query, cursor, Some(limit)).await?;
    Ok(SubmissionPage {
        items: resolve(store, rows).await?,
        next_cursor,
    })
}

pub(super) async fn resolve_rows(
    store: &dyn RhypeStore,
    rows: Vec<Row>,
) -> Result<Vec<SubmissionRecord>> {
    resolve(store, rows).await
}

async fn find_row(store: &dyn RhypeStore, uuid: &str) -> Result<Object> {
    store
        .filter(FilterSpec {
            type_name: type_name(FORM_SUBMISSION_TYPE),
            field: "uuid".to_owned(),
            op: Compare::Eq,
            value: Value::String(uuid.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| FormError::NotFound(format!("submission {uuid}")))
}

/// One submission as the inbox opens it: with the definition it was validated against
/// (its labels as the visitor saw them) and its deliveries.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmissionDetail {
    pub record: SubmissionRecord,
    pub definition: StoredDefinition,
    pub deliveries: Vec<DeliveryRecord>,
}

/// Submission `uuid`, with its own definition and its deliveries.
pub async fn get_submission(store: &dyn RhypeStore, uuid: &str) -> Result<SubmissionDetail> {
    let row = Row::from_object(&find_row(store, uuid).await?)?;
    let deliveries = deliveries_of(store, row.id).await?;
    let record = resolve(store, vec![row])
        .await?
        .pop()
        .ok_or_else(|| FormError::NotFound(format!("submission {uuid}")))?;
    let definition =
        crate::forms::definition(store, &record.form_uuid, record.definition_version).await?;
    Ok(SubmissionDetail {
        record,
        definition,
        deliveries,
    })
}

/// The rows `uuids` name, each once; refused (naming it) when one names nothing, or
/// when there are more than [`SUBMISSIONS_BATCH_MAX`].
async fn named_rows(store: &dyn RhypeStore, uuids: &[String]) -> Result<Vec<Row>> {
    if uuids.is_empty() {
        return Err(FormError::Invalid(
            "name at least one submission".to_owned(),
        ));
    }
    let unique: BTreeSet<&String> = uuids.iter().collect();
    if unique.len() > SUBMISSIONS_BATCH_MAX {
        return Err(FormError::Invalid(format!(
            "{} submissions named; the most at once is {SUBMISSIONS_BATCH_MAX}",
            unique.len()
        )));
    }
    let mut rows = Vec::with_capacity(unique.len());
    for uuid in unique {
        rows.push(Row::from_object(&find_row(store, uuid).await?)?);
    }
    Ok(rows)
}

/// Mark the submissions `uuids` name (all or none: one that names nothing refuses the
/// call). Answers how many changed. Marking one not spam turns its `held` deliveries
/// `pending`, due at `now`, in the same transaction.
pub async fn mark_submissions(
    store: &dyn RhypeStore,
    uuids: &[String],
    mark: Mark,
    now: i64,
) -> Result<usize> {
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        let rows = named_rows(store, uuids).await?;
        let mut txn = Transaction::new();
        let mut changed = 0;
        for row in &rows {
            let patch = match mark {
                Mark::Read | Mark::Unread => {
                    let read = mark == Mark::Read;
                    if row.read == read {
                        continue;
                    }
                    FieldMap::from([("read".to_owned(), Value::Bool(read))])
                }
                Mark::Spam if row.verdict == Verdict::Spam => continue,
                Mark::Spam => verdict_patch(Verdict::Spam),
                Mark::NotSpam => {
                    stage_release(store, &mut txn, row.id, now).await?;
                    if row.verdict == Verdict::Ok {
                        continue;
                    }
                    verdict_patch(Verdict::Ok)
                }
            };
            txn.update(FORM_SUBMISSION_TYPE, row.id, patch);
            changed += 1;
        }
        if txn.is_empty() {
            return Ok(changed);
        }
        match store.transaction(txn).await {
            Ok(_) => return Ok(changed),
            // A held delivery moved since it was read: read them all again.
            Err(e @ CoreError::Conflict(_)) => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(FormError::Store(last.unwrap_or(CoreError::Conflict(
        ferropress_core::txn::Conflict::Guard { op: 0 },
    ))))
}

fn verdict_patch(verdict: Verdict) -> FieldMap {
    FieldMap::from([(
        "verdict".to_owned(),
        Value::String(verdict.as_str().to_owned()),
    )])
}

/// Stage turning submission `id`'s `held` deliveries `pending`, due at `now`. Each is
/// guarded on still being `held`, so a delivery the worker or an owner moved since is
/// not touched (the commit fails, and the caller may try again).
async fn stage_release(
    store: &dyn RhypeStore,
    txn: &mut Transaction,
    id: ObjectId,
    now: i64,
) -> Result<()> {
    let ids: Vec<ObjectId> = store
        .get_links(&edge(FORM_SUBMISSION_TYPE, id, "deliveries"))
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    for delivery in store.get_many(&type_name(FORM_DELIVERY_TYPE), &ids).await? {
        if matches!(delivery.get("state"), Some(Value::String(s)) if s == "held") {
            txn.update_if(
                FORM_DELIVERY_TYPE,
                delivery.id,
                FieldMap::from([
                    ("state".to_owned(), Value::String("pending".to_owned())),
                    ("next_attempt_at".to_owned(), Value::DateTime(now)),
                    ("updated_at".to_owned(), Value::DateTime(now)),
                ]),
                Guard::field_eq("state", GuardValue::String("held".to_owned())),
            );
        }
    }
    Ok(())
}

/// Delete `rows` for good, with their deliveries, in one transaction.
async fn delete_rows(store: &dyn RhypeStore, rows: &[Row]) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let mut txn = Transaction::new();
    for row in rows {
        txn.delete(FORM_SUBMISSION_TYPE, row.id);
    }
    store.transaction(txn).await?;
    Ok(rows.len())
}

/// Delete the submissions `uuids` name, for good, with their deliveries (all or none:
/// one that names nothing refuses the call). Answers how many were deleted.
pub async fn delete_submissions(store: &dyn RhypeStore, uuids: &[String]) -> Result<usize> {
    let rows = named_rows(store, uuids).await?;
    delete_rows(store, &rows).await
}

/// Delete every submission `query` matches, for good, with their deliveries, in batches
/// of [`SUBMISSIONS_BATCH_MAX`]. Answers how many were deleted.
pub async fn delete_matching(store: &dyn RhypeStore, query: &SubmissionQuery) -> Result<usize> {
    let rows = matching_rows(store, query).await?;
    let mut deleted = 0;
    for batch in rows.chunks(SUBMISSIONS_BATCH_MAX) {
        deleted += delete_rows(store, batch).await?;
    }
    Ok(deleted)
}

/// Every stored definition of form `uuid`, newest first.
async fn definitions_of(store: &dyn RhypeStore, uuid: &str) -> Result<Vec<StoredDefinition>> {
    let form = get_form(store, uuid).await?;
    let ids: Vec<ObjectId> = store
        .get_links(&edge(FORM_TYPE, form.id, "definitions"))
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut definitions = store
        .get_many(&type_name(FORM_DEFINITION_TYPE), &ids)
        .await?
        .iter()
        .map(StoredDefinition::from_object)
        .collect::<Result<Vec<_>>>()?;
    definitions.sort_by_key(|d| std::cmp::Reverse(d.version));
    Ok(definitions)
}

/// The columns form `uuid`'s list and export show: its current fields in order, then
/// every field only older versions had, newest version first, each labelled with the
/// last label it had.
pub async fn form_columns(store: &dyn RhypeStore, uuid: &str) -> Result<Vec<Column>> {
    let mut columns: Vec<Column> = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, definition) in definitions_of(store, uuid).await?.into_iter().enumerate() {
        for field in definition.fields {
            if seen.insert(field.name.clone()) {
                columns.push(Column {
                    name: field.name,
                    label: field.label,
                    earlier: i > 0,
                });
            }
        }
    }
    Ok(columns)
}

/// How many submissions form `uuid` holds: in all, unread, suspect and spam.
pub async fn submission_counts(store: &dyn RhypeStore, uuid: &str) -> Result<SubmissionCounts> {
    let query = SubmissionQuery {
        filter: SubmissionFilter {
            form: Some(uuid.to_owned()),
            ..SubmissionFilter::default()
        },
        contains: None,
    };
    let rows = matching_rows(store, &query).await?;
    Ok(SubmissionCounts {
        total: rows.len(),
        unread: rows.iter().filter(|r| !r.read).count(),
        suspect: rows
            .iter()
            .filter(|r| r.verdict == Verdict::Suspect)
            .count(),
        spam: rows.iter().filter(|r| r.verdict == Verdict::Spam).count(),
    })
}
