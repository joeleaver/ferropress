//! The WordPress-style action/filter registration table.

use std::collections::HashMap;

use ferropress_core::hook::HookKind;

/// A registration tying a plugin export to a named hook. `priority` orders
/// execution (lower runs first, mirroring WordPress).
#[derive(Debug, Clone)]
pub struct HookRegistration {
    pub plugin_id: String,
    pub hook_name: String,
    pub kind: HookKind,
    pub priority: i32,
    /// The exported guest function to invoke for this hook.
    pub export: String,
}

/// WordPress-style action/filter dispatcher: the registration table, kept
/// priority-sorted per hook.
#[derive(Default)]
pub struct HookBus {
    registrations: HashMap<String, Vec<HookRegistration>>,
}

impl HookBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a plugin export against a hook (keeps the per-hook list
    /// priority-sorted, lowest first).
    pub fn register(&mut self, reg: HookRegistration) {
        let list = self.registrations.entry(reg.hook_name.clone()).or_default();
        list.push(reg);
        list.sort_by_key(|r| r.priority);
    }

    /// Remove every registration belonging to a plugin (on unload).
    pub fn unregister_plugin(&mut self, plugin_id: &str) {
        for list in self.registrations.values_mut() {
            list.retain(|r| r.plugin_id != plugin_id);
        }
    }

    /// The (priority-ordered) registrations for a hook name.
    pub(crate) fn for_hook(&self, name: &str) -> &[HookRegistration] {
        self.registrations
            .get(name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether any registration exists for a hook name. (`unregister_plugin` can
    /// leave an empty vec behind, so this checks non-emptiness, not key presence.)
    pub(crate) fn has_registrations(&self, name: &str) -> bool {
        self.registrations.get(name).is_some_and(|v| !v.is_empty())
    }
}
