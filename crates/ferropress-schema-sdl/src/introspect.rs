//! rhypedb-free introspection of the canonical schema, for crates that must not
//! name `rhypedb_schema` types (the dep-graph lint keeps rhypedb-schema here).
//!
//! Two consumers today, both in the networked store adapter:
//!   * [`relation`] — the shape of one relation field (its target type, whether it
//!     is a virtual `@inverse`, whether it declares edge fields, and which OTHER
//!     relation fields on the same source type point at the same target). The
//!     networked adapter needs the target type to spell `.link(Target.get(id))`,
//!     and the sibling list to know when rhypedb's query language cannot address
//!     the relation unambiguously (it resolves a link by target type alone).
//!   * [`schema_mismatches`] — a line-level, per-type comparison between a
//!     server's live schema (as SDL) and the canonical one, so connecting to a
//!     server provisioned with a different schema fails with a readable diff.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use rhypedb_schema::{FieldType, Schema, SchemaResult, TypeDef, emit_schema};

/// The shape of one relation field of the canonical schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationShape {
    /// The type the relation points at.
    pub target: String,
    /// `true` for a virtual `@inverse(...)` back-relation (read-only).
    pub inverse: bool,
    /// Whether the relation declares `{ ... }` edge fields.
    pub has_edge_fields: bool,
    /// The OTHER relation fields (forward or inverse) on the same source type
    /// whose target is the same type, sorted. Empty means the relation is the
    /// only one from its source type to its target type.
    pub same_target_siblings: Vec<String>,
}

/// The canonical schema, parsed once. The parse error (if the SDL constant were
/// ever broken) is kept as its message so it can be reported on every call
/// rather than panicking; `canonical_schema_parses_and_validates` guards it.
fn canonical() -> Result<&'static Schema, String> {
    static CANONICAL: OnceLock<Result<Schema, String>> = OnceLock::new();
    CANONICAL
        .get_or_init(|| crate::parsed_schema().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

/// The shape of relation field `type_name.field` in the canonical schema, or
/// `Ok(None)` when the type or field does not exist or the field is not a
/// relation. Errors only if the canonical SDL itself fails to parse.
pub fn relation(type_name: &str, field: &str) -> Result<Option<RelationShape>, String> {
    let schema = canonical()?;
    let Some(td) = schema.get_type(type_name) else {
        return Ok(None);
    };
    let Some(fd) = td.get_field(field) else {
        return Ok(None);
    };
    let FieldType::Relation(rel) = &fd.field_type else {
        return Ok(None);
    };
    let mut siblings: Vec<String> = td
        .fields
        .iter()
        .filter(|other| other.name != fd.name)
        .filter(|other| {
            matches!(&other.field_type, FieldType::Relation(o) if o.target_type == rel.target_type)
        })
        .map(|other| other.name.clone())
        .collect();
    siblings.sort();
    Ok(Some(RelationShape {
        target: rel.target_type.clone(),
        inverse: fd.inverse().is_some(),
        has_edge_fields: !rel.edge_fields.is_empty(),
        same_target_siblings: siblings,
    }))
}

/// Compare a server's live schema SDL against the canonical schema.
///
/// Both sides are parsed and re-emitted through rhypedb's canonical emitter
/// (types sorted, fields in declaration order, one field per line), so the
/// comparison is structural — whitespace, comments and type order never count.
/// Returns one human-readable line per difference (empty = identical):
///   * `type X: only on the server` / `type X: missing on the server`
///   * `type X: server has `<field line>`` / `type X: ferropress expects `<field line>``
///
/// Errors if `server_sdl` does not parse (its message is returned).
pub fn schema_mismatches(server_sdl: &str) -> SchemaResult<Vec<String>> {
    let ours = crate::parsed_schema()?;
    let theirs = rhypedb_schema::parser::parse_schema(server_sdl)?;
    Ok(diff_schemas(&ours, &theirs))
}

fn diff_schemas(ours: &Schema, theirs: &Schema) -> Vec<String> {
    let names: BTreeSet<&str> = ours.type_names().chain(theirs.type_names()).collect();
    let mut out = Vec::new();
    for name in names {
        match (ours.get_type(name), theirs.get_type(name)) {
            (Some(_), None) => out.push(format!("type {name}: missing on the server")),
            (None, Some(_)) => out.push(format!("type {name}: only on the server")),
            (Some(a), Some(b)) if a != b => {
                let before = out.len();
                let ours_lines = type_lines(a);
                let theirs_lines = type_lines(b);
                for line in theirs_lines.iter().filter(|l| !ours_lines.contains(l)) {
                    out.push(format!("type {name}: server has `{line}`"));
                }
                for line in ours_lines.iter().filter(|l| !theirs_lines.contains(l)) {
                    out.push(format!("type {name}: ferropress expects `{line}`"));
                }
                if out.len() == before {
                    // Same field lines, different order.
                    out.push(format!("type {name}: field order differs"));
                }
            }
            _ => {}
        }
    }
    out
}

/// The canonical field lines of one type (`emit_schema` over a one-type schema,
/// minus the `type X {` / `}` frame).
fn type_lines(td: &TypeDef) -> Vec<String> {
    let one = Schema {
        types: HashMap::from([(td.name.clone(), td.clone())]),
    };
    emit_schema(&one)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("type ") && *l != "}")
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_schema_has_no_mismatches() {
        // Re-emitted (different text, same structure) must compare equal.
        let emitted = emit_schema(&crate::parsed_schema().expect("parse"));
        assert_eq!(
            schema_mismatches(&emitted).expect("diff"),
            Vec::<String>::new()
        );
        assert_eq!(
            schema_mismatches(crate::SCHEMA_SDL).expect("diff"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn mismatches_name_the_type_and_field() {
        let altered = crate::SCHEMA_SDL
            .replace(
                "key: String @unique\n    value: String",
                "key: String @indexed\n    value: String",
            )
            .replace(
                "type Redirect {",
                "type Extra {\n    x: String\n}\n\ntype Redirect {",
            );
        let diffs = schema_mismatches(&altered).expect("diff");
        assert!(
            diffs.contains(&"type Extra: only on the server".to_owned()),
            "{diffs:?}"
        );
        assert!(
            diffs.contains(&"type Setting: server has `key: String @indexed`".to_owned()),
            "{diffs:?}"
        );
        assert!(
            diffs.contains(&"type Setting: ferropress expects `key: String @unique`".to_owned()),
            "{diffs:?}"
        );
    }

    #[test]
    fn relation_shape_reports_target_inverse_and_siblings() {
        let parent = relation("Page", "parent").expect("ok").expect("relation");
        assert_eq!(parent.target, "Page");
        assert!(!parent.inverse);
        assert_eq!(parent.same_target_siblings, vec!["children".to_owned()]);

        let terms = relation("Post", "terms").expect("ok").expect("relation");
        assert_eq!(terms.target, "Term");
        assert!(terms.same_target_siblings.is_empty());

        let objects = relation("Term", "objects").expect("ok").expect("relation");
        assert!(objects.inverse);

        assert_eq!(relation("Post", "slug").expect("ok"), None);
        assert_eq!(relation("Nope", "x").expect("ok"), None);
    }
}
