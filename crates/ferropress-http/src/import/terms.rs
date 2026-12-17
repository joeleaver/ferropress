//! Terms: `category` → the `category` taxonomy, parents first so the hierarchy is kept;
//! `post_tag` → `tag`. A term whose slug its taxonomy already has is adopted. Terms of
//! other taxonomies are reported once per taxonomy (`nav_menu` terms become menus).

use std::collections::{BTreeMap, HashMap};

use ferropress_core::TERM_TYPE;
use ferropress_core::import_records::CATEGORY_ID_KIND;
use ferropress_import::content::plain_text;
use ferropress_import::report::{Level, Subject};

use super::ledger::{Did, Hasher, Plan};
use super::{Run, decode_slug, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::terms::service as terms;
use crate::admin::terms::{CreateTermRequest, ListTermsQuery, TermDto, UpdateTermRequest};

const KIND: &str = "term";

/// A term as the export has it, its taxonomy mapped.
#[derive(Debug, Clone)]
struct Source {
    taxonomy: &'static str,
    slug: String,
    name: String,
    description: String,
    parent_slug: String,
    wp_id: Option<u64>,
}

/// The Ferropress taxonomy a WordPress taxonomy maps to.
pub(super) fn taxonomy_of(wp: &str) -> Option<&'static str> {
    match wp {
        "category" => Some("category"),
        "post_tag" => Some("tag"),
        _ => None,
    }
}

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let sources = collect(run);
    for taxonomy in ["category", "tag"] {
        let mut existing = list(run, taxonomy).await?;
        let ordered = parents_first(sources.iter().filter(|s| s.taxonomy == taxonomy));
        for source in ordered {
            if run.stopped() {
                return Ok(());
            }
            import_one(run, source, &mut existing).await?;
            record_category_id(run, source).await?;
        }
    }
    Ok(())
}

/// Record which term a category's WordPress ID became, whatever this run did about the term
/// itself: the term's own record is keyed by its slug, and `/?cat=<id>` links need the ID.
async fn record_category_id(run: &mut Run<'_>, source: &Source) -> Result<(), AdminError> {
    let (Some(wp_id), "category") = (source.wp_id, source.taxonomy) else {
        return Ok(());
    };
    let Some(&term) = run.terms.get(&(source.taxonomy, source.slug.clone())) else {
        return Ok(());
    };
    run.ledger
        .save(
            run.state,
            CATEGORY_ID_KIND,
            &wp_id.to_string(),
            TERM_TYPE,
            term,
            "",
            "",
            false,
        )
        .await
}

async fn import_one(
    run: &mut Run<'_>,
    source: &Source,
    existing: &mut Vec<TermDto>,
) -> Result<(), AdminError> {
    let subject = Subject::new(
        format!("{} term", source.taxonomy),
        source.wp_id,
        &source.slug,
    );
    let id_key = format!("{}:{}", source.taxonomy, source.slug);
    let parent = if source.parent_slug.is_empty() {
        None
    } else {
        let found = run
            .terms
            .get(&(source.taxonomy, source.parent_slug.clone()))
            .copied();
        if found.is_none() {
            run.push(
                Level::Warning,
                "term_parent_missing",
                &subject,
                format!(
                    "its parent {:?} was not imported; it is a top-level term",
                    source.parent_slug
                ),
            );
        }
        found
    };
    let fingerprint = Hasher::new(KIND)
        .str(source.taxonomy)
        .str(&source.slug)
        .str(&source.name)
        .str(&source.description)
        .str(&source.parent_slug)
        .finish();
    let current = run
        .ledger
        .record(KIND, &id_key)
        .and_then(|r| existing.iter().find(|t| t.id == r.target_id))
        .map(stamp_of);
    let plan = run.ledger.plan(
        &mut run.report,
        &subject,
        KIND,
        &id_key,
        &fingerprint,
        current.as_deref(),
    );
    let (id, did, stamp, adopted) = match plan {
        Plan::Conflict => {
            // Still map it, so posts keep their terms.
            if let Some(r) = run.ledger.record(KIND, &id_key) {
                run.terms
                    .insert((source.taxonomy, source.slug.clone()), r.target_id);
            }
            return Ok(());
        }
        Plan::Keep { target, adopted } => {
            let did = if adopted {
                Did::Adopted
            } else {
                Did::Unchanged
            };
            // The recorded stamp, not the current one: an edit made in Ferropress since
            // stays an edit (a later change in the export is then a conflict).
            (
                target,
                did,
                run.ledger.recorded_stamp(KIND, &id_key),
                adopted,
            )
        }
        Plan::Create => {
            if let Some(t) = existing.iter().find(|t| t.slug == source.slug) {
                (t.id, Did::Adopted, stamp_of(t), true)
            } else if run.ledger.dry_run() {
                (run.placeholder(), Did::Created, String::new(), false)
            } else {
                let made = terms::create(
                    run.state,
                    run.who,
                    &CreateTermRequest {
                        taxonomy: source.taxonomy.to_owned(),
                        name: source.name.clone(),
                        slug: Some(source.slug.clone()),
                        description: source.description.clone(),
                        parent,
                    },
                )
                .await;
                match made {
                    Ok(t) => {
                        let dto = refreshed(existing, &t, &source.description);
                        (t.id, Did::Created, stamp_of(&dto), false)
                    }
                    Err(e) => return failed(run, &subject, e),
                }
            }
        }
        Plan::Update { target } => {
            if run.ledger.dry_run() {
                (target, Did::Updated, String::new(), false)
            } else {
                let made = terms::update(
                    run.state,
                    run.who,
                    target,
                    &UpdateTermRequest {
                        name: source.name.clone(),
                        slug: Some(source.slug.clone()),
                        description: source.description.clone(),
                        parent,
                        expected_rev: None,
                    },
                )
                .await;
                match made {
                    Ok(t) => {
                        let dto = refreshed(existing, &t, &source.description);
                        (t.id, Did::Updated, stamp_of(&dto), false)
                    }
                    Err(e) => {
                        // Still mapped as it stands, so posts keep their terms.
                        run.terms
                            .insert((source.taxonomy, source.slug.clone()), target);
                        return failed(run, &subject, e);
                    }
                }
            }
        }
    };
    run.ledger.count(KIND, did);
    run.ledger
        .save(
            run.state,
            KIND,
            &id_key,
            TERM_TYPE,
            id,
            &fingerprint,
            &stamp,
            adopted,
        )
        .await?;
    run.terms.insert((source.taxonomy, source.slug.clone()), id);
    Ok(())
}

fn failed(run: &mut Run<'_>, subject: &Subject, e: AdminError) -> Result<(), AdminError> {
    if is_fatal(&e) {
        return Err(e);
    }
    run.push(
        Level::Error,
        "term_failed",
        subject,
        format!("not imported: {}", describe(&e)),
    );
    run.ledger.count(KIND, Did::Failed);
    Ok(())
}

/// Record `written` in the known terms (replacing its old row) and answer its row.
fn refreshed(
    existing: &mut Vec<TermDto>,
    written: &crate::admin::terms::TermRef,
    description: &str,
) -> TermDto {
    existing.retain(|t| t.id != written.id);
    let dto = TermDto {
        id: written.id,
        slug: written.slug.clone(),
        name: written.name.clone(),
        description: description.to_owned(),
        parent: written.parent,
        depth: 0,
        count: 0,
        rev: written.rev,
    };
    existing.push(dto.clone());
    dto
}

/// The stamp of a term as it stands: what an editor can change on it.
fn stamp_of(t: &TermDto) -> String {
    Hasher::new(KIND)
        .str(&t.slug)
        .str(&t.name)
        .str(&t.description)
        .opt_i64(t.parent.map(|p| p as i64))
        .finish()
}

async fn list(run: &Run<'_>, taxonomy: &str) -> Result<Vec<TermDto>, AdminError> {
    let query: ListTermsQuery =
        serde_json::from_value(serde_json::json!({ "taxonomy": taxonomy, "counts": 0 }))
            .expect("a terms query from literal fields");
    Ok(terms::list(run.state, run.who, &query).await?.terms)
}

/// Every category and tag the export names, from its term list and from the items
/// (an export of some posts lists only the terms they use, in the items), and a
/// `taxonomy_skipped` finding per other taxonomy.
fn collect(run: &mut Run<'_>) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen: HashMap<(&'static str, String), ()> = HashMap::new();
    for term in &run.export.terms {
        let Some(taxonomy) = taxonomy_of(&term.taxonomy) else {
            if term.taxonomy != "nav_menu" {
                *skipped.entry(term.taxonomy.clone()).or_default() += 1;
            }
            continue;
        };
        let slug = decode_slug(&term.slug);
        if slug.is_empty() || seen.insert((taxonomy, slug.clone()), ()).is_some() {
            continue;
        }
        out.push(Source {
            taxonomy,
            name: name_or_slug(&term.name, &slug),
            slug,
            description: plain_text(&term.description),
            parent_slug: decode_slug(&term.parent_slug),
            wp_id: term.id,
        });
    }
    for item in run
        .export
        .items
        .iter()
        .filter(|i| matches!(i.post_type.as_str(), "post" | "page"))
    {
        for t in &item.terms {
            let Some(taxonomy) = taxonomy_of(&t.domain) else {
                if t.domain != "nav_menu"
                    && !run.export.terms.iter().any(|x| x.taxonomy == t.domain)
                {
                    skipped.entry(t.domain.clone()).or_default();
                }
                continue;
            };
            let slug = decode_slug(&t.slug);
            if slug.is_empty() || seen.insert((taxonomy, slug.clone()), ()).is_some() {
                continue;
            }
            out.push(Source {
                taxonomy,
                name: name_or_slug(&t.name, &slug),
                slug,
                description: String::new(),
                parent_slug: String::new(),
                wp_id: None,
            });
        }
    }
    for (taxonomy, n) in skipped {
        let msg = if n == 0 {
            "a taxonomy Ferropress does not have; its terms on posts are not imported".to_owned()
        } else {
            format!("{n} term(s) of a taxonomy Ferropress does not have; not imported")
        };
        run.report.push(
            Level::Warning,
            "taxonomy_skipped",
            Subject::new("taxonomy", None, &taxonomy),
            msg,
        );
        for _ in 0..n {
            run.ledger.count(KIND, Did::Skipped);
        }
    }
    out
}

fn name_or_slug(name: &str, slug: &str) -> String {
    let name = plain_text(name);
    if name.trim().is_empty() {
        slug.to_owned()
    } else {
        name
    }
}

/// `terms` ordered so each comes after its parent (a parent missing from the export,
/// or a cycle, leaves the rest in export order).
fn parents_first<'s>(terms: impl Iterator<Item = &'s Source>) -> Vec<&'s Source> {
    let terms: Vec<&Source> = terms.collect();
    let mut placed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(terms.len());
    let mut left = terms;
    loop {
        let before = left.len();
        let (ready, rest): (Vec<&Source>, Vec<&Source>) = left
            .into_iter()
            .partition(|t| t.parent_slug.is_empty() || placed.contains(t.parent_slug.as_str()));
        for t in &ready {
            placed.insert(t.slug.as_str());
        }
        out.extend(ready);
        left = rest;
        if left.is_empty() || left.len() == before {
            break;
        }
        // Parents not in the export at all can never be placed: let them through.
        let known: std::collections::HashSet<&str> = left.iter().map(|t| t.slug.as_str()).collect();
        let (orphans, rest): (Vec<&Source>, Vec<&Source>) = left.into_iter().partition(|t| {
            !known.contains(t.parent_slug.as_str()) && !placed.contains(t.parent_slug.as_str())
        });
        for t in &orphans {
            placed.insert(t.slug.as_str());
        }
        out.extend(orphans);
        left = rest;
    }
    out.extend(left);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(slug: &str, parent: &str) -> Source {
        Source {
            taxonomy: "category",
            slug: slug.to_owned(),
            name: slug.to_owned(),
            description: String::new(),
            parent_slug: parent.to_owned(),
            wp_id: None,
        }
    }

    #[test]
    fn parents_come_first_and_orphans_and_cycles_still_come() {
        let terms = [
            src("c", "b"),
            src("b", "a"),
            src("a", ""),
            src("o", "gone"),
            src("x", "y"),
            src("y", "x"),
        ];
        let order: Vec<&str> = parents_first(terms.iter())
            .iter()
            .map(|t| t.slug.as_str())
            .collect();
        assert_eq!(order.len(), 6);
        let at = |s: &str| order.iter().position(|o| *o == s).unwrap();
        assert!(at("a") < at("b") && at("b") < at("c"));
        assert!(order.contains(&"o") && order.contains(&"x") && order.contains(&"y"));
    }
}
