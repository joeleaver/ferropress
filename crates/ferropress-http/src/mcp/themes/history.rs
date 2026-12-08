//! Theme-editing tools that gate, publish, read history, compare, revert, rebase and export
//! (section 7.2), over [`crate::admin::themes::service`] like the rest of [`super`].

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};

use crate::AppState;
use crate::admin::themes::{service, wire};
use crate::admin::{AdminError, AuthedUser};

use super::super::reply::{caller, fits_in, reply};
use super::super::{FerropressMcp, MAX_REQUEST_BYTES};
use super::args::{
    Diff, Export, GetRevision, ListRevisions, Preview, Publish, Rebase, Revert, ThemeFrom,
};

#[tool_router(router = theme_history_router, vis = "pub(in crate::mcp)")]
impl FerropressMcp {
    #[tool(
        description = "Run the full validation gate on a theme as of `from` (default \"draft\"; or \"live\", \"base\", a revision number) without publishing: the manifest, every template, the render contract, asset references, and a sample of the site's own pages rendered with it. Answers `ok` (true when nothing blocks a publish), `problems` (each {severity \"error\"/\"warning\", check, path, line, page, message}) and `pages_rendered`.",
        annotations(read_only_hint = true)
    )]
    async fn validate_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeFrom { theme, from }): Parameters<ThemeFrom>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::validate(&self.state, &who, &theme, from.as_deref()).await)
    }

    #[tool(
        description = "Render one page of the site with a theme as of `from` (default \"draft\"; or \"live\", or a revision number), on the site's real content, without publishing or caching anything: what a visitor to `path` would get if that state were live. Answers `status` (200; 404 with the theme's not-found page; 500 when it failed to render), `html` (the document, or null on a 500) and `problems` (each {severity, check, path, line, page, message}: a render failure at its template and line, an output-size warning, stylesheet reference warnings, or the load error of a tree that does not load). Asset URLs in the HTML carry a preview token minted for you: for 15 minutes, or until the API token you called with is revoked, anyone holding the HTML can load that preview's pages and assets (nothing else), so share it as you would the draft. A draft that does not exist is not_found.",
        annotations(read_only_hint = true)
    )]
    async fn preview_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Preview { theme, path, from }): Parameters<Preview>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::preview_theme(&self.state, &who, &theme, &path, from.as_deref()).await)
    }

    #[tool(
        description = "Validate a theme's draft and publish it as the theme's next revision: the public site renders it within moments. Pass the draft's current `draft_version` and a `message` for the history. A failing gate is refused as invalid_input with the gate's `problems` (live keeps serving), as is a draft with conflicts still to resolve; a stale draft, or a deploy waiting for its rebase, is a conflict (rebase_theme, then publish again). Answers the revision (`number`, `parent`, `source`, `message`, `author`, `via_token`, `created_at`, `base_hash`, `tree_hash`, `changes` {added, modified, deleted}, …) and the gate's `warnings`."
    )]
    async fn publish_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Publish {
            theme,
            draft_version,
            message,
        }): Parameters<Publish>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = wire::PublishDraft {
            draft_version,
            message,
        };
        reply(service::publish(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "A theme's timeline, newest first: `theme` {id, name, live, head, deleted_at (when it was deleted, epoch milliseconds, or null: a deleted theme's timeline stays readable)}, `pending_deploy` (a deploy waiting for its conflicts to be resolved, or null) and `revisions` (each with `number`, `source` \"deploy\"/\"admin\"/\"mcp\"/\"revert\"/\"fork\"/\"import\", `message`, `author`, `via_token`, `created_at`, `changes`, `reverted_to`, …). Page with `limit` (default 20) and `before`; filter with `source`.",
        annotations(read_only_hint = true)
    )]
    async fn list_theme_revisions(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ListRevisions {
            theme,
            limit,
            before,
            source,
        }): Parameters<ListRevisions>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list_revisions(&self.state, &who, &theme, limit, before, source.as_deref())
                .await,
        )
    }

    #[tool(
        description = "One revision of a theme: its record (as list_theme_revisions gives it), its `files` ({path, size, sha256}) and its `audit` rows ({author, via_token, action, paths, at}: its own publish or revert, and the draft changes it published).",
        annotations(read_only_hint = true)
    )]
    async fn get_theme_revision(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(GetRevision { theme, revision }): Parameters<GetRevision>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get_revision(&self.state, &who, &theme, revision).await)
    }

    #[tool(
        description = "Compare two states of a theme: `from` and `to` are each \"live\", \"draft\", \"base\" (the file base of the other side), a revision number, or another theme's revision as \"<theme>@<number>\" or \"<theme>@live\" (to compare a copy made with fork_theme with the theme it came from: get_theme_lineage names them). Answers `files`, each changed path with its `status` (\"added\"/\"modified\"/\"deleted\") and a git-style unified `patch`, or for a binary file (an image or a font) `binary` {old_size, new_size, old_sha256, new_sha256}. \"base\" → \"live\" shows the site's live edits to a file theme.",
        annotations(read_only_hint = true)
    )]
    async fn diff_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Diff { theme, from, to }): Parameters<Diff>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::diff(&self.state, &who, &theme, &from, &to).await)
    }

    #[tool(
        description = "Go back to an earlier revision of a theme `to`, as a new revision through the validation gate (history is never rewritten). When that revision sits on older files than the newest, `mode` is required: \"edits_only\" re-applies its edits onto the newest files, \"exact\" restores its whole tree; the refusal says what differs. Answers the new revision and the gate's `warnings`; or, with `into_draft` (or when an edits_only revert conflicts), `{draft_version, conflicts}` to review, resolve and publish yourself."
    )]
    async fn revert_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<Revert>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let (theme, request): (String, wire::RevertTo) = args.into();
        reply(service::revert(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "Bring a theme's draft up to date (starting one if there is none). With `onto_disk_base` (list_themes' `base.this_server_base`), onto this server's own files. With `onto_live: true`, onto the current live revision and a deploy's new files waiting for their rebase. With neither: when list_themes shows `base.this_server` \"older\" and no deploy is waiting (`pending_rebase` null; a deploy brought back files the site had already seen, as a git revert does, and nothing went live), onto those files, as if their base had been passed; otherwise onto the live revision and a waiting deploy's files. Nothing goes live until the draft is published. Answers `onto_disk_base` (the base of this server's files it rebased onto, or null for the live revision), `draft_version`, `merged` (paths the rebase changed in the draft), `conflicts` ({path, base_sha256, ours_sha256, theirs_sha256}: resolve each with resolve_theme_conflicts, or by writing the file) and `older_versions` (paths taken back to an earlier version, to check)."
    )]
    async fn rebase_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Rebase {
            theme,
            onto_disk_base,
            onto_live,
        }): Parameters<Rebase>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = wire::RebaseDraft {
            onto_disk_base,
            onto_live,
        };
        reply(service::rebase(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "Export a theme's changes against its file base, to commit them to the theme's git repo: `from` is \"live\" (the default), \"draft\" or a revision number. Answers `base_hash` (the tree hash of the folder it applies to: compare it with `ferropress-server theme base-hash <dir>`; a store-owned theme's is the empty tree's, so it applies to an empty folder), `tree_hash` (the folder's hash once applied), `patch` (a git-style diff with paths relative to the theme folder: `git apply --directory=themes/<id>` from the repo root; an image, a font or other binary file is in it whole, as a git binary patch) and `files` ({path, status, binary, size, encoding \"utf8\", content}: a text file's content; a binary file has none, as the patch holds it, and `read_theme_file` with the same `from` answers its bytes base64; a deleted file has no size or content). With `format` \"zip\" it answers `zip_base64` instead, a zip archive of the files in a folder named for the theme: `scope` \"changes\" (the default) holds the changed files, the deleted ones listed in `deleted`; \"theme\" holds every file, a whole theme folder import_theme takes; with `paths`, `base_hash`, `tree_hash`, `from`, `revision` and `scope`. An answer larger than the largest request MCP accepts (about 193 MiB of JSON) is refused: download the patch or the zip from the admin instead. Once the exported files are deployed, the site's live edits to them dissolve into the new base.",
        annotations(read_only_hint = true)
    )]
    async fn export_theme_changes(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Export {
            theme,
            from,
            format,
            scope,
        }): Parameters<Export>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            export_answer(
                &self.state,
                &who,
                &theme,
                from.as_deref(),
                format.as_deref(),
                scope.as_deref(),
                MAX_EXPORT_ANSWER_BYTES,
            )
            .await,
        )
    }
}

/// What `export_theme_changes` answers: a patch or a zip.
#[derive(serde::Serialize)]
#[serde(untagged)]
pub(in crate::mcp) enum ExportAnswer {
    Patch(wire::ExportDto),
    Zip(wire::ZipExportDto),
}

/// The export `export_theme_changes` answers for `theme` in `format`, refused when it is over
/// `limit` bytes as JSON (the tool's limit is [`MAX_EXPORT_ANSWER_BYTES`]).
pub(in crate::mcp) async fn export_answer(
    state: &AppState,
    who: &AuthedUser,
    theme: &str,
    from: Option<&str>,
    format: Option<&str>,
    scope: Option<&str>,
    limit: usize,
) -> Result<ExportAnswer, AdminError> {
    match format.map(str::trim) {
        None | Some("patch") => match scope {
            Some(_) => Err(AdminError::BadRequest(
                "a patch is always the changes against the base; scope is for format \"zip\""
                    .to_owned(),
            )
            .on_field("scope")),
            None => {
                let export = service::export(state, who, theme, from).await?;
                bounded(ExportAnswer::Patch(export), theme, limit)
            }
        },
        Some("zip") => {
            let zip = service::export_zip(state, who, theme, from, scope).await?;
            bounded(ExportAnswer::Zip(service::zip_dto(zip)), theme, limit)
        }
        Some(other) => Err(AdminError::BadRequest(format!(
            "format {other:?} is not offered: use patch or zip"
        ))
        .on_field("format")),
    }
}

/// The most `export_theme_changes` answers, as JSON: as much as an agent may send in one
/// request, so a whole-theme zip the size `import_theme` takes fits too (unless its
/// listing of paths is itself very long). A larger export is downloaded from the admin.
const MAX_EXPORT_ANSWER_BYTES: usize = MAX_REQUEST_BYTES;

/// An export of theme `theme` (a patch or a zip), if it is at most `limit` bytes as JSON;
/// refused otherwise, saying where to get an export that large.
fn bounded<T: serde::Serialize>(export: T, theme: &str, limit: usize) -> Result<T, AdminError> {
    if fits_in(&export, limit) {
        return Ok(export);
    }
    Err(AdminError::BadRequest(format!(
        "theme {theme}'s export is over {limit} bytes as JSON, more than one answer carries: \
         download it from the admin (GET /admin/api/themes/{theme}/export?format=&scope=&from=), \
         or on the server run `ferropress-server theme export` for the live changes"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tool's description, `docs/mcp.md` and the surface design give the limit in MiB:
    /// change them with it.
    #[test]
    fn the_answer_limit_is_the_one_the_docs_give() {
        assert_eq!(
            (MAX_EXPORT_ANSWER_BYTES as f64 / f64::from(1 << 20)).round(),
            193.0
        );
    }

    /// Fails while an export of any size is answered.
    #[test]
    fn an_export_over_the_limit_is_refused_saying_where_to_get_it() {
        let export = wire::ExportDto {
            theme: "t".to_owned(),
            from: "live",
            revision: Some(2),
            base_hash: String::new(),
            tree_hash: String::new(),
            patch: "x".repeat(1000),
            files: Vec::new(),
        };
        assert!(bounded(export.clone(), "t", 2000).is_ok());
        let AdminError::BadRequest(message) = bounded(export, "t", 1000).unwrap_err() else {
            panic!("not a bad request");
        };
        assert!(message.contains("/admin/api/themes/t/export"), "{message}");
    }
}
