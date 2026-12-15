//! **MCP parity**: what an agent can do here, set against what a person can do in the
//! admin. The owner's rule is that anything a human can do, MCP can do. This table
//! holds every admin route and says how MCP does the same thing: through which tools,
//! not yet (and which unit of work adds it), or never (and why).
//!
//! Tests in this module keep it honest:
//! * every route [`crate::admin::api_routes`] registers has exactly one entry here, so
//!   a new admin route fails the build until someone decides its MCP side;
//! * every tool an entry names exists, and every tool the server serves is named by
//!   some entry.

/// How MCP covers one admin route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// These tools do what the route does.
    Tools(&'static [&'static str]),
    /// Not yet: the named unit of MCP-parity work adds it.
    NotYet(&'static str),
    /// Deliberately never, for the reason given.
    Never(&'static str),
}

/// One admin route and its MCP coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The HTTP method, upper case.
    pub method: &'static str,
    /// The route pattern, exactly as `api_routes` registers it.
    pub path: &'static str,
    pub mcp: Coverage,
}

use Coverage::{Never, NotYet, Tools};

const fn e(method: &'static str, path: &'static str, mcp: Coverage) -> Entry {
    Entry { method, path, mcp }
}

/// Signing in and out: MCP has no session, a token is the credential.
const SESSIONS: Coverage = Never(
    "MCP authenticates every request with an API token; there is no session to open or close",
);
/// Credentials: a token must not be able to mint, list or revoke tokens, or change
/// a password, or a leaked token could make itself permanent or lock its owner out.
///
/// Passwords in particular never pass through MCP, in either direction:
/// * your own password needs your current one (so a held credential can't lock its
///   owner out) and signs out your other sessions: an agent holding your token has
///   no business knowing either password;
/// * setting another user's password would put a secret in an agent's context (and
///   its transcript); `create_user` takes no password for the same reason, and the
///   account it makes can't sign in until an Administrator sets one here or with
///   the `set-password` CLI.
///
/// Email is not a credential today (Ferropress has no reset-by-email flow), so
/// `update_user` may change it; a reset flow would have to revisit that.
const CREDENTIALS: Coverage = Never(
    "credentials are managed by their owner in the admin (or the CLI), never with a credential",
);
/// The table: every admin route, in `api_routes` order.
pub const ADMIN_PARITY: &[Entry] = &[
    e("POST", "/admin/api/login", SESSIONS),
    e("POST", "/admin/api/logout", SESSIONS),
    e("GET", "/admin/api/me", Tools(&["whoami"])),
    e("PUT", "/admin/api/profile", Tools(&["update_profile"])),
    e("PUT", "/admin/api/profile/password", CREDENTIALS),
    e("GET", "/admin/api/profile/tokens", CREDENTIALS),
    e("POST", "/admin/api/profile/tokens", CREDENTIALS),
    e("DELETE", "/admin/api/profile/tokens/{id}", CREDENTIALS),
    e("GET", "/admin/api/users", Tools(&["list_users"])),
    e("POST", "/admin/api/users", Tools(&["create_user"])),
    e("PUT", "/admin/api/users/{id}", Tools(&["update_user"])),
    e("DELETE", "/admin/api/users/{id}", Tools(&["delete_user"])),
    e("PUT", "/admin/api/users/{id}/password", CREDENTIALS),
    e("GET", "/admin/api/posts", Tools(&["list_posts"])),
    e("POST", "/admin/api/posts", Tools(&["create_post"])),
    e(
        "GET",
        "/admin/api/posts/trash",
        Tools(&["list_trashed_posts"]),
    ),
    e("GET", "/admin/api/posts/{id}", Tools(&["get_post"])),
    e(
        "PUT",
        "/admin/api/posts/{id}",
        Tools(&[
            "update_post",
            "publish_post",
            "schedule_post",
            "unpublish_post",
        ]),
    ),
    e(
        "DELETE",
        "/admin/api/posts/{id}",
        Tools(&["delete_post_permanently"]),
    ),
    e(
        "POST",
        "/admin/api/posts/{id}/trash",
        Tools(&["delete_post"]),
    ),
    e(
        "POST",
        "/admin/api/posts/{id}/restore",
        Tools(&["restore_post"]),
    ),
    e("GET", "/admin/api/pages", Tools(&["list_pages"])),
    e("POST", "/admin/api/pages", Tools(&["create_page"])),
    e(
        "GET",
        "/admin/api/pages/trash",
        Tools(&["list_trashed_pages"]),
    ),
    e("GET", "/admin/api/pages/{id}", Tools(&["get_page"])),
    e(
        "PUT",
        "/admin/api/pages/{id}",
        Tools(&[
            "update_page",
            "publish_page",
            "schedule_page",
            "unpublish_page",
        ]),
    ),
    e(
        "DELETE",
        "/admin/api/pages/{id}",
        Tools(&["delete_page_permanently"]),
    ),
    e(
        "POST",
        "/admin/api/pages/{id}/trash",
        Tools(&["delete_page"]),
    ),
    e(
        "POST",
        "/admin/api/pages/{id}/restore",
        Tools(&["restore_page"]),
    ),
    e(
        "GET",
        "/admin/api/templates",
        Tools(&["list_page_templates"]),
    ),
    e("GET", "/admin/api/menus", Tools(&["list_menus"])),
    e("POST", "/admin/api/menus", Tools(&["create_menu"])),
    e(
        "GET",
        "/admin/api/menus/locations",
        Tools(&["list_menu_locations"]),
    ),
    e(
        "PUT",
        "/admin/api/menus/locations/{location}",
        Tools(&["assign_menu_location"]),
    ),
    e(
        "GET",
        "/admin/api/menus/link-candidates",
        Tools(&["list_menu_link_candidates"]),
    ),
    e("GET", "/admin/api/menus/{id}", Tools(&["get_menu"])),
    e("PUT", "/admin/api/menus/{id}", Tools(&["update_menu"])),
    e("DELETE", "/admin/api/menus/{id}", Tools(&["delete_menu"])),
    e(
        "PUT",
        "/admin/api/menus/{id}/items",
        Tools(&["replace_menu_items", "add_menu_item"]),
    ),
    e("GET", "/admin/api/redirects", Tools(&["list_redirects"])),
    e("POST", "/admin/api/redirects", Tools(&["create_redirect"])),
    e(
        "PUT",
        "/admin/api/redirects/{id}",
        Tools(&["update_redirect"]),
    ),
    e(
        "DELETE",
        "/admin/api/redirects/{id}",
        Tools(&["delete_redirect"]),
    ),
    // An export reaches MCP inside the call that runs it (or by the upload_id an
    // earlier call answered), so the upload is part of import_wordpress.
    e(
        "POST",
        "/admin/api/import/uploads",
        Tools(&["import_wordpress"]),
    ),
    e(
        "GET",
        "/admin/api/import/jobs",
        Tools(&["list_import_jobs"]),
    ),
    e(
        "POST",
        "/admin/api/import/jobs",
        Tools(&["import_wordpress"]),
    ),
    e(
        "GET",
        "/admin/api/import/jobs/{id}",
        Tools(&["get_import_job"]),
    ),
    e(
        "POST",
        "/admin/api/import/jobs/{id}/cancel",
        Tools(&["cancel_import_job"]),
    ),
    e("GET", "/admin/api/taxonomies", Tools(&["list_taxonomies"])),
    // get_term reads one row of this list by id alone (an agent holding a post's term
    // id needn't know its taxonomy); the admin reads the same row from the list.
    e(
        "GET",
        "/admin/api/terms",
        Tools(&["list_terms", "get_term"]),
    ),
    e("POST", "/admin/api/terms", Tools(&["create_term"])),
    e("PUT", "/admin/api/terms/{id}", Tools(&["update_term"])),
    e("DELETE", "/admin/api/terms/{id}", Tools(&["delete_term"])),
    e("GET", "/admin/api/settings", Tools(&["get_settings"])),
    e("PUT", "/admin/api/settings", Tools(&["update_settings"])),
    e("GET", "/admin/api/plugins", Tools(&["list_plugins"])),
    e(
        "GET",
        "/admin/api/plugins/{id}/settings",
        Tools(&["get_plugin_settings"]),
    ),
    e(
        "PUT",
        "/admin/api/plugins/{id}/settings",
        Tools(&["update_plugin_settings"]),
    ),
    e("GET", "/admin/preview/{id}", Tools(&["preview_post"])),
    e("GET", "/admin/preview/page/{id}", Tools(&["preview_page"])),
    e("GET", "/admin/api/media", Tools(&["list_media"])),
    e("POST", "/admin/api/media", Tools(&["upload_media"])),
    e("GET", "/admin/api/media/{id}", Tools(&["get_media"])),
    e("PUT", "/admin/api/media/{id}", Tools(&["set_media_alt"])),
    e(
        "PUT",
        "/admin/api/media/{id}/aliases",
        Tools(&["set_media_aliases"]),
    ),
    e("DELETE", "/admin/api/media/{id}", Tools(&["delete_media"])),
    e("GET", "/admin/api/widgets", Tools(&["list_widgets"])),
    e("POST", "/admin/api/widgets", Tools(&["create_widget"])),
    e(
        "PUT",
        "/admin/api/widgets/order",
        Tools(&["reorder_widgets"]),
    ),
    e("GET", "/admin/api/forms", Tools(&["list_forms"])),
    e("POST", "/admin/api/forms", Tools(&["create_form"])),
    e(
        "GET",
        "/admin/api/forms/trash",
        Tools(&["list_trashed_forms"]),
    ),
    e(
        "GET",
        "/admin/api/forms/embeddable",
        Tools(&["list_embeddable_forms"]),
    ),
    e("GET", "/admin/api/forms/{uuid}", Tools(&["get_form"])),
    e("PUT", "/admin/api/forms/{uuid}", Tools(&["update_form"])),
    e(
        "DELETE",
        "/admin/api/forms/{uuid}",
        Tools(&["delete_form_permanently"]),
    ),
    e(
        "POST",
        "/admin/api/forms/{uuid}/trash",
        Tools(&["delete_form"]),
    ),
    e(
        "POST",
        "/admin/api/forms/{uuid}/restore",
        Tools(&["restore_form"]),
    ),
    e(
        "POST",
        "/admin/api/forms/{uuid}/duplicate",
        Tools(&["duplicate_form"]),
    ),
    e(
        "GET",
        "/admin/api/form-submissions",
        Tools(&["list_form_submissions", "search_form_submissions"]),
    ),
    e(
        "GET",
        "/admin/api/form-submissions/export",
        Tools(&["export_form_submissions"]),
    ),
    e(
        "POST",
        "/admin/api/form-submissions/mark",
        Tools(&["mark_form_submissions"]),
    ),
    e(
        "POST",
        "/admin/api/form-submissions/delete",
        Tools(&["delete_form_submissions"]),
    ),
    e(
        "GET",
        "/admin/api/form-submissions/{uuid}",
        Tools(&["get_form_submission"]),
    ),
    e("GET", "/admin/api/comments", Tools(&["list_comments"])),
    e(
        "GET",
        "/admin/api/comments/counts",
        Tools(&["comment_counts"]),
    ),
    e(
        "DELETE",
        "/admin/api/comments/{id}",
        Tools(&["delete_comment"]),
    ),
    e(
        "POST",
        "/admin/api/comments/{id}/{action}",
        Tools(&["moderate_comment"]),
    ),
    e("PUT", "/admin/api/widgets/{id}", Tools(&["update_widget"])),
    e(
        "DELETE",
        "/admin/api/widgets/{id}",
        Tools(&["delete_widget"]),
    ),
    e(
        "GET",
        "/admin/api/appearance/settings",
        Tools(&["get_theme_settings"]),
    ),
    e(
        "PUT",
        "/admin/api/appearance/settings",
        Tools(&["update_theme_settings"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/settings",
        Tools(&["get_theme_settings"]),
    ),
    e(
        "PUT",
        "/admin/api/themes/{id}/settings",
        Tools(&["update_theme_settings"]),
    ),
    e("GET", "/admin/api/themes", Tools(&["list_themes"])),
    e(
        "GET",
        "/admin/api/themes/{id}/files",
        Tools(&["list_theme_files"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/files/{*path}",
        Tools(&["read_theme_file"]),
    ),
    e(
        "PUT",
        "/admin/api/themes/{id}/draft",
        Tools(&["write_theme_files"]),
    ),
    e(
        "DELETE",
        "/admin/api/themes/{id}/draft",
        Tools(&["discard_theme_draft"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/draft/reset",
        Tools(&["reset_theme_files"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/draft/resolve",
        Tools(&["resolve_theme_conflicts"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/validate",
        Tools(&["validate_theme"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/publish",
        Tools(&["publish_theme"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/revisions",
        Tools(&["list_theme_revisions"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/revisions/{n}",
        Tools(&["get_theme_revision"]),
    ),
    e("GET", "/admin/api/themes/{id}/diff", Tools(&["diff_theme"])),
    e(
        "GET",
        "/admin/api/themes/{id}/conflicts",
        Tools(&["get_theme_conflicts"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/revert",
        Tools(&["revert_theme"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/rebase",
        Tools(&["rebase_theme"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/export",
        Tools(&["export_theme_changes"]),
    ),
    e("POST", "/admin/api/themes/import", Tools(&["import_theme"])),
    e(
        "POST",
        "/admin/api/themes/{id}/fork",
        Tools(&["fork_theme"]),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/lineage",
        Tools(&["get_theme_lineage"]),
    ),
    e("DELETE", "/admin/api/themes/{id}", Tools(&["delete_theme"])),
    // The fixed paths beside `{id}` match first, so they also take the delete of a theme
    // whose id is `import` or `deleted`; MCP's `delete_theme` names the id as an argument.
    e(
        "DELETE",
        "/admin/api/themes/import",
        Tools(&["delete_theme"]),
    ),
    e(
        "DELETE",
        "/admin/api/themes/deleted",
        Tools(&["delete_theme"]),
    ),
    e(
        "POST",
        "/admin/api/themes/{id}/restore",
        Tools(&["restore_theme"]),
    ),
    e(
        "GET",
        "/admin/api/themes/deleted",
        Tools(&["list_deleted_themes"]),
    ),
    e(
        "GET",
        "/admin/theme-preview/{id}",
        Tools(&["preview_theme"]),
    ),
];

/// The admin areas MCP doesn't cover yet: each [`Coverage::NotYet`] unit's name without
/// its `mcp-` prefix, once each, in table order.
pub fn not_yet_areas(table: &[Entry]) -> Vec<&'static str> {
    let mut areas: Vec<&'static str> = Vec::new();
    for entry in table {
        if let NotYet(unit) = entry.mcp {
            let area = unit.strip_prefix("mcp-").unwrap_or(unit);
            if !areas.contains(&area) {
                areas.push(area);
            }
        }
    }
    areas
}

/// The sentence the server's instructions carry so an agent knows up front what it
/// can't do here yet, built from `table`'s [`Coverage::NotYet`] rows so it can't go
/// stale. `None` once every admin area is covered.
pub fn not_yet_sentence(table: &[Entry]) -> Option<String> {
    let areas = not_yet_areas(table);
    (!areas.is_empty()).then(|| {
        format!(
            "Not available over MCP yet (a person must do these in the admin): {}.",
            areas.join(", ")
        )
    })
}

#[cfg(test)]
pub(crate) mod tests;
