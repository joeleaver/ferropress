//! Who made a redirect: Ferropress itself, when a post or page moved, or an
//! administrator, through the Redirects API. The two are treated differently by
//! content writes:
//!
//! * an **automatic** row only exists to forward a URL content left behind, so content
//!   that later takes that path again retires it, as it always has;
//! * a **manual** row is a site owner's decision, so content can't take its path:
//!   creating or moving a post or page onto it is refused until an administrator
//!   deletes the redirect. (Otherwise an Editor's draft at `/wp/sms-opt-in` would
//!   silently delete the owner's redirect from there and leave a 404, since a draft
//!   isn't served.)
//!
//! Stored as the `Redirect.manual` Bool ([`MANUAL_FIELD`]). The field was added after
//! rows already existed, and a row without it reads as automatic: every row made
//! before the Redirects API was made by a move.

use crate::value::{Object, Value};

/// The stored `Redirect` field that is `true` on a row an administrator made or edited
/// through the Redirects API. Absent or `false`: an automatic row.
pub const MANUAL_FIELD: &str = "manual";

/// Who made a redirect (see the module docs).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RedirectOrigin {
    /// Recorded when a post's slug, or a page's slug or parent, changed. Content
    /// that takes its path again retires it.
    #[default]
    Auto,
    /// Added, or last edited, by an administrator through the Redirects API.
    /// Content can't take its path while it exists.
    Manual,
}

impl RedirectOrigin {
    /// The origin of a stored `Redirect` row: [`Manual`](Self::Manual) only when its
    /// [`MANUAL_FIELD`] is `true`, so a row from before the field existed is automatic.
    pub fn of_row(row: &Object) -> Self {
        match row.get(MANUAL_FIELD) {
            Some(Value::Bool(true)) => RedirectOrigin::Manual,
            _ => RedirectOrigin::Auto,
        }
    }

    /// The value stored in [`MANUAL_FIELD`].
    pub fn stored(self) -> Value {
        Value::Bool(self == RedirectOrigin::Manual)
    }

    /// Whether an administrator made it.
    pub fn is_manual(self) -> bool {
        self == RedirectOrigin::Manual
    }

    /// How a list shows it.
    pub fn label(self) -> &'static str {
        match self {
            RedirectOrigin::Auto => "Automatic",
            RedirectOrigin::Manual => "Added by hand",
        }
    }

    /// A longer explanation, for a tooltip.
    pub fn description(self) -> &'static str {
        match self {
            RedirectOrigin::Auto => {
                "Recorded when a post or page moved. Content created at this path replaces it."
            }
            RedirectOrigin::Manual => {
                "Added by an administrator. No post or page can use this path until it is deleted."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{FieldMap, ObjectId, TypeName};

    fn row(manual: Option<Value>) -> Object {
        let mut fields = FieldMap::new();
        fields.insert("from_path".to_owned(), Value::String("/a".to_owned()));
        if let Some(v) = manual {
            fields.insert(MANUAL_FIELD.to_owned(), v);
        }
        Object {
            type_name: TypeName::from(crate::REDIRECT_TYPE),
            id: ObjectId(1),
            fields,
        }
    }

    #[test]
    fn a_row_without_the_field_is_automatic() {
        assert_eq!(RedirectOrigin::of_row(&row(None)), RedirectOrigin::Auto);
        assert_eq!(
            RedirectOrigin::of_row(&row(Some(Value::Bool(false)))),
            RedirectOrigin::Auto
        );
        assert_eq!(
            RedirectOrigin::of_row(&row(Some(Value::Bool(true)))),
            RedirectOrigin::Manual
        );
        assert_eq!(RedirectOrigin::default(), RedirectOrigin::Auto);
    }

    #[test]
    fn it_is_stored_and_sent_as_the_server_names_it() {
        for origin in [RedirectOrigin::Auto, RedirectOrigin::Manual] {
            let stored = row(Some(origin.stored()));
            assert_eq!(RedirectOrigin::of_row(&stored), origin);
        }
        assert_eq!(
            serde_json::to_value(RedirectOrigin::Manual).unwrap(),
            serde_json::json!("manual")
        );
        assert_eq!(
            serde_json::from_value::<RedirectOrigin>(serde_json::json!("auto")).unwrap(),
            RedirectOrigin::Auto
        );
    }
}
