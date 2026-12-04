//! [`Check::AssetUrlsResolve`]: a static scan of every template for literal `asset_url(…)`
//! calls. The boot probe already rejects a theme whose RENDERED branches reference a missing
//! asset; this scan also covers branches no probe shape reaches (a missing file there would
//! otherwise fail only that live page).

use super::{Check, Finding, ThemeUnderCheck};

/// One finding per template and asset path it names with a literal `asset_url(…)` that the
/// theme does not ship.
pub(super) fn asset_urls_resolve(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (template, source) in &theme.templates {
        // One finding per missing path per template, however often the template names it.
        let mut seen = std::collections::BTreeSet::new();
        for path in literal_asset_refs(source) {
            if !theme.asset_paths.contains(&path) && seen.insert(path.clone()) {
                findings.push(Finding {
                    check: Check::AssetUrlsResolve,
                    template: template.clone(),
                    message: format!(
                        "references asset_url({path:?}), but the theme ships no assets/{path} \
                         (shipped: {:?})",
                        theme.asset_paths
                    ),
                    subject: format!("asset {path}"),
                    rendered: None,
                });
            }
        }
    }
    findings
}

/// The asset paths a template names with a LITERAL `asset_url("...")` / `asset_url('...')`
/// call, in order. A dynamic argument (`asset_url(name)`) is not a literal and is skipped.
pub(super) fn literal_asset_refs(source: &str) -> Vec<String> {
    let source = strip_template_comments(source);
    let mut refs = Vec::new();
    let mut rest = source.as_str();
    while let Some(at) = rest.find("asset_url(") {
        rest = &rest[at + "asset_url(".len()..];
        let arg = rest.trim_start();
        let Some(quote) = arg.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        if let Some(end) = arg[1..].find(quote) {
            refs.push(arg[1..1 + end].to_owned());
        }
    }
    refs
}

/// `source` without its `{# … #}` comments, which never render (an unclosed one runs to the
/// end, as MiniJinja would reject it anyway).
fn strip_template_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("{#") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("#}") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}
