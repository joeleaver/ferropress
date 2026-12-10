//! Ghosts: formatting elements the tree builder may keep in its list of active
//! formatting elements after it closed them (`</p>` in `<p><b>x</p>` closes the
//! `b`, which stays in the list), and reopens, as clones, before the next text
//! or most start tags.
//!
//! The model keeps them as tallies, by the marker they follow (the topmost
//! marker entry below the entry they were, or none: [`Model::base`]) and by name
//! and attributes, three alike at most: the tree builder never keeps more than
//! three alike after one marker (before it adds a fourth, it drops the earliest:
//! the parser's "Noah's Ark" clause).

use std::collections::HashMap;

use html5ever::tokenizer::Tag;
use html5ever::{LocalName, QualName};

use super::{Model, Ns};

/// A formatting element's name and attributes, interned.
pub(super) type KeyId = usize;

/// The ghosts after one marker: how many of each name and attributes.
pub(super) type Ghosts = Vec<(KeyId, usize)>;

/// The most elements alike the tree builder keeps after one marker.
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

    pub(super) fn name(&self, id: KeyId) -> &LocalName {
        &self.names[id]
    }
}

impl Model {
    /// The index of the topmost marker entry, whose marker is the tree builder's
    /// last (every marker entry is sure, and the list's markers are theirs).
    pub(super) fn floor(&self) -> Option<usize> {
        self.open.iter().rposition(|e| e.marker())
    }

    /// The index of the lowest entry above the floor.
    pub(super) fn above_floor(&self) -> usize {
        self.floor().map_or(0, |f| f + 1)
    }

    /// The ghosts after the tree builder's last marker.
    fn live(&mut self) -> &mut Ghosts {
        match self.floor() {
            Some(f) => &mut self.open[f].ghosts,
            None => &mut self.base,
        }
    }

    /// A formatting element came off the stack while it may stay in the list:
    /// a ghost after the last marker (the only markers it can follow: an entry
    /// comes off without its marker clearing the list only above every marker
    /// entry, see [`Model::truncate`]).
    pub(super) fn add_ghost(&mut self, key: KeyId) {
        let live = self.live();
        let added = match live.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) if *n < ARK => {
                *n += 1;
                true
            }
            Some(_) => false,
            None => {
                live.push((key, 1));
                true
            }
        };
        if added {
            self.ghosts += 1;
        }
    }

    /// How many ghosts alike `key` follow the last marker.
    pub(super) fn ghosts_of(&self, key: KeyId) -> usize {
        let live = match self.floor() {
            Some(f) => &self.open[f].ghosts,
            None => &self.base,
        };
        live.iter()
            .filter(|&&(k, _)| k == key)
            .map(|&(_, n)| n)
            .sum()
    }

    /// Whether a ghost named `name` may follow the last marker.
    pub(super) fn ghost_named(&self, name: &str) -> bool {
        let live = match self.floor() {
            Some(f) => &self.open[f].ghosts,
            None => &self.base,
        };
        live.iter().any(|&(k, _)| &**self.keys.name(k) == name)
    }

    /// The tree builder took the last element named `name` after the last
    /// marker out of its list, and knows of no entry it may be: that was a
    /// ghost. If the ghosts of that name are all alike, one of them is gone;
    /// otherwise the model can't tell which, and keeps them all.
    pub(super) fn drop_ghost_named(&mut self, name: &str) {
        let floor = self.floor();
        let keys = &self.keys;
        let live = match floor {
            Some(f) => &mut self.open[f].ghosts,
            None => &mut self.base,
        };
        let mut named = live
            .iter()
            .enumerate()
            .filter(|(_, (k, _))| &**keys.name(*k) == name);
        if let (Some((i, _)), None) = (named.next(), named.next()) {
            live[i].1 -= 1;
            if live[i].1 == 0 {
                live.remove(i);
            }
            self.ghosts -= 1;
        }
    }

    /// The tree builder may reopen its formatting elements (text, and most
    /// start tags read as HTML): every one after the last marker that it does
    /// not have open. Those are the ghosts there, which become entries that may
    /// be open, and the formatting entries above the floor that may be closed,
    /// whose clones go on top of the stack, above entries pushed after them.
    pub(super) fn reconstruct(&mut self) {
        let from = self.above_floor();
        if self.settled(from) {
            return;
        }
        if self.open[from..].iter().any(|e| e.key.is_some() && !e.sure)
            && let Some(top) = self.open.last_mut()
        {
            top.clones_above = true;
        }
        let live = std::mem::take(self.live());
        for (key, n) in live {
            self.ghosts -= n;
            let name = self.keys.name(key).clone();
            for _ in 0..n {
                self.push(name.clone(), Ns::Html, false, Some(key));
            }
        }
    }

    /// Whether the tree builder certainly has the last entry of its list open
    /// (or no entry after the last marker), so reopens nothing: no ghost
    /// follows the marker, and the topmost formatting entry above the floor,
    /// with only other elements above it, is sure and listed. An element listed
    /// after it would have been made after it, so would be open above it (an
    /// entry, or a clone above one) or closed but listed (a ghost).
    fn settled(&self, from: usize) -> bool {
        let live = match self.floor() {
            Some(f) => &self.open[f].ghosts,
            None => &self.base,
        };
        if !live.is_empty() {
            return false;
        }
        for e in self.open[from..].iter().rev() {
            if e.clones_above {
                return false;
            }
            if e.key.is_some() {
                return e.sure_html() && e.paired;
            }
        }
        true
    }
}
