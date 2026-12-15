//! What a body's images need for their `srcset`s: each media item's variant source.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_core::{MEDIA_TYPE, VariantSource, variant_source};

use super::body::media_tokens;

/// The [`VariantSource`] of each media item a body shows that has variants, by token. An
/// item missing from it (no variants, no row, or a read that failed) keeps a plain `src`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct MediaSizes(HashMap<String, VariantSource>);

impl MediaSizes {
    /// The sources given, by token.
    #[cfg(test)]
    pub(crate) fn from_sources(sources: impl IntoIterator<Item = (String, VariantSource)>) -> Self {
        Self(sources.into_iter().collect())
    }

    /// The variant source of the media item `token`, if it has variants.
    pub(crate) fn get(&self, token: &str) -> Option<&VariantSource> {
        self.0.get(token)
    }

    /// Look up every media item the image placeholders in `bodies` (the renderer's raw
    /// output) name: one indexed read per distinct item, once per (re)render, before the
    /// result is cached. Best-effort, like the featured-image lookup: a failed read leaves
    /// that item out (logged), so it costs a `srcset`, never the page.
    pub(crate) async fn of_bodies<'a>(
        store: &Arc<dyn RhypeStore>,
        bodies: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut seen = HashSet::new();
        let mut sources = HashMap::new();
        for token in bodies.into_iter().flat_map(media_tokens) {
            if !seen.insert(token) {
                continue;
            }
            let found = store
                .filter(FilterSpec {
                    type_name: TypeName::from(MEDIA_TYPE),
                    field: "uuid".to_owned(),
                    op: Compare::Eq,
                    value: Value::String(token.to_owned()),
                    limit: Some(1),
                })
                .await;
            match found {
                Ok(rows) => {
                    if let Some(source) = rows.first().and_then(variant_source) {
                        sources.insert(token.to_owned(), source);
                    }
                }
                Err(e) => {
                    tracing::warn!(media_token = token, error = %e, "could not read a body image's media row; it gets no srcset");
                }
            }
        }
        Self(sources)
    }
}
