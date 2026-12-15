//! Exporting submissions as CSV or JSON (`docs/design/forms.md`, 3.3), a page at a time.
//!
//! **CSV** is one form's: its columns are [`super::form_columns`] (current fields, then
//! earlier ones), after the submission's own time, verdict, read flag and source path.
//! Values are written as recorded: a multiple choice as its values joined by `; `, a
//! checkbox `yes` or `no`. Every cell that starts with `=`, `+`, `-`, `@`, a tab or a
//! carriage return is prefixed with `'`, so a spreadsheet never runs a visitor's text
//! as a formula.
//!
//! **JSON** may span forms (a find-by-value result): an array of submissions, each with
//! its fields under its own definition's labels.

use std::collections::BTreeMap;

use ferropress_core::store::RhypeStore;
use ferropress_core::value::datetime_to_rfc3339;

use super::query::{page_rows, resolve_rows};
use super::{SubmissionQuery, SubmissionRecord, form_columns};
use crate::forms::{FormError, definition};

type Result<T> = std::result::Result<T, FormError>;

/// What to export as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Csv,
    Json,
}

/// One page of an export.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportPage {
    /// The page's text. A CSV page after the first has no header row, so pages
    /// concatenated in order are one file; a JSON page is a whole array.
    pub content: String,
    /// How many submissions it holds.
    pub count: usize,
    /// What to pass for the next page; `None` on the last.
    pub next_cursor: Option<String>,
}

/// Export the submissions `query` matches, newest first: one page of at most `limit`
/// after `cursor`, or all of them when `limit` is `None`. CSV needs the query to name a
/// form (its columns are that form's).
pub async fn export_submissions(
    store: &dyn RhypeStore,
    query: &SubmissionQuery,
    format: ExportFormat,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<ExportPage> {
    let csv_form = match (format, &query.filter.form) {
        (ExportFormat::Csv, None) => {
            return Err(FormError::Invalid(
                "a CSV export is one form's (its fields are the columns): name a form, or \
                 export JSON"
                    .to_owned(),
            ));
        }
        (ExportFormat::Csv, Some(form)) => Some(form.clone()),
        (ExportFormat::Json, _) => None,
    };
    let (rows, next_cursor) = page_rows(store, query, cursor, limit).await?;
    let items = resolve_rows(store, rows).await?;
    let content = match csv_form {
        Some(form) => {
            let columns = form_columns(store, &form).await?;
            let mut out = String::new();
            if cursor.is_none() {
                let mut header: Vec<String> = ["Submitted", "Verdict", "Read", "Source"]
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect();
                header.extend(columns.iter().map(|c| {
                    if c.earlier {
                        format!("{} (earlier field)", c.label)
                    } else {
                        c.label.clone()
                    }
                }));
                push_row(&mut out, &header);
            }
            for item in &items {
                let mut row = vec![
                    datetime_to_rfc3339(item.created_at).unwrap_or_default(),
                    item.verdict.as_str().to_owned(),
                    if item.read { "yes" } else { "no" }.to_owned(),
                    item.source_path.clone(),
                ];
                row.extend(
                    columns
                        .iter()
                        .map(|c| item.values.get(&c.name).map(cell_text).unwrap_or_default()),
                );
                push_row(&mut out, &row);
            }
            out
        }
        None => json_page(store, &items).await?,
    };
    Ok(ExportPage {
        content,
        count: items.len(),
        next_cursor,
    })
}

/// A value as one CSV cell's text.
fn cell_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => if *b { "yes" } else { "no" }.to_owned(),
        serde_json::Value::Null => String::new(),
        serde_json::Value::Array(items) => {
            items.iter().map(cell_text).collect::<Vec<_>>().join("; ")
        }
        other => other.to_string(),
    }
}

/// Neutralize a cell a spreadsheet would read as a formula.
pub(super) fn defuse(cell: &str) -> String {
    match cell.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{cell}"),
        _ => cell.to_owned(),
    }
}

/// Append one CSV record (RFC 4180: every cell quoted, quotes doubled, CRLF).
fn push_row(out: &mut String, cells: &[String]) {
    let quoted: Vec<String> = cells
        .iter()
        .map(|c| format!("\"{}\"", defuse(c).replace('"', "\"\"")))
        .collect();
    out.push_str(&quoted.join(","));
    out.push_str("\r\n");
}

/// The JSON export of `items`: each with its fields, in its own definition's order and
/// under its labels.
async fn json_page(store: &dyn RhypeStore, items: &[SubmissionRecord]) -> Result<String> {
    let mut definitions = BTreeMap::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let key = (item.form_uuid.clone(), item.definition_version);
        if !definitions.contains_key(&key) {
            let def = definition(store, &item.form_uuid, item.definition_version).await?;
            definitions.insert(key.clone(), def);
        }
        let fields: Vec<serde_json::Value> = definitions[&key]
            .fields
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "label": f.label,
                    "value": item.values.get(&f.name).cloned().unwrap_or(serde_json::Value::Null),
                })
            })
            .collect();
        out.push(serde_json::json!({
            "uuid": item.uuid,
            "form": item.form_uuid,
            "definition_version": item.definition_version,
            "created_at": datetime_to_rfc3339(item.created_at),
            "verdict": item.verdict,
            "signals": item.signals,
            "read": item.read,
            "source_path": item.source_path,
            "fields": fields,
        }));
    }
    serde_json::to_string_pretty(&out)
        .map_err(|e| FormError::Store(ferropress_core::CoreError::from(e)))
}
