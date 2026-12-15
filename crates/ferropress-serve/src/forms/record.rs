//! A form as the service reads and writes it, and its stored definitions.

use ferropress_core::BlockTree;
use ferropress_core::forms::{DefinedField, FormSettings, FormStatus};
use ferropress_core::value::{Object, ObjectId, Value};

use super::FormError;

/// What an author writes: everything about a form except its actions and its place in
/// the trash.
#[derive(Debug, Clone, PartialEq)]
pub struct FormInput {
    pub title: String,
    pub status: FormStatus,
    /// The form's body: prose, layouts, fields and one submit button.
    pub body: BlockTree,
    pub settings: FormSettings,
}

/// A stored form.
#[derive(Debug, Clone, PartialEq)]
pub struct FormRecord {
    pub id: ObjectId,
    /// Its identity, in embeds and intake URLs. Never reused.
    pub uuid: String,
    pub title: String,
    pub status: FormStatus,
    pub body: BlockTree,
    pub settings: FormSettings,
    /// Its actions, as the actions service wrote them (`[]` until then).
    pub actions: serde_json::Value,
    /// The latest `FormDefinition`'s version.
    pub definition_version: u32,
    /// The save counter: what a save must name to overwrite it.
    pub rev: u64,
    /// Epoch milliseconds.
    pub created_at: i64,
    pub updated_at: i64,
    /// When it was put in the trash; `None` when it isn't there.
    pub trashed_at: Option<i64>,
}

impl FormRecord {
    /// Read a `Form` row. A row the service didn't write (a value missing or of the wrong
    /// shape) is a store error, not a panic.
    pub(super) fn from_object(row: &Object) -> Result<Self, FormError> {
        let corrupt = |field: &str| {
            FormError::Store(ferropress_core::CoreError::Store(format!(
                "Form #{}: `{field}` is missing or malformed",
                row.id.0
            )))
        };
        let string = |field: &str| match row.get(field) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(corrupt(field)),
        };
        let json = |field: &str| match row.get(field) {
            Some(Value::Json(j)) => Ok(j.clone()),
            _ => Err(corrupt(field)),
        };
        let time = |field: &str| row.get(field).and_then(Value::as_datetime);
        Ok(Self {
            id: row.id,
            uuid: string("uuid")?,
            title: string("title")?,
            status: FormStatus::parse(&string("status")?).ok_or_else(|| corrupt("status"))?,
            body: BlockTree::from_json_value(json("block_tree")?)
                .map_err(|_| corrupt("block_tree"))?,
            settings: FormSettings::from_json(json("settings")?)
                .map_err(|_| corrupt("settings"))?,
            actions: json("actions")?,
            definition_version: match row.get("definition_version") {
                Some(Value::U32(v)) => *v,
                _ => return Err(corrupt("definition_version")),
            },
            rev: match row.get("rev") {
                Some(Value::U64(v)) => *v,
                _ => return Err(corrupt("rev")),
            },
            created_at: time("created_at").ok_or_else(|| corrupt("created_at"))?,
            updated_at: time("updated_at").ok_or_else(|| corrupt("updated_at"))?,
            trashed_at: time("trashed_at"),
        })
    }

    /// How many actions it has.
    pub fn action_count(&self) -> usize {
        self.actions.as_array().map_or(0, Vec::len)
    }
}

/// One stored version of a form's fields.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDefinition {
    pub id: ObjectId,
    pub version: u32,
    /// The fields in document order, as the version recorded them.
    pub fields: Vec<DefinedField>,
    /// Epoch milliseconds.
    pub created_at: i64,
}

impl StoredDefinition {
    pub(super) fn from_object(row: &Object) -> Result<Self, FormError> {
        let corrupt = || {
            FormError::Store(ferropress_core::CoreError::Store(format!(
                "FormDefinition #{} is malformed",
                row.id.0
            )))
        };
        let version = match row.get("version") {
            Some(Value::U32(v)) => *v,
            _ => return Err(corrupt()),
        };
        let fields = match row.get("fields") {
            Some(Value::Json(j)) => serde_json::from_value(j.clone()).map_err(|_| corrupt())?,
            _ => return Err(corrupt()),
        };
        Ok(Self {
            id: row.id,
            version,
            fields,
            created_at: row
                .get("created_at")
                .and_then(Value::as_datetime)
                .ok_or_else(corrupt)?,
        })
    }
}
