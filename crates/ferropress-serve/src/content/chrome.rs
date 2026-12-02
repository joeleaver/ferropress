//! The live snapshots page chrome is composed from.

use super::*;
use crate::widgets::{WidgetBoard, WidgetCtx};

/// Everything a page's chrome is composed from at request time, borrowed from the live
/// handles' current snapshots: the site settings, author bylines, nav menus, the content
/// index menu targets resolve through, the taxonomy set, and the widget board. A cached
/// envelope holds only a page's theme-agnostic body; this is the rest.
#[derive(Clone, Copy)]
pub struct Chrome<'a> {
    pub settings: &'a SiteSettings,
    pub authors: &'a AuthorDirectory,
    pub menus: &'a MenuSet,
    pub index: &'a ContentIndex,
    pub taxonomies: &'a TaxonomySet,
    pub widgets: &'a WidgetBoard,
}

impl Chrome<'_> {
    /// The rendered widget areas for the theme's `widgets.<area>` loops.
    pub(super) fn widget_areas(&self) -> &BTreeMap<String, Vec<WidgetCtx>> {
        self.widgets.areas()
    }
}

/// Owned snapshots of the live chrome handles, taken once per request; [`chrome`]
/// borrows them as a [`Chrome`] for the render.
///
/// [`chrome`]: ChromeSnapshot::chrome
#[derive(Clone)]
pub struct ChromeSnapshot {
    pub settings: Arc<SiteSettings>,
    pub authors: Arc<AuthorDirectory>,
    pub menus: Arc<MenuSet>,
    pub index: Arc<ContentIndex>,
    pub taxonomies: Arc<TaxonomySet>,
    pub widgets: Arc<WidgetBoard>,
}

impl ChromeSnapshot {
    pub fn chrome(&self) -> Chrome<'_> {
        Chrome {
            settings: &self.settings,
            authors: &self.authors,
            menus: &self.menus,
            index: &self.index,
            taxonomies: &self.taxonomies,
            widgets: &self.widgets,
        }
    }
}
