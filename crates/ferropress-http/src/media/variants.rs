//! Making and keeping each media item's responsive variants (`ferropress_core::media_variants`).
//!
//! Variants are generated **once** per original and stored in the blob store beside it;
//! the media route serves them from there like any other bytes. Three things ask for them,
//! all through [`MediaVariants::ensure`]:
//!   * an upload, in the background as soon as the item is stored, so the first visitor
//!     already finds them;
//!   * the media route, when a variant is asked for that isn't stored yet (an item uploaded
//!     before variants existed, or whose background run hasn't finished), so a page never
//!     waits on anything but that one item;
//!   * the startup sweep ([`super::sweep`]), which walks every item once per boot and fills
//!     in what is missing, so existing media gets variants without anyone re-uploading it.
//!
//! [`ensure`](MediaVariants::ensure) is idempotent (it makes only the widths not already
//! stored) and single-flight per item (callers asking for one item at once share one run).
//! Decoding is CPU- and memory-heavy, so runs are bounded: at most
//! [`MAX_CONCURRENT_RUNS`] at once across the process, each on a blocking thread, each
//! decode bounded by `ferropress-imaging`'s limits.
//!
//! An original that yields no variants for a reason in its bytes (an animation, bytes that
//! don't decode, a canvas over the limits) is marked with
//! [`MEDIA_META_NO_VARIANTS`](ferropress_core::MEDIA_META_NO_VARIANTS), so it is never
//! decoded again and pages rendered from then on list no `srcset` for it. A run also
//! corrects the item's recorded size when the original's header disagrees with it (an
//! upload from before the size was read upright, with its EXIF orientation applied), since
//! the `srcset` widths are measured against it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::{OnceCell, Semaphore};

use ferropress_core::error::CoreError;
use ferropress_core::ports::{BlobKey, BlobStore};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{
    MEDIA_META_NO_VARIANTS, MEDIA_TYPE, has_no_variants_mark, is_media_token, is_resizable_mime,
    media_variant_key, media_variant_prefix, variant_widths,
};
use ferropress_imaging::{ImagingError, make_variants, probe};

/// How many variant runs (a decode and its encodes) may run at once in this process. Each
/// may hold up to `ferropress_imaging::MAX_DECODE_ALLOC` of pixels, so this bounds the
/// pipeline's memory as well as its share of the CPU.
pub const MAX_CONCURRENT_RUNS: usize = 2;

/// What [`MediaVariants::ensure`] found or made for one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ensured {
    /// No `Media` row has that token.
    Missing,
    /// The item has no variants: a type the pipeline doesn't resize, an original too small
    /// or too large, or one marked as yielding none.
    None,
    /// Every one of these widths (narrowest first) is stored.
    Stored(Vec<u32>),
}

/// The variant generator. Cheap to clone (one shared state); one per process, held by the
/// [`AppState`](crate::AppState).
#[derive(Clone)]
pub struct MediaVariants {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<dyn RhypeStore>,
    blobs: Arc<dyn BlobStore>,
    runs: Semaphore,
    /// The run in flight for each item, by token; joined by every caller asking meanwhile.
    in_flight: Mutex<HashMap<String, Arc<OnceCell<Ensured>>>>,
}

impl MediaVariants {
    pub fn new(store: Arc<dyn RhypeStore>, blobs: Arc<dyn BlobStore>) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                blobs,
                runs: Semaphore::new(MAX_CONCURRENT_RUNS),
                in_flight: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Make sure every variant the media item `token` should have is stored, generating the
    /// missing ones; see the module docs. A store or blob fault is returned (nothing is
    /// marked for it: the next call tries again); a property of the bytes is not a fault.
    pub async fn ensure(&self, token: &str) -> Result<Ensured, CoreError> {
        if !is_media_token(token) {
            return Ok(Ensured::Missing);
        }
        let cell = {
            let mut in_flight = self.lock_in_flight();
            Arc::clone(in_flight.entry(token.to_owned()).or_default())
        };
        let result = cell.get_or_try_init(|| self.run(token)).await.cloned();
        // The run is over (done or failed): the next caller starts afresh, reading what this
        // one stored. Remove only this run's cell, never a newer one.
        let mut in_flight = self.lock_in_flight();
        if in_flight
            .get(token)
            .is_some_and(|current| Arc::ptr_eq(current, &cell))
        {
            in_flight.remove(token);
        }
        result
    }

    /// Start [`ensure`](Self::ensure) for `token` in the background, logging a fault: what an
    /// upload does, so its response never waits on the pipeline.
    pub fn ensure_in_background(&self, token: String) {
        let this = self.clone();
        tokio::spawn(async move {
            if let Err(e) = this.ensure(&token).await {
                tracing::warn!(media_token = %token, error = %e, "making media variants failed");
            }
        });
    }

    /// Remove every stored variant of the media item `token` (its original is gone).
    pub async fn remove(&self, token: &str) -> Result<(), CoreError> {
        self.inner
            .blobs
            .delete_prefix(&BlobKey(media_variant_prefix(token)))
            .await
    }

    /// The store the media rows are read from.
    pub(crate) fn store(&self) -> &dyn RhypeStore {
        self.inner.store.as_ref()
    }

    /// The `Media` row with this token, if any.
    pub(crate) async fn find(&self, token: &str) -> Result<Option<Object>, CoreError> {
        find_media(self.inner.store.as_ref(), token).await
    }

    fn lock_in_flight(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<OnceCell<Ensured>>>> {
        // A panic while holding this lock leaves only a map of cells, still consistent.
        self.inner
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// One run for `token`: read the row, then make what is missing.
    async fn run(&self, token: &str) -> Result<Ensured, CoreError> {
        let Some(media) = self.find(token).await? else {
            return Ok(Ensured::Missing);
        };
        if !resizable(&media) {
            return Ok(Ensured::None);
        }
        // What the row says the item has; when that is all stored, there is nothing to do
        // and the original is never read.
        let recorded = variant_widths(dim(&media, "width"), dim(&media, "height"));
        if !recorded.is_empty() && self.missing(token, &recorded).await?.is_empty() {
            return Ok(Ensured::Stored(recorded));
        }
        let _permit = self
            .inner
            .runs
            .acquire()
            .await
            .map_err(|e| CoreError::Unavailable(format!("variant runs closed: {e}")))?;
        self.generate(token, &media).await
    }

    /// Read the original, correct the row's size if its header disagrees, and make and store
    /// every missing variant. Holds a run permit.
    async fn generate(&self, token: &str, media: &Object) -> Result<Ensured, CoreError> {
        let blobs = &self.inner.blobs;
        let Some(Value::String(blob_key)) = media.get("blob_key") else {
            return Ok(Ensured::None);
        };
        let original = match blobs.get(&BlobKey(blob_key.clone())).await {
            Ok(bytes) => bytes,
            // The row's bytes are gone: nothing to make variants of, nothing to serve.
            Err(CoreError::NotFound { .. }) => return Ok(Ensured::None),
            Err(e) => return Err(e),
        };
        // Header only: cheap enough to read inline, unlike the decode below.
        let header = match probe(&original) {
            Ok(header) if !header.animated => header,
            Ok(_) => return self.mark_none(media, token, &ImagingError::Animated).await,
            Err(e) => return self.mark_none(media, token, &e).await,
        };
        if (header.width, header.height) != (dim(media, "width"), dim(media, "height")) {
            self.record_size(media.id, header.width, header.height)
                .await?;
        }
        let widths = variant_widths(header.width, header.height);
        if widths.is_empty() {
            return Ok(Ensured::None);
        }
        let missing = self.missing(token, &widths).await?;
        if missing.is_empty() {
            return Ok(Ensured::Stored(widths));
        }
        let made = tokio::task::spawn_blocking(move || make_variants(&original, &missing)).await;
        let variants = match made {
            Ok(Ok(variants)) => variants,
            Ok(Err(e)) => return self.mark_none(media, token, &e).await,
            // A decoder that panics on these bytes would panic on them every time: mark
            // the item like any other undecodable one, so it is never decoded again.
            Err(join) if join.is_panic() => {
                let why = ImagingError::Decode("the decoder panicked".to_owned());
                return self.mark_none(media, token, &why).await;
            }
            Err(join) => {
                return Err(CoreError::Unavailable(format!(
                    "variant run cancelled: {join}"
                )));
            }
        };
        for variant in variants {
            blobs
                .put(
                    &BlobKey(media_variant_key(token, variant.width)),
                    variant.bytes,
                )
                .await?;
        }
        // The item may have been deleted while its variants were being made; its delete
        // removed the variants stored by then, so remove these too rather than leave orphans.
        if self.find(token).await?.is_none() {
            self.remove(token).await?;
            return Ok(Ensured::Missing);
        }
        Ok(Ensured::Stored(widths))
    }

    /// The widths among `widths` with no stored variant of `token`.
    async fn missing(&self, token: &str, widths: &[u32]) -> Result<Vec<u32>, CoreError> {
        let mut missing = Vec::new();
        for &width in widths {
            if !self
                .inner
                .blobs
                .exists(&BlobKey(media_variant_key(token, width)))
                .await?
            {
                missing.push(width);
            }
        }
        Ok(missing)
    }

    /// Mark the item as yielding no variants, for `why` (a property of its bytes).
    async fn mark_none(
        &self,
        media: &Object,
        token: &str,
        why: &ImagingError,
    ) -> Result<Ensured, CoreError> {
        tracing::info!(media_token = %token, reason = %why, "media item gets no variants");
        let mut meta = match media.get("meta") {
            Some(Value::Json(serde_json::Value::Object(map))) => map.clone(),
            _ => serde_json::Map::new(),
        };
        meta.insert(
            MEDIA_META_NO_VARIANTS.to_owned(),
            serde_json::Value::Bool(true),
        );
        let mut patch = FieldMap::new();
        patch.insert(
            "meta".to_owned(),
            Value::Json(serde_json::Value::Object(meta)),
        );
        self.update(media.id, patch).await?;
        Ok(Ensured::None)
    }

    /// Record the item's displayed size as its original's header gives it.
    async fn record_size(&self, id: ObjectId, width: u32, height: u32) -> Result<(), CoreError> {
        let mut patch = FieldMap::new();
        patch.insert("width".to_owned(), Value::U32(width));
        patch.insert("height".to_owned(), Value::U32(height));
        self.update(id, patch).await
    }

    /// Patch the row, tolerating its deletion meanwhile (there is then nothing to record).
    async fn update(&self, id: ObjectId, patch: FieldMap) -> Result<(), CoreError> {
        match self
            .inner
            .store
            .update(&TypeName::from(MEDIA_TYPE), id, patch)
            .await
        {
            Ok(()) | Err(CoreError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

/// The `Media` row whose `uuid` is `token`, if any (`uuid` is `@unique`, indexed).
pub(crate) async fn find_media(
    store: &dyn RhypeStore,
    token: &str,
) -> Result<Option<Object>, CoreError> {
    let hits = store
        .filter(FilterSpec {
            type_name: TypeName::from(MEDIA_TYPE),
            field: "uuid".to_owned(),
            op: Compare::Eq,
            value: Value::String(token.to_owned()),
            limit: Some(1),
        })
        .await?;
    Ok(hits.into_iter().next())
}

/// Whether a run could give the item variants at all: a type the pipeline resizes, not
/// already marked as yielding none. (Its size is checked against the original's header.)
fn resizable(media: &Object) -> bool {
    matches!(media.get("mime_type"), Some(Value::String(m)) if is_resizable_mime(m))
        && !has_no_variants_mark(media)
}

/// A recorded dimension of the row, 0 when absent.
fn dim(media: &Object, field: &str) -> u32 {
    match media.get(field) {
        Some(Value::U32(n)) => *n,
        _ => 0,
    }
}
