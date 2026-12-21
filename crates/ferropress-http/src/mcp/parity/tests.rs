//! The parity table against the real admin routes and the real tool list.

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::{ADMIN_PARITY, Coverage, VISITOR_PARITY};
use crate::mcp::tests::boot;
use crate::router;

/// The source of `admin::api_routes`, the one place admin routes are registered.
const ADMIN_MOD: &str = include_str!("../../admin/routes.rs");

/// Every `(METHOD, path)` `api_routes` registers, read from its source: each
/// `.route("<path>", <method>(…).<method>(…))`. Axum can't list a router's routes, so
/// the source is the list; [`every_scanned_route_is_really_routed`] proves the reading
/// matches what the router serves.
pub(crate) fn admin_routes() -> Vec<(String, String)> {
    let start = ADMIN_MOD
        .find("pub fn api_routes")
        .expect("admin::api_routes exists");
    let end = start
        + ADMIN_MOD[start..]
            .find("\n}\n")
            .expect("api_routes has a closing brace");
    // Drop line comments, which mention routes in prose.
    let body: String = ADMIN_MOD[start..end]
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    for composed in [".merge(", ".nest(", ".nest_service(", ".route_service("] {
        assert!(
            !body.contains(composed),
            "api_routes now composes routers ({composed}); teach this scanner to follow it"
        );
    }

    let mut routes = Vec::new();
    let mut rest = body.as_str();
    while let Some(at) = rest.find(".route(") {
        let args = &rest[at + ".route(".len()..];
        let close = matching_paren(args);
        let call = &args[..close];
        let path = call
            .split('"')
            .nth(1)
            .expect("a .route( call starts with its path literal");
        let handlers = &call[call.find(',').expect("a .route( call has a handler")..];
        let mut found = false;
        for method in ["get", "post", "put", "delete", "patch"] {
            if calls(handlers, method) {
                routes.push((method.to_uppercase(), path.to_owned()));
                found = true;
            }
        }
        assert!(found, "no method found for {path}: {handlers}");
        rest = &args[close..];
    }
    routes
}

/// The theme routes' prefix; a theme's id is the segment after it.
const THEMES: &str = "/admin/api/themes/";

/// The fixed names `api_routes` registers in the theme-id position, `/admin/api/themes/<name>`
/// (`import`, `deleted`, …). The router matches a fixed segment before `{id}`, so a theme whose
/// id is one of these is reached at that path only through the routes registered under it.
pub(crate) fn fixed_theme_siblings() -> BTreeSet<String> {
    admin_routes()
        .into_iter()
        .filter_map(|(_, path)| {
            let first = path.strip_prefix(THEMES)?.split('/').next()?.to_owned();
            (!first.starts_with('{')).then_some(first)
        })
        .collect()
}

/// Index of the `)` closing an argument list whose `(` was just before `s`.
fn matching_paren(s: &str) -> usize {
    let mut depth = 1;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced parentheses in api_routes");
}

/// Whether `expr` calls `name(` as a whole word (`get(`, `.get(`,
/// `axum::routing::delete(`), not as part of another name.
fn calls(expr: &str, name: &str) -> bool {
    expr.match_indices(&format!("{name}(")).any(|(i, _)| {
        expr[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

#[test]
fn every_admin_route_has_exactly_one_parity_entry() {
    let routes = admin_routes();
    assert!(routes.len() > 40, "the scanner found only {}", routes.len());
    let table: Vec<(String, String)> = ADMIN_PARITY
        .iter()
        .map(|e| (e.method.to_owned(), e.path.to_owned()))
        .collect();

    let missing: Vec<_> = routes.iter().filter(|r| !table.contains(r)).collect();
    assert!(
        missing.is_empty(),
        "admin routes with no MCP parity entry (add them to mcp::parity::ADMIN_PARITY, with the tools that do the same, or NotYet(\"<unit>\")): {missing:?}"
    );
    let stale: Vec<_> = table.iter().filter(|e| !routes.contains(e)).collect();
    assert!(
        stale.is_empty(),
        "parity entries for routes that don't exist: {stale:?}"
    );
    let unique: BTreeSet<_> = table.iter().collect();
    assert_eq!(unique.len(), table.len(), "a route is listed twice");
}

/// A theme may take any id the store allows, including a fixed name beside `{id}`
/// ([`fixed_theme_siblings`]). Where such a name and a `{id}` route give the same path, the
/// fixed path is what the router matches, so it must also take every method the `{id}` route
/// does, or that theme's request answers 405 instead of reaching it. (A fixed path matches
/// first only where the whole path is registered: a deeper path, such as `import/lineage`,
/// still reaches the `{id}` route, which the admin delete test checks for each name.)
#[test]
fn a_fixed_path_beside_a_theme_id_takes_every_method_its_id_route_does() {
    let routes = admin_routes();
    let siblings = fixed_theme_siblings();
    assert!(
        siblings.contains("import") && siblings.contains("deleted"),
        "{siblings:?}"
    );
    let registered: BTreeSet<&(String, String)> = routes.iter().collect();
    let paths: BTreeSet<&str> = routes.iter().map(|(_, path)| path.as_str()).collect();
    let mut shadowed = Vec::new();
    for (method, path) in &routes {
        // A route with a parameter (whatever its name) in the theme-id position.
        let Some((first, rest)) = path
            .strip_prefix(THEMES)
            .map(|tail| tail.split_at(tail.find('/').unwrap_or(tail.len())))
        else {
            continue;
        };
        if !first.starts_with('{') {
            continue;
        }
        for name in &siblings {
            let fixed = format!("{THEMES}{name}{rest}");
            if paths.contains(fixed.as_str())
                && !registered.contains(&(method.clone(), fixed.clone()))
            {
                shadowed.push(format!("{method} {fixed} (theme {name:?})"));
            }
        }
    }
    assert!(
        shadowed.is_empty(),
        "fixed paths that take a theme's request without handling it (route the method to a \
         handler that serves the theme with that id): {shadowed:?}"
    );
}

#[test]
fn table_tools_and_served_tools_agree() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    let served: BTreeSet<String> = crate::mcp::tool_names(state).into_iter().collect();
    let named: BTreeSet<String> = ADMIN_PARITY
        .iter()
        .chain(VISITOR_PARITY)
        .filter_map(|e| match e.mcp {
            Coverage::Tools(tools) => Some(tools.iter().map(|t| (*t).to_owned())),
            _ => None,
        })
        .flatten()
        .collect();
    let unknown: Vec<_> = named.difference(&served).collect();
    assert!(
        unknown.is_empty(),
        "the table names tools that don't exist: {unknown:?}"
    );
    let unlisted: Vec<_> = served.difference(&named).collect();
    assert!(
        unlisted.is_empty(),
        "tools no parity entry names (say which admin route each mirrors): {unlisted:?}"
    );
}

#[test]
fn every_not_yet_names_its_unit_and_every_never_says_why() {
    for entry in ADMIN_PARITY {
        match entry.mcp {
            Coverage::Tools(tools) => assert!(!tools.is_empty(), "{entry:?}"),
            Coverage::NotYet(unit) => assert!(unit.starts_with("mcp-"), "{entry:?}"),
            Coverage::Never(why) => assert!(why.len() > 20, "{entry:?}"),
        }
    }
}

/// Each [`VISITOR_PARITY`] entry is a real public route: a request with sample words
/// answers 200 with the search answer's own `no-store` and `noindex` (the front page, which a
/// lost `/?s=` route would fall through to, sends neither), through the router a visitor
/// reaches. A new entry needs its sample here.
#[tokio::test]
async fn every_visitor_entry_is_really_served() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    let sample = |path: &str| match path {
        "/?s=" => "/?s=garden",
        "/api/search" => "/api/search?q=garden",
        other => panic!("give {other} a sample request in this test"),
    };
    for entry in VISITOR_PARITY {
        let resp = router(state.clone())
            .oneshot(
                Request::builder()
                    .method(entry.method)
                    .uri(sample(entry.path))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{entry:?}");
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        match entry.path {
            "/?s=" => {
                assert_eq!(
                    header("cache-control").as_deref(),
                    Some("no-store"),
                    "{entry:?}"
                );
                assert_eq!(
                    header("x-robots-tag").as_deref(),
                    Some("noindex"),
                    "{entry:?}"
                );
            }
            "/api/search" => assert!(
                header("content-type").is_some_and(|t| t.starts_with("application/json")),
                "{entry:?}"
            ),
            other => panic!("say what {other} answers with in this test"),
        }
    }
}

/// The scanner's reading against the router: each scanned method + path is routed
/// (an unauthenticated request is refused by the route itself, not 404/405 from the
/// fallbacks).
#[tokio::test]
async fn every_scanned_route_is_really_routed() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    for (method, path) in admin_routes() {
        let uri = path
            .replace("{location}", "primary")
            .replace("{action}", "approve")
            .replace("{id}", "1");
        let resp = router(state.clone())
            .oneshot(
                Request::builder()
                    .method(method.as_str())
                    .uri(&uri)
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            !matches!(
                resp.status(),
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {uri} answered {}",
            resp.status()
        );
    }
}

/// A table with uncovered units, for the sentence's shape now that the real table has
/// none: two rows of one unit, one of another, and a covered row between them.
const SOME_NOT_YET: &[super::Entry] = &[
    super::Entry {
        method: "GET",
        path: "/admin/api/a",
        mcp: Coverage::NotYet("mcp-alpha"),
    },
    super::Entry {
        method: "GET",
        path: "/admin/api/me",
        mcp: Coverage::Tools(&["whoami"]),
    },
    super::Entry {
        method: "GET",
        path: "/admin/api/b",
        mcp: Coverage::NotYet("mcp-beta"),
    },
    super::Entry {
        method: "PUT",
        path: "/admin/api/a",
        mcp: Coverage::NotYet("mcp-alpha"),
    },
];

#[test]
fn the_not_yet_sentence_names_every_uncovered_unit_once_and_nothing_covered() {
    let sentence = super::not_yet_sentence(SOME_NOT_YET).expect("the table has uncovered units");
    assert_eq!(super::not_yet_areas(SOME_NOT_YET), vec!["alpha", "beta"]);
    let listed = sentence
        .split_once(": ")
        .and_then(|(_, list)| list.strip_suffix('.'))
        .expect("the sentence ends with its list");
    assert_eq!(
        listed.split(", ").collect::<Vec<_>>(),
        vec!["alpha", "beta"]
    );

    // The real table: its sentence lists exactly its uncovered units, if any.
    let mut units: Vec<&str> = Vec::new();
    for entry in ADMIN_PARITY {
        if let Coverage::NotYet(unit) = entry.mcp
            && !units.contains(&unit)
        {
            units.push(unit);
        }
    }
    let areas: Vec<&str> = units.iter().map(|u| u.trim_start_matches("mcp-")).collect();
    assert_eq!(super::not_yet_areas(ADMIN_PARITY), areas);
    assert_eq!(
        super::not_yet_sentence(ADMIN_PARITY).is_none(),
        areas.is_empty()
    );
}

#[test]
fn the_instructions_drop_the_not_yet_sentence_once_everything_is_covered() {
    use super::{Entry, Tools};
    let covered = [Entry {
        method: "GET",
        path: "/admin/api/me",
        mcp: Tools(&["whoami"]),
    }];
    assert_eq!(super::not_yet_sentence(&covered), None);
    assert_eq!(crate::mcp::instructions(&covered), crate::mcp::INSTRUCTIONS);
    let partial = crate::mcp::instructions(SOME_NOT_YET);
    assert!(partial.starts_with(crate::mcp::INSTRUCTIONS));
    assert!(partial.ends_with(&super::not_yet_sentence(SOME_NOT_YET).unwrap()));
}
