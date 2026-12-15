//! The startup sweep: give every existing media item its variants.
//!
//! Variants are made on upload, and on demand by the media route, but media uploaded before
//! variants existed has none until something asks. So each boot walks every `Media` row once,
//! in the background, and [`ensure`](super::MediaVariants::ensure)s it: an item whose variants
//! are all stored costs a few existence checks and is never read; a missing one is made. The
//! walk goes one item at a time, so it takes at most one of the pipeline's run slots and
//! leaves the other to visitors' requests.

use ferropress_core::MEDIA_TYPE;
use ferropress_core::value::{TypeName, Value};

use super::variants::{Ensured, MediaVariants};

/// What one sweep did, for its log line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepReport {
    /// Items walked.
    pub items: usize,
    /// Items that have every variant they should, made now or before.
    pub with_variants: usize,
    /// Items that get none (too small, not resizable, or marked).
    pub without_variants: usize,
    /// Items a store or blob fault stopped; the next boot, or the media route, tries again.
    pub failed: usize,
}

impl MediaVariants {
    /// Walk every media item and make the variants it lacks (see the module docs).
    pub async fn sweep(&self) -> SweepReport {
        let mut report = SweepReport::default();
        let rows = match self.store().scan(&TypeName::from(MEDIA_TYPE)).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "media variant sweep could not list the media");
                return report;
            }
        };
        for row in rows {
            let Some(Value::String(token)) = row.get("uuid") else {
                continue;
            };
            report.items += 1;
            match self.ensure(token).await {
                Ok(Ensured::Stored(_)) => report.with_variants += 1,
                Ok(Ensured::None | Ensured::Missing) => report.without_variants += 1,
                Err(e) => {
                    report.failed += 1;
                    tracing::warn!(media_token = %token, error = %e, "media variant sweep: item failed");
                }
            }
        }
        tracing::info!(
            items = report.items,
            with_variants = report.with_variants,
            without_variants = report.without_variants,
            failed = report.failed,
            "media variant sweep finished"
        );
        report
    }

    /// Run [`sweep`](Self::sweep) in the background: what the server does once at boot.
    pub fn sweep_in_background(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            this.sweep().await;
        });
    }
}
