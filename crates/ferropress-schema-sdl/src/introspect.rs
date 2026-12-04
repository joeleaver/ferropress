//! rhypedb-free introspection of the canonical schema, for crates that must not
//! name `rhypedb_schema` types (the dep-graph lint keeps rhypedb-schema here).
//!
//! Consumers today, all in the networked store adapter:
//!   * [`relation`] — the shape of one relation field (its target type, whether it
//!     is a virtual `@inverse`, and whether it declares edge fields). The
//!     networked adapter needs the target type to spell
//!     `.link(.field, Target.get(id))`, and the edge-field flag to know when a
//!     traversal cannot return what `get_links` must.
//!   * [`schema_mismatches`] — a line-level, per-type comparison between a
//!     server's live schema (as SDL) and the canonical one, so connecting to a
//!     server provisioned with a different schema fails with a readable diff.
//!   * [`field_kind`] / [`has_type`] — the declared kind of each field, so the
//!     adapter can enforce the engine's strict value-type check client-side (the
//!     text query language coerces literals by field type, which would otherwise
//!     silently accept values the embedded engine rejects).

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use rhypedb_schema::{FieldType, ScalarType, Schema, SchemaResult, TypeDef, emit_schema};

/// The shape of one relation field of the canonical schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationShape {
    /// The type the relation points at.
    pub target: String,
    /// `true` for a virtual `@inverse(...)` back-relation (read-only).
    pub inverse: bool,
    /// Whether the relation declares `{ ... }` edge fields.
    pub has_edge_fields: bool,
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
    Ok(Some(RelationShape {
        target: rel.target_type.clone(),
        inverse: fd.inverse().is_some(),
        has_edge_fields: !rel.edge_fields.is_empty(),
    }))
}

/// A scalar field's declared type, mirroring rhypedb's `ScalarType` one-to-one
/// (same variant names, so `{:?}` renders identically to the engine's own
/// type-mismatch messages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalarKind {
    String,
    U32,
    U64,
    I32,
    I64,
    F32,
    F64,
    Bool,
    DateTime,
    Bytes,
    Json,
}

impl ScalarKind {
    /// The type's name as the schema spells it (`String`, `U64`, ...), which is
    /// also how the engine's type-mismatch messages render it.
    pub fn name(self) -> &'static str {
        match self {
            ScalarKind::String => "String",
            ScalarKind::U32 => "U32",
            ScalarKind::U64 => "U64",
            ScalarKind::I32 => "I32",
            ScalarKind::I64 => "I64",
            ScalarKind::F32 => "F32",
            ScalarKind::F64 => "F64",
            ScalarKind::Bool => "Bool",
            ScalarKind::DateTime => "DateTime",
            ScalarKind::Bytes => "Bytes",
            ScalarKind::Json => "Json",
        }
    }
}

/// What kind of field `type.field` is in the canonical schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A scalar column of the given type.
    Scalar(ScalarKind),
    /// A relation (`inverse` = a virtual, read-only `@inverse` back-relation).
    Relation { inverse: bool },
    /// A `Vector<N>` field (engine-managed; never written directly).
    Vector,
}

/// Whether `type_name` is a type of the canonical schema.
pub fn has_type(type_name: &str) -> Result<bool, String> {
    Ok(canonical()?.get_type(type_name).is_some())
}

/// The kind of `type_name.field`, or `Ok(None)` when the type or field does not
/// exist. Errors only if the canonical SDL itself fails to parse.
pub fn field_kind(type_name: &str, field: &str) -> Result<Option<FieldKind>, String> {
    let schema = canonical()?;
    let Some(fd) = schema
        .get_type(type_name)
        .and_then(|td| td.get_field(field))
    else {
        return Ok(None);
    };
    Ok(Some(match &fd.field_type {
        FieldType::Scalar(st) => FieldKind::Scalar(scalar_kind(st)),
        FieldType::Relation(_) => FieldKind::Relation {
            inverse: fd.inverse().is_some(),
        },
        FieldType::Vector(_) => FieldKind::Vector,
    }))
}

/// The declared type of edge field `edge` on relation `type_name.field`, or
/// `Ok(None)` when the type, the field or the edge field does not exist, or the
/// field is not a relation. (Edge fields are always scalars.) Errors only if
/// the canonical SDL itself fails to parse.
pub fn edge_field_kind(
    type_name: &str,
    field: &str,
    edge: &str,
) -> Result<Option<ScalarKind>, String> {
    let schema = canonical()?;
    let Some(fd) = schema
        .get_type(type_name)
        .and_then(|td| td.get_field(field))
    else {
        return Ok(None);
    };
    let FieldType::Relation(rel) = &fd.field_type else {
        return Ok(None);
    };
    Ok(rel
        .edge_fields
        .iter()
        .find(|ef| ef.name == edge)
        .map(|ef| scalar_kind(&ef.scalar_type)))
}

fn scalar_kind(st: &ScalarType) -> ScalarKind {
    match st {
        ScalarType::String => ScalarKind::String,
        ScalarType::U32 => ScalarKind::U32,
        ScalarType::U64 => ScalarKind::U64,
        ScalarType::I32 => ScalarKind::I32,
        ScalarType::I64 => ScalarKind::I64,
        ScalarType::F32 => ScalarKind::F32,
        ScalarType::F64 => ScalarKind::F64,
        ScalarType::Bool => ScalarKind::Bool,
        ScalarType::DateTime => ScalarKind::DateTime,
        ScalarType::Bytes => ScalarKind::Bytes,
        ScalarType::Json => ScalarKind::Json,
    }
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
    fn a_scalar_kind_is_named_as_its_debug_form_renders_it() {
        use ScalarKind::*;
        for k in [
            String, U32, U64, I32, I64, F32, F64, Bool, DateTime, Bytes, Json,
        ] {
            assert_eq!(k.name(), format!("{k:?}"));
        }
    }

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
    fn relation_shape_reports_target_and_inverse() {
        let parent = relation("Page", "parent").expect("ok").expect("relation");
        assert_eq!(parent.target, "Page");
        assert!(!parent.inverse);

        let terms = relation("Post", "terms").expect("ok").expect("relation");
        assert_eq!(terms.target, "Term");
        assert!(!terms.inverse);

        let objects = relation("Term", "objects").expect("ok").expect("relation");
        assert!(objects.inverse);

        assert_eq!(relation("Post", "slug").expect("ok"), None);

        assert_eq!(
            field_kind("Post", "created_at").expect("ok"),
            Some(FieldKind::Scalar(ScalarKind::DateTime))
        );
        assert_eq!(
            field_kind("Page", "children").expect("ok"),
            Some(FieldKind::Relation { inverse: true })
        );
        assert_eq!(
            field_kind("Post", "search").expect("ok"),
            Some(FieldKind::Vector)
        );
        assert_eq!(field_kind("Post", "nope").expect("ok"), None);
        assert!(has_type("Post").expect("ok"));
        assert!(!has_type("Nope").expect("ok"));
        assert_eq!(relation("Nope", "x").expect("ok"), None);
    }
}
