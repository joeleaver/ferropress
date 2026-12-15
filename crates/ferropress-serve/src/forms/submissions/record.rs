//! A stored submission as the inbox reads it, and the verdicts and marks it can take.

use ferropress_core::value::{Object, ObjectId, Value};

use super::super::FormError;

/// What intake decided about a submission (`docs/design/forms.md`, 2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Passed every check.
    Ok,
    /// A weak signal: its actions wait (`held`) unless they run for suspect ones.
    Suspect,
    /// A failed check (the honeypot): kept 7 days, actions never run.
    Spam,
}

impl Verdict {
    /// The stored value.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Suspect => "suspect",
            Verdict::Spam => "spam",
        }
    }

    /// The verdict a stored value names.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Verdict::Ok),
            "suspect" => Some(Verdict::Suspect),
            "spam" => Some(Verdict::Spam),
            _ => None,
        }
    }
}

/// What an owner can mark submissions as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Read,
    Unread,
    /// The verdict becomes `spam`; its deliveries are left as they are.
    Spam,
    /// The verdict becomes `ok`, and every `held` delivery turns `pending`, so the actions
    /// that were skipped for it run.
    NotSpam,
}

/// One stored submission. `values` are what the visitor posted (normalized by intake),
/// keyed by field name: personal data, never logged.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmissionRecord {
    pub id: ObjectId,
    pub uuid: String,
    /// The form it was posted to.
    pub form_uuid: String,
    /// The version of the form's definition it was validated against.
    pub definition_version: u32,
    /// Epoch milliseconds.
    pub created_at: i64,
    pub verdict: Verdict,
    /// Why the verdict, and anything intake noticed (`no_ticket`, …).
    pub signals: Vec<String>,
    pub read: bool,
    pub values: serde_json::Map<String, serde_json::Value>,
    /// The path of the page it was posted from (empty when unknown).
    pub source_path: String,
}

/// A submission row's own fields, before its form and definition are resolved.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub id: ObjectId,
    pub uuid: String,
    pub created_at: i64,
    pub verdict: Verdict,
    pub signals: Vec<String>,
    pub read: bool,
    pub values: serde_json::Map<String, serde_json::Value>,
    pub source_path: String,
}

impl Row {
    /// Read a `FormSubmission` row; one the store didn't get from intake is a store
    /// error, not a panic.
    pub(super) fn from_object(row: &Object) -> Result<Self, FormError> {
        let corrupt = |field: &str| {
            FormError::Store(ferropress_core::CoreError::Store(format!(
                "FormSubmission #{}: `{field}` is missing or malformed",
                row.id.0
            )))
        };
        let string = |field: &str| match row.get(field) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(corrupt(field)),
        };
        let signals = match row.get("signals") {
            Some(Value::Json(j)) => {
                serde_json::from_value(j.clone()).map_err(|_| corrupt("signals"))?
            }
            None | Some(Value::Null) => Vec::new(),
            _ => return Err(corrupt("signals")),
        };
        let values = match row.get("values") {
            Some(Value::Json(serde_json::Value::Object(map))) => map.clone(),
            _ => return Err(corrupt("values")),
        };
        Ok(Self {
            id: row.id,
            uuid: string("uuid")?,
            created_at: row
                .get("created_at")
                .and_then(Value::as_datetime)
                .ok_or_else(|| corrupt("created_at"))?,
            verdict: Verdict::parse(&string("verdict")?).ok_or_else(|| corrupt("verdict"))?,
            signals,
            read: matches!(row.get("read"), Some(Value::Bool(true))),
            values,
            source_path: match row.get("source_path") {
                Some(Value::String(s)) => s.clone(),
                _ => String::new(),
            },
        })
    }

    /// Whether any of its values contains `needle` (already lower-cased), ignoring case.
    pub(super) fn contains(&self, needle: &str) -> bool {
        fn walk(value: &serde_json::Value, needle: &str) -> bool {
            match value {
                serde_json::Value::String(s) => s.to_lowercase().contains(needle),
                serde_json::Value::Number(n) => n.to_string().contains(needle),
                serde_json::Value::Array(items) => items.iter().any(|v| walk(v, needle)),
                serde_json::Value::Object(map) => map.values().any(|v| walk(v, needle)),
                serde_json::Value::Bool(_) | serde_json::Value::Null => false,
            }
        }
        self.values.values().any(|v| walk(v, needle))
    }
}
