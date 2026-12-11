//! Theme-editing tools (`docs/design/theme-editing-surface.md`, section 7.2): a theme's
//! files read, edited in a draft, validated, published, compared, reverted, rebased and
//! exported for git. Each tool calls [`crate::admin::themes::service`], the code the
//! admin's theme routes run, as the token's user. Every one needs `ManageThemes`
//! (Administrators), reads included, checked by the service from the user's current role.
//!
//! The tools split into reading and drafting (here), gating, history and export
//! ([`history`]), forks and lineage ([`lineage`]), zip import ([`archive`]), and deleting and
//! restoring a theme ([`delete`]).

mod archive;
mod args;
mod delete;
pub(in crate::mcp) mod history;
mod lineage;

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};

use crate::admin::themes::routes::ThemeList;
use crate::admin::themes::{service, wire};

use super::FerropressMcp;
use super::reply::{caller, reply};
use args::{ReadFile, ResetFiles, ResolveConflicts, ThemeDraft, ThemeFrom, ThemeOnly, WriteFiles};

#[tool_router(router = themes_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the site's themes, for editing their code (Administrators only). Each has `id`, `name`, `kind` (\"built_in\" can't be edited; \"files\" is a theme folder on the server, editable live; \"store\" lives only in the site's store), `active` (the theme the site renders), `customized` (live differs from its files), `live_revision` and `head`, `base` (a file theme's files against its live edits: `status` \"current\"/\"behind\"/\"conflict\", and `this_server_base`, the hash rebase_theme's `onto_disk_base` takes), `pending_rebase` (a deploy waiting for its conflicts to be resolved: rebase_theme, then resolve_theme_conflicts), `draft` (`version` to pass to the draft tools, `changed_paths`, `conflicts`, and `base`, the file base it sits on: equal to `pending_rebase.onto` once rebase_theme has brought the deploy in), `runtime_failures`, and `this_server` (what the server answering serves for a theme with stored revisions: `live`, the live revision it has loaded; `served`, the revision it serves, an earlier one when live doesn't load, with `load_error` saying why, or null when none loads; `fallback`, the revision a page the live templates fail on falls back to, or `fallback_error` saying why there is none; and `waiting`, what it is waiting for and trying again while it keeps serving `served`). Which theme the site uses is the `appearance.theme` setting (update_settings).",
        annotations(read_only_hint = true)
    )]
    async fn list_themes(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list_themes(&self.state, &who)
                .await
                .map(|themes| ThemeList { themes }),
        )
    }

    #[tool(
        description = "List a theme's files as of `from` (default \"live\"; or \"draft\", \"base\", a revision number), each with `path`, `size`, `sha256`, `kind` (\"manifest\"/\"template\"/\"asset\") and `status` against the file base that state sits on (\"unchanged\"/\"modified\"/\"added\"/\"deleted\", or \"conflict\" for a draft path still to resolve).",
        annotations(read_only_hint = true)
    )]
    async fn list_theme_files(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeFrom { theme, from }): Parameters<ThemeFrom>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::list_files(&self.state, &who, &theme, from.as_deref()).await)
    }

    #[tool(
        description = "Read one file of a theme as of `from` (default \"live\"; or \"draft\", \"base\", a revision number for the file as it was then). Answers `path`, `sha256`, `size`, `encoding` (\"utf8\": `content` is the text; \"base64\": an image or a font, or any file that isn't UTF-8) and `content`.",
        annotations(read_only_hint = true)
    )]
    async fn read_theme_file(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ReadFile { theme, path, from }): Parameters<ReadFile>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::read_file(&self.state, &who, &theme, &path, from.as_deref()).await)
    }

    #[tool(
        description = "Write and delete files in a theme's draft (the public site doesn't change until publish_theme). Pass the draft's current `draft_version` (0 starts a draft from live); a stale one is a conflict: read list_themes again. Each file is `{path, content}` (text), `{path, content_base64}` (how an image or a font is written: png jpg jpeg gif webp avif ico woff woff2 ttf otf under `assets/`, up to 16 MiB each, its bytes the format its extension names) or `{path, delete: true}`; writing a conflicted path resolves it. One call's request may be at most 32 MiB, so send large images and fonts in separate calls. Answers the new `draft_version` and a `quick_check` ({errors, warnings}: does the draft load, its templates compile, its sample pages render). The full gate runs on validate_theme and publish_theme."
    )]
    async fn write_theme_files(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<WriteFiles>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let (theme, request): (String, wire::WriteFiles) = args.into();
        reply(service::write_files(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "Throw a theme's draft away, with every unpublished change in it. Pass the draft's current `draft_version`; a stale one is a conflict. Live is untouched. Answers {}."
    )]
    async fn discard_theme_draft(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeDraft {
            theme,
            draft_version,
        }): Parameters<ThemeDraft>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::discard_draft(&self.state, &who, &theme, draft_version).await)
    }

    #[tool(
        description = "Put the file base's version of `paths` (every changed file if omitted) back into a file theme's draft, undoing the site's edits to them; a path the base lacks is deleted, and a conflicted path is resolved with the base's version. Pass the draft's current `draft_version` (0 starts a draft). A store-owned theme has no base and is refused. Answers the new `draft_version`."
    )]
    async fn reset_theme_files(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ResetFiles {
            theme,
            draft_version,
            paths,
        }): Parameters<ResetFiles>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = wire::ResetFiles {
            draft_version,
            paths,
        };
        reply(service::reset_files(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "Read each conflicted file of a theme with its three versions, to decide or merge it: `files`, each `{path, origin, base, ours, theirs, resolved, merged}`, where a side is `{path, sha256, size, encoding, content}` (\"utf8\" text, or \"base64\") or null where that side lacks the file. `base` is the version both sides started from. `origin` \"draft\" is a conflict held in the draft after rebase_theme or a revert (ours is the draft's version); \"deploy\" is a waiting deploy's conflict that the draft does not hold yet: what rebase_theme would ask when bringing it in (ours is the draft's version), or its conflict with live when there is no draft (ours is live's). theirs is the incoming version. `resolved` is null while the conflict is open, else how the draft resolved it: \"ours\", \"theirs\" or \"edited\" (a file written that is neither); it stays listed, and can be resolved again, until the draft is published. `merged` is a proposed line-level merge for a text file both sides have, `{content, conflicts}`: with `conflicts` 0 it is clean, to write as it is with write_theme_files; otherwise `content` marks each clash git-style (`<<<<<<< ours`, our lines, `=======`, their lines, `>>>>>>> theirs`), to edit before writing. Null for images and fonts, which never merge, and where a side lacks the file. Resolve with resolve_theme_conflicts, or write a merge with write_theme_files.",
        annotations(read_only_hint = true)
    )]
    async fn get_theme_conflicts(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeOnly { theme }): Parameters<ThemeOnly>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::conflicts(&self.state, &who, &theme).await)
    }

    #[tool(
        description = "Resolve conflicted files in a theme's draft after rebase_theme: for each `{path, keep}`, \"ours\" keeps the draft's version, \"theirs\" takes the incoming one (a deploy's files, or the newer live revision). A conflict already resolved, by either choice or by writing the file, can be resolved again: \"ours\" brings back the draft's own version exactly. A path get_theme_conflicts lists with `origin` \"deploy\" is refused: a newer deploy asks there, so rebase_theme first. To merge instead, write the merged file with write_theme_files (get_theme_conflicts proposes one). Pass the draft's current `draft_version`. Answers the new `draft_version` and the `conflicts` still left; publish_theme is refused until none are."
    )]
    async fn resolve_theme_conflicts(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ResolveConflicts {
            theme,
            draft_version,
            resolutions,
        }): Parameters<ResolveConflicts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = wire::ResolveConflicts {
            draft_version,
            resolutions: resolutions
                .into_iter()
                .map(|r| wire::ResolutionDto {
                    path: r.path,
                    keep: r.keep,
                })
                .collect(),
        };
        reply(service::resolve_conflicts(&self.state, &who, &theme, &request).await)
    }
}
