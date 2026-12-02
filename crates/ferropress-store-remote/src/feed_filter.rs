//! The consumer's subscription filter, applied by the adapter on receipt.
//!
//! A remote feed's canary (see [`crate::canary`]) must see its own heartbeat
//! events on the subscription whatever the consumer asked for, so the wire
//! subscription is always unfiltered and the consumer's [`SubscribeFilter`]
//! is applied here, after heartbeats are taken out. That costs nothing for the
//! production subscribers (the regen loop and the hook bridge both subscribe to
//! every type), and it keeps one place deciding what reaches the consumer.
//!
//! `exclude_origin` is applied here too rather than left to rhypedb-client:
//! heartbeats must be recognised before any origin rule could drop them.

use ferropress_core::query::{Change, ChangeKind, SubscribeFilter};
use ferropress_core::value::{ObjectId, TypeName};

/// [`SubscribeFilter`] semantics, exactly as the embedded store's hub applies
/// them: every set criterion must match, an empty `kinds` admits every kind,
/// and an untagged change is never excluded by origin.
#[derive(Debug, Clone)]
pub(crate) struct ConsumerFilter {
    type_name: Option<TypeName>,
    object_id: Option<ObjectId>,
    kinds: Vec<ChangeKind>,
    exclude_origin: Option<u64>,
}

impl From<SubscribeFilter> for ConsumerFilter {
    fn from(f: SubscribeFilter) -> Self {
        Self {
            type_name: f.type_name,
            object_id: f.object_id,
            kinds: f.kinds,
            exclude_origin: f.exclude_origin,
        }
    }
}

impl ConsumerFilter {
    /// Whether the consumer subscribed to this change.
    pub(crate) fn admits(&self, c: &Change) -> bool {
        self.type_name.as_ref().is_none_or(|t| *t == c.type_name)
            && self.object_id.is_none_or(|id| id == c.object_id)
            && (self.kinds.is_empty() || self.kinds.contains(&c.kind))
            && !(self.exclude_origin.is_some() && c.origin == self.exclude_origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(type_name: &str, id: u64, kind: ChangeKind, origin: Option<u64>) -> Change {
        Change {
            version: 1,
            kind,
            type_name: TypeName::from(type_name),
            object_id: ObjectId(id),
            fields: None,
            origin,
        }
    }

    #[test]
    fn the_default_filter_admits_everything() {
        let f = ConsumerFilter::from(SubscribeFilter::default());
        assert!(f.admits(&change("Post", 1, ChangeKind::Create, None)));
        assert!(f.admits(&change("Setting", 9, ChangeKind::Delete, Some(7))));
    }

    #[test]
    fn every_set_criterion_must_match() {
        let f = ConsumerFilter::from(SubscribeFilter {
            type_name: Some(TypeName::from("Post")),
            object_id: Some(ObjectId(4)),
            kinds: vec![ChangeKind::Update, ChangeKind::Delete],
            exclude_origin: None,
        });
        assert!(f.admits(&change("Post", 4, ChangeKind::Update, None)));
        assert!(!f.admits(&change("Page", 4, ChangeKind::Update, None)));
        assert!(!f.admits(&change("Post", 5, ChangeKind::Update, None)));
        assert!(!f.admits(&change("Post", 4, ChangeKind::Create, None)));
    }

    #[test]
    fn exclude_origin_drops_only_that_origin() {
        let f = ConsumerFilter::from(SubscribeFilter {
            exclude_origin: Some(7),
            ..SubscribeFilter::default()
        });
        assert!(!f.admits(&change("Post", 1, ChangeKind::Create, Some(7))));
        assert!(f.admits(&change("Post", 1, ChangeKind::Create, Some(8))));
        assert!(f.admits(&change("Post", 1, ChangeKind::Create, None)));
    }
}
