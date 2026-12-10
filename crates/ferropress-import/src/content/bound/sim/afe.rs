//! The model of the tree builder's list of active formatting elements.
//!
//! The list holds formatting elements the tree builder has opened, with a marker
//! for each cell, caption, template, `applet`, `marquee` and `object` it opens.
//! A formatting element stays in the list after an end tag of another element
//! closes it (`</p>` in `<p><b>x</p>`), and the tree builder reopens it, as a
//! clone, before the next text or most start tags: such an element is a
//! *ghost*. While every marker in the list belongs to an element still open
//! (not [`Sim::stale_marker`]), the model keeps its ghosts by the marker they
//! follow, which is the marker of the topmost marker entry below the entry they
//! were (or none: [`Sim::base_ghosts`]), and by their name and attributes. Three
//! alike after one marker are as many as the list holds: before the tree builder
//! adds a fourth, it drops the earliest of them (the parser's "Noah's Ark"
//! clause). Reopened, they are entries again ([`super::Open::reopened`]), which
//! may stand for a clone or for an element left closed in the list, so when
//! they come off they are ghosts again, unless a tag clears the list back to
//! their marker.
//!
//! Once a marker may be stale, ghosts are counted for good, as many as there are
//! (see `super::super`).

use std::collections::HashMap;

use html5ever::tokenizer::Tag;
use html5ever::{LocalName, QualName};

use super::close::Ends;
use super::{Ns, Sim, is_special};

/// A formatting element's name and attributes, interned.
pub(super) type KeyId = usize;

/// Ghosts after one marker: how many of each name and attributes.
pub(super) type Ghosts = Vec<(KeyId, usize)>;

/// The most ghosts alike the tree builder keeps after one marker.
const ARK: usize = 3;

/// Interns formatting elements' names and attributes, as the list compares
/// them (the attributes in any order).
#[derive(Debug, Default)]
pub(super) struct Keys {
    ids: HashMap<(LocalName, Vec<(QualName, String)>), KeyId>,
    names: Vec<LocalName>,
}

impl Keys {
    /// The key of a start tag.
    pub(super) fn id(&mut self, tag: &Tag) -> KeyId {
        let mut attrs: Vec<(QualName, String)> = tag
            .attrs
            .iter()
            .map(|a| (a.name.clone(), a.value.to_string()))
            .collect();
        attrs.sort();
        let next = self.names.len();
        let id = *self.ids.entry((tag.name.clone(), attrs)).or_insert(next);
        if id == next {
            self.names.push(tag.name.clone());
        }
        id
    }

    fn name(&self, id: KeyId) -> &LocalName {
        &self.names[id]
    }
}

fn add(ghosts: &mut Ghosts, key: KeyId, n: usize) {
    match ghosts.iter_mut().find(|(k, _)| *k == key) {
        Some((_, count)) => *count += n,
        None => ghosts.push((key, n)),
    }
}

impl Sim {
    /// A marker in the list may now belong to no open element, or the model may
    /// have lost track of which: count every ghost for good.
    pub(super) fn go_stale(&mut self) {
        if self.stale_marker {
            return;
        }
        self.stale_marker = true;
        let mut all = std::mem::take(&mut self.base_ghosts);
        for e in &mut self.open {
            all.append(&mut e.ghosts);
        }
        for (key, n) in all {
            add(&mut self.stale_ghosts, key, n);
        }
        self.ghosts += self.loose;
        self.loose = 0;
    }

    /// The topmost marker entry that is sure, below which the tree builder's
    /// last marker cannot be (`None`: there may be none). Above it there can only
    /// be cells and captions the model is not sure the tree builder opened (every
    /// other marker entry that is not sure makes the markers stale).
    fn floor(&self) -> Option<usize> {
        self.open.iter().rposition(|e| e.marker() && e.sure)
    }

    /// The ghosts after the tree builder's last marker may be in: those after
    /// the markers from [`Self::floor`] up.
    fn live(&self) -> impl Iterator<Item = &(KeyId, usize)> {
        let floor = self.floor();
        let base = match floor {
            Some(_) => None,
            None => Some(self.base_ghosts.iter()),
        };
        let from = floor.unwrap_or(0);
        self.open[from..]
            .iter()
            .flat_map(|e| e.ghosts.iter())
            .chain(base.into_iter().flatten())
    }

    /// A formatting element closed while the tree builder may keep it in the
    /// list: a ghost after the topmost marker entry below it.
    pub(super) fn add_ghost(&mut self, key: KeyId) {
        if self.stale_marker {
            add(&mut self.stale_ghosts, key, 1);
            self.ghosts += 1;
            return;
        }
        let ghosts = match self.open.iter_mut().rev().find(|e| e.marker()) {
            Some(e) => &mut e.ghosts,
            None => &mut self.base_ghosts,
        };
        match ghosts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) if *n >= ARK => return,
            Some((_, n)) => *n += 1,
            None => ghosts.push((key, 1)),
        }
        self.loose += 1;
    }

    /// The ghosts after a marker entry that is taken off without clearing the
    /// list back to its marker: they now follow the marker below.
    pub(super) fn merge_ghosts(&mut self, from: Ghosts) {
        if from.is_empty() {
            return;
        }
        let ghosts = match self.open.iter_mut().rev().find(|e| e.marker()) {
            Some(e) => &mut e.ghosts,
            None => &mut self.base_ghosts,
        };
        for (key, n) in from {
            add(ghosts, key, n);
        }
    }

    /// Whether a ghost named `name` may be the last element of that name in the
    /// list after its last marker (which an adoption agency for `name` finds).
    pub(super) fn ghost_named(&self, name: &str) -> bool {
        if self.stale_marker {
            return self
                .stale_ghosts
                .iter()
                .any(|&(k, _)| &**self.keys.name(k) == name);
        }
        self.live()
            .any(|&(k, n)| n > 0 && &**self.keys.name(k) == name)
    }

    /// The only ghosts named `name` the adoption agency for it may find, when
    /// no entry it may find instead is above the floor, and they are all alike:
    /// it then takes one out of the list. Whether it did.
    pub(super) fn forget_ghost(&mut self, name: &str) -> bool {
        if self.stale_marker {
            return false;
        }
        let from = self.floor().map_or(0, |f| f + 1);
        if self.open[from..]
            .iter()
            .any(|e| &*e.name == name && e.maybe_html())
        {
            return false;
        }
        let keys: Vec<KeyId> = self
            .live()
            .filter(|&&(k, n)| n > 0 && &**self.keys.name(k) == name)
            .map(|&(k, _)| k)
            .collect();
        let Some(&key) = keys.first() else {
            return false;
        };
        if keys.iter().any(|&k| k != key) {
            return false;
        }
        let floor = self.floor();
        let segments = self.open[floor.unwrap_or(0)..]
            .iter_mut()
            .map(|e| &mut e.ghosts)
            .chain(floor.is_none().then_some(&mut self.base_ghosts));
        for ghosts in segments {
            if let Some((_, n)) = ghosts.iter_mut().find(|(k, n)| *k == key && *n > 0) {
                *n -= 1;
                self.loose -= 1;
                return true;
            }
        }
        unreachable!("a live ghost was found")
    }

    /// Text or a start tag read as HTML: the tree builder reopens the elements
    /// in its list after its last marker that are not open, back to the last
    /// that is. The model reopens every live ghost, as an entry that may not be
    /// there ([`super::Open::reopened`]): one that stays closed in the list (before an
    /// element that is open) stays in it as that entry, which comes off only as
    /// a ghost again, or with the list cleared to its marker.
    pub(super) fn reconstruct(&mut self) {
        if self.may_reopen() {
            self.clones_on_top();
        }
        if self.stale_marker || self.loose == 0 {
            return;
        }
        let floor = self.floor();
        let mut reopen = Vec::new();
        for e in &mut self.open[floor.unwrap_or(0)..] {
            reopen.append(&mut e.ghosts);
        }
        if floor.is_none() {
            reopen.append(&mut self.base_ghosts);
        }
        for (key, n) in reopen {
            self.loose -= n;
            for _ in 0..n {
                let name = self.keys.name(key).clone();
                self.push(name, Ns::Html, false, Some(key));
                if let Some(e) = self.open.last_mut() {
                    e.reopened = true;
                    e.clones_above = true;
                }
            }
        }
    }

    /// `<a>` read as HTML, where the tree builder runs the adoption agency for
    /// the last `a` in its list after its last marker, then takes that `a` out of
    /// the list and its stack: where the model can tell which it is, it does the
    /// same. Whether it could.
    pub(super) fn misnested_a(&mut self) -> bool {
        if self.stale_marker || self.col_in_template {
            return false;
        }
        let from = self.floor().map_or(0, |f| f + 1);
        let mut entries = (from..self.open.len()).filter(|&i| {
            let e = &self.open[i];
            &*e.name == "a" && e.maybe_html()
        });
        match (entries.next(), entries.next()) {
            (None, _) => self.forget_ghost("a") || !self.ghost_named("a"),
            (Some(at), None) => {
                // In the list (every `<a>` takes the one before out of it, so no
                // three alike after it can), and in scope.
                let e = &self.open[at];
                if e.ns != Ns::Html || !self.in_scope_above(at) || self.ghost_named("a") {
                    return false;
                }
                // The special elements above it (with the table parts tables and
                // sections imply): with fewer than eight, the adoption agency's
                // outer loop ends by closing what it made, everything above the
                // topmost (it moves the elements of a special one under that one,
                // in a new `a` it opens right above it, and starts again with
                // that `a`, until there is none).
                let specials: Vec<usize> = (at + 1..self.open.len())
                    .filter(|&i| self.open[i].maybe_html() && is_special(&self.open[i].name))
                    .collect();
                let weight: usize = specials
                    .iter()
                    .map(|&i| match &*self.open[i].name {
                        "table" | "template" => 3,
                        "tbody" | "thead" | "tfoot" => 2,
                        _ => 1,
                    })
                    .sum();
                if weight >= 8 {
                    return false;
                }
                let sure = e.sure;
                match specials.last() {
                    None if sure => self.close(at, Ends::Adoption),
                    Some(&top) if sure => {
                        let block = &self.open[top];
                        if block.ns == Ns::Html && block.sure && top + 1 < self.open.len() {
                            self.close(top + 1, Ends::Pops);
                        }
                        self.remove_entry(at);
                        self.adopted_above(at, true, "a");
                    }
                    // It may be in the list alone, which it leaves; or open, where
                    // the adoption agency closes no special element.
                    _ => {
                        self.remove_entry(at);
                        self.adopted_above(at, true, "a");
                    }
                }
                true
            }
            (Some(_), Some(_)) => false,
        }
    }

    /// Take the entry at `at` out, alone.
    fn remove_entry(&mut self, at: usize) {
        let e = self.open.remove(at);
        self.count(&e, -1);
        if e.clones_above
            && let Some(below) = at.checked_sub(1)
        {
            self.open[below].clones_above = true;
        }
    }
}
