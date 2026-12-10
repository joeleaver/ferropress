//! The adoption agency: how the tree builder closes a formatting element by its
//! end tag (and a link left open by the next `<a>`), as the model follows it.
//!
//! The agency takes the last element of that name after the last marker in
//! the list of active formatting elements. If it is open and in scope, with
//! special elements above it, it moves it above the first of them (as a new
//! element in its place in the list), cloning or dropping the elements in
//! between, and repeats, up to eight times; once none is above, it pops it
//! with every element above. It never pops a special element, nor moves one in
//! the stack: so special entries stay as they were (sure ones too), with clones
//! perhaps above them, and other entries from the lowest that may be the
//! element up may be closed or moved.
//!
//! In one case the model knows the outcome: exactly one entry after the last
//! marker may be such an element, it is [`Entry::paired`], no ghost has its
//! name, and above it no entry may bound the default scope, and fewer than
//! eight may be special. Then the element of that entry, if the tree builder
//! has it open, is in its list, so is the one the agency takes, and stays in
//! scope while the agency moves it up past the special elements, which are
//! few enough for it to get past them all and pop it. If the tree builder has
//! it in the list but not open, the agency drops it from the list; if in
//! neither, there is nothing to do. Either way the element is gone from both,
//! and the entry comes off, no ghost.
//!
//! In another it knows more: the topmost entry that may be such an element is
//! sure and paired, no ghost has its name, none from it up has clones above,
//! and none above it may be special or bound the default scope. Its element is
//! then open and listed, and the last of its name listed (an element listed
//! after it is an entry above it, or a ghost); in scope, with no special
//! element above it, the agency pops it with every element above, which the
//! model then does too, the formatting entries among them leaving ghosts.

use super::body::Scope;
use super::{Entry, Model};
use crate::content::bound::names::is_special;

impl Model {
    /// The adoption agency for `name` (or an end tag of that name read as any
    /// other): see the module documentation.
    pub(super) fn adopt(&mut self, name: &str) -> bool {
        let from = self.above_floor();
        let mut found = (from..self.open.len()).filter(|&j| self.open[j].html_named(&[name]));
        let Some(low) = found.next() else {
            return false;
        };
        let top = found.next_back();
        let alone = top.is_none();
        let t = top.unwrap_or(low);
        if self.open[t].sure_html()
            && self.open[t].paired
            && !self.ghost_named(name)
            && !self.open[t..].iter().any(|e| e.clones_above)
            && !self.open[t + 1..]
                .iter()
                .any(|e| may_special(e) || Scope::Default.may_bound(e))
        {
            // The topmost entry of that name is the last element of that name
            // listed (invariant 5), open, in scope, with no special element
            // above it: popped, with every element above.
            self.truncate(t + 1, false);
            let e = self.open.pop().expect("the element");
            self.formatting -= usize::from(e.key.is_some());
            return true;
        }
        let above = &self.open[low + 1..];
        let known = alone
            && self.open[low].paired
            && !self.ghost_named(name)
            && !above.iter().any(|e| Scope::Default.may_bound(e))
            && above.iter().filter(|e| may_special(e)).count() < 8;
        for j in low + 1..self.open.len() {
            if self.open[j].sure_html() && is_special(&self.open[j].name) {
                self.open[j].clones_above = true;
            } else {
                self.unsure_from_one(j);
            }
        }
        if known {
            let e = self.open.remove(low);
            self.formatting -= 1;
            self.foreign -= usize::from(e.ns != super::Ns::Html);
        } else {
            self.unsure_from_one(low);
        }
        true
    }

    /// A formatting element's end tag. The tree builder pops the current node
    /// if it is that element and not in the list; otherwise it runs the
    /// adoption agency, or, with no such element after the last marker in the
    /// list, reads the tag as any other end tag (which walks down from the top
    /// to an element of that name, past no special element). When the current
    /// node is a sure entry of that name, with no clones above it and no ghost
    /// of that name after the last marker, that element is the one either
    /// way: an element listed after it would have been made (or reopened)
    /// after it was, so would be open above it or a ghost now. (An entry the
    /// agency moved, whose new element is listed in its old one's place, is
    /// sure only if special, and entries made after it are not sure at all.)
    /// The current node, with no special element above, it is popped, and
    /// leaves the list.
    pub(super) fn formatting_end(&mut self, name: &str, certain: bool) {
        let from = self.above_floor();
        let alone = self.open.len().checked_sub(1).is_some_and(|t| {
            let e = &self.open[t];
            t >= from && e.sure_html() && e.is(&[name]) && !e.clones_above
        });
        if certain && (alone || self.lone_top(name)) && !self.ghost_named(name) {
            let e = self.open.pop().expect("a top entry");
            self.formatting -= usize::from(e.key.is_some());
        } else if certain {
            self.adopt(name);
        } else if let Some(low) =
            (from..self.open.len()).find(|&j| self.open[j].html_named(&[name]))
        {
            self.unsure_from(low);
        }
    }

    /// Whether the top entry may be the only element named `name` after the
    /// last marker, with no clones anywhere after it: the end tag then takes it
    /// off, whether the tree builder has it open or not (and no ghost has that
    /// name). Open, it is the current node, so is popped either way (no
    /// element listed after it can have that name). Closed but listed, the
    /// agency drops it from the list. In neither, the tag finds no element of
    /// that name in the list after the marker, nor on the stack above the
    /// first special element, so is ignored.
    fn lone_top(&self, name: &str) -> bool {
        let from = self.above_floor();
        let Some(top) = self.open.last() else {
            return false;
        };
        self.open.len() > from
            && top.html_named(&[name])
            && !self.open[from..].iter().any(|e| e.clones_above)
            && self.open[from..]
                .iter()
                .filter(|e| e.html_named(&[name]))
                .count()
                == 1
    }

    /// `<a>` while a link is in the list of active formatting elements after
    /// the last marker: the tree builder runs the adoption agency for it, then
    /// takes that link out of the list and the stack.
    pub(super) fn misnested_a(&mut self, certain: bool) {
        if certain {
            if !self.adopt("a") {
                // No entry may be that link: the agency drops it from the
                // list, a ghost.
                self.drop_ghost_named("a");
            }
        } else if let Some(low) =
            (self.above_floor()..self.open.len()).find(|&j| self.open[j].html_named(&["a"]))
        {
            self.unsure_from(low);
        }
    }
}

/// Whether an entry may be a special element.
fn may_special(e: &Entry) -> bool {
    e.may_html() && is_special(&e.name)
}
