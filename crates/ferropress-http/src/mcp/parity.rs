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
const CREDENTIALS: Coverage = Never(
    "credentials are managed by their owner in the admin (or the CLI), never with a credential",
);

/// The table: every admin route, in `api_routes` order.
pub const ADMIN_PARITY: &[Entry] = &[
    e("POST", "/admin/api/login", SESSIONS),
    e("POST", "/admin/api/logout", SESSIONS),
    e("GET", "/admin/api/me", Tools(&["whoami"])),
    e("PUT", "/admin/api/profile", NotYet("mcp-users")),
    e("PUT", "/admin/api/profile/password", CREDENTIALS),
    e("GET", "/admin/api/profile/tokens", CREDENTIALS),
    e("POST", "/admin/api/profile/tokens", CREDENTIALS),
    e("DELETE", "/admin/api/profile/tokens/{id}", CREDENTIALS),
    e("GET", "/admin/api/users", NotYet("mcp-users")),
    e("POST", "/admin/api/users", NotYet("mcp-users")),
    e("PUT", "/admin/api/users/{id}", NotYet("mcp-users")),
    e("DELETE", "/admin/api/users/{id}", NotYet("mcp-users")),
    e("PUT", "/admin/api/users/{id}/password", CREDENTIALS),
    e("GET", "/admin/api/posts", Tools(&["list_posts"])),
    e("POST", "/admin/api/posts", Tools(&["create_post"])),
    e("GET", "/admin/api/posts/{id}", Tools(&["get_post"])),
    e(
        "PUT",
        "/admin/api/posts/{id}",
        Tools(&[
            "update_post",
            "publish_post",
            "schedule_post",
            "unpublish_post",
            "delete_post",
        ]),
    ),
    e("GET", "/admin/api/pages", Tools(&["list_pages"])),
    e("POST", "/admin/api/pages", Tools(&["create_page"])),
    e("GET", "/admin/api/pages/{id}", Tools(&["get_page"])),
    e(
        "PUT",
        "/admin/api/pages/{id}",
        Tools(&[
            "update_page",
            "publish_page",
            "schedule_page",
            "unpublish_page",
            "delete_page",
        ]),
    ),
    e(
        "GET",
        "/admin/api/templates",
        Tools(&["list_page_templates"]),
    ),
    e("GET", "/admin/api/menus", NotYet("mcp-menus")),
    e("POST", "/admin/api/menus", NotYet("mcp-menus")),
    e("GET", "/admin/api/menus/locations", NotYet("mcp-menus")),
    e(
        "PUT",
        "/admin/api/menus/locations/{location}",
        NotYet("mcp-menus"),
    ),
    e(
        "GET",
        "/admin/api/menus/link-candidates",
        NotYet("mcp-menus"),
    ),
    e("GET", "/admin/api/menus/{id}", NotYet("mcp-menus")),
    e("PUT", "/admin/api/menus/{id}", NotYet("mcp-menus")),
    e("DELETE", "/admin/api/menus/{id}", NotYet("mcp-menus")),
    e("PUT", "/admin/api/menus/{id}/items", NotYet("mcp-menus")),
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
    e("GET", "/admin/api/plugins", NotYet("mcp-plugins")),
    e(
        "GET",
        "/admin/api/plugins/{id}/settings",
        NotYet("mcp-plugins"),
    ),
    e(
        "PUT",
        "/admin/api/plugins/{id}/settings",
        NotYet("mcp-plugins"),
    ),
    e("GET", "/admin/preview/{id}", NotYet("mcp-preview")),
    e("GET", "/admin/preview/page/{id}", NotYet("mcp-preview")),
    e("GET", "/admin/api/media", Tools(&["list_media"])),
    e("POST", "/admin/api/media", Tools(&["upload_media"])),
    e("GET", "/admin/api/media/{id}", Tools(&["get_media"])),
    e("PUT", "/admin/api/media/{id}", Tools(&["set_media_alt"])),
    e("DELETE", "/admin/api/media/{id}", Tools(&["delete_media"])),
    e("GET", "/admin/api/widgets", Tools(&["list_widgets"])),
    e("POST", "/admin/api/widgets", Tools(&["create_widget"])),
    e(
        "PUT",
        "/admin/api/widgets/order",
        Tools(&["reorder_widgets"]),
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
        NotYet("mcp-appearance"),
    ),
    e(
        "PUT",
        "/admin/api/appearance/settings",
        NotYet("mcp-appearance"),
    ),
    e(
        "GET",
        "/admin/api/themes/{id}/settings",
        NotYet("mcp-appearance"),
    ),
    e(
        "PUT",
        "/admin/api/themes/{id}/settings",
        NotYet("mcp-appearance"),
    ),
];

#[cfg(test)]
mod tests;
