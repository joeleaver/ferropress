//! WordPress import tools. They run the jobs the admin's Tools › Import screen runs
//! ([`crate::import::jobs`]), as the token's user (`ImportContent`: Authors and up), so
//! an import writes only what that user's role may write, and a refusal reads as it
//! does in the admin.
//!
//! An import can take minutes (every image is downloaded), longer than an MCP call
//! should block. `import_wordpress` starts the job and waits up to [`WAIT`] for it; a
//! job still running then is answered as running, and `get_import_job` waits for it
//! again, as often as needed.

use std::time::Duration;

use axum::http::request::Parts;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::AdminError;
use crate::admin::import::file_name;
use crate::import::jobs::{FindingsQuery, MAX_EXPORT_BYTES, StartImport};

use super::FerropressMcp;
use super::reply::{caller, refused, reply};

/// How long a call waits for a job to finish before answering it as running.
const WAIT: Duration = Duration::from_secs(20);
/// Findings per answer when the caller does not say: enough to act on, small enough
/// for an agent's context.
const DEFAULT_FINDINGS: usize = 50;

/// `import_wordpress` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ImportWordpress {
    /// The export (WordPress › Tools › Export, a .xml file) as its text. Give exactly
    /// one of content, content_base64 and upload_id.
    #[serde(default)]
    pub content: Option<String>,
    /// The export file's bytes, base64-encoded (standard alphabet, padded).
    #[serde(default)]
    pub content_base64: Option<String>,
    /// The upload_id an earlier import_wordpress answered: the same export again
    /// without sending it again (for the import after a dry run). Kept for an hour
    /// after its last use.
    #[serde(default)]
    pub upload_id: Option<String>,
    /// The export's file name, shown in the admin's list of imports.
    #[serde(default)]
    pub file_name: Option<String>,
    /// Plan and report everything, write nothing, download nothing. Do this first.
    #[serde(default)]
    pub dry_run: bool,
    /// Replace what was edited here since an earlier import of this export, and bring
    /// back what was deleted. Without it those are reported as conflicts and left alone.
    #[serde(default)]
    pub overwrite: bool,
    /// The role a new author's account gets: subscriber, contributor, author (the
    /// default), editor or administrator. Making accounts needs an administrator.
    #[serde(default)]
    pub author_role: Option<String>,
    /// Import what you may and skip the rest. Without it, an import you would be
    /// refused anything (accounts, categories, menus, redirects, other authors' posts)
    /// writes nothing and answers result.stopped with result.not_permitted.
    #[serde(default)]
    pub skip_not_permitted: bool,
    /// Findings per answer (default 50, at most 500).
    #[serde(default)]
    pub findings_limit: Option<usize>,
}

/// `get_import_job` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct GetImportJob {
    /// The job's id, from import_wordpress or list_import_jobs.
    pub job_id: String,
    /// The first finding to answer (default 0).
    #[serde(default)]
    pub findings_offset: Option<usize>,
    /// Findings per answer (default 50, at most 500).
    #[serde(default)]
    pub findings_limit: Option<usize>,
    /// Only findings of this level: error, warning or note.
    #[serde(default)]
    pub level: Option<String>,
}

#[tool_router(router = import_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Import a WordPress export (WXR, from WordPress › Tools › Export) into this site: its authors, categories and tags, images, posts and pages, comments, menus, and redirects from the old addresses. Run it with dry_run first: it plans everything and writes nothing, and its report says what would be created, updated or skipped and what would change on the way (findings: error = not imported, warning = changed or lost, note = carried over in another form). Then run it again without dry_run (pass the upload_id the dry run answered instead of the file). Running it again later changes only what changed in the export; what was edited here since is a conflict, left alone unless overwrite. Images are downloaded from their URLs (public addresses only). Waits up to 20 seconds: a job still running is answered with status \"running\" and its progress; call get_import_job until it is \"done\". Answers the job: result.tally per kind of object, result.codes (each finding code and how often), result.not_permitted, and a page of findings. If result.stopped, nothing was written: you may not do all the import needs (not_permitted says what); run it with skip_not_permitted to import the rest. One import runs at a time on a site. Authors and up; exports up to 64 MiB."
    )]
    async fn import_wordpress(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ImportWordpress>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let jobs = &self.state.imports;
        let given = [
            args.content.is_some(),
            args.content_base64.is_some(),
            args.upload_id.is_some(),
        ];
        if given.iter().filter(|g| **g).count() != 1 {
            return Ok(refused(AdminError::BadRequest(
                "give exactly one of content, content_base64 and upload_id".to_owned(),
            )));
        }
        let name = file_name(args.file_name.as_deref());
        let (upload_id, upload) = match (args.content, args.content_base64, args.upload_id) {
            (_, _, Some(id)) => (id, None),
            (Some(text), _, _) => match jobs.upload(&who, &name, text.into_bytes()).await {
                Ok(u) => (u.id.clone(), Some(u)),
                Err(e) => return Ok(refused(e.on_field("content"))),
            },
            (None, Some(data), None) => {
                let bytes = match decode(&data) {
                    Ok(b) => b,
                    Err(e) => return Ok(refused(e)),
                };
                match jobs.upload(&who, &name, bytes).await {
                    Ok(u) => (u.id.clone(), Some(u)),
                    Err(e) => return Ok(refused(e.on_field("content_base64"))),
                }
            }
            (None, None, None) => unreachable!("exactly one was given"),
        };
        let started = jobs.start(
            &self.state,
            &who,
            StartImport {
                upload_id,
                dry_run: args.dry_run,
                overwrite: args.overwrite,
                author_role: args.author_role,
                skip_not_permitted: args.skip_not_permitted,
            },
        );
        let job = match started {
            Ok(job) => job,
            // The export stays uploaded: say how to use it again.
            Err(e) => {
                return Ok(match upload {
                    Some(u) => refused_with_upload(e, &u.id),
                    None => refused(e),
                });
            }
        };
        let query = FindingsQuery {
            offset: None,
            limit: Some(args.findings_limit.unwrap_or(DEFAULT_FINDINGS)),
            level: None,
        };
        reply(
            jobs.get(&who, &job.id, &query, WAIT)
                .await
                .map(|job| json!({ "job": job })),
        )
    }

    #[tool(
        description = "An import job (job_id from import_wordpress or list_import_jobs). While it runs, waits up to 20 seconds for it to finish and answers its status (\"running\", \"done\" or \"failed\") and progress (the step, and how many of its objects are done). Once done, answers what it did (result: tally, codes, not_permitted, stopped) and a page of its findings: page with findings_offset and findings_limit, or ask for one level (error, warning, note). Your own jobs; an administrator sees everyone's. Finished jobs are kept for an hour.",
        annotations(read_only_hint = true)
    )]
    async fn get_import_job(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<GetImportJob>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        if let Err(e) = who.require(ferropress_core::role::Capability::ImportContent) {
            return Ok(refused(e));
        }
        let query = FindingsQuery {
            offset: args.findings_offset,
            limit: Some(args.findings_limit.unwrap_or(DEFAULT_FINDINGS)),
            level: args.level,
        };
        reply(
            self.state
                .imports
                .get(&who, &args.job_id, &query, WAIT)
                .await
                .map(|job| json!({ "job": job })),
        )
    }

    #[tool(
        description = "The import jobs on this site from the last hour, newest first, without their findings: your own, or everyone's for an administrator. Each has its id (for get_import_job), status, whether it was a dry run, its export, and its result's tally.",
        annotations(read_only_hint = true)
    )]
    async fn list_import_jobs(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        if let Err(e) = who.require(ferropress_core::role::Capability::ImportContent) {
            return Ok(refused(e));
        }
        reply(Ok::<_, AdminError>(
            json!({ "jobs": self.state.imports.list(&who) }),
        ))
    }
}

/// A refusal to start a job on an export just uploaded, naming the upload to use again.
fn refused_with_upload(e: AdminError, upload_id: &str) -> CallToolResult {
    let mut result = refused(e);
    if let Some(body) = result.structured_content.as_mut() {
        body["upload_id"] = json!(upload_id);
    }
    result
}

/// The export's bytes from base64, refused before decoding when too large.
fn decode(data: &str) -> Result<Vec<u8>, AdminError> {
    let data = data.trim();
    if data.len() / 4 * 3 > MAX_EXPORT_BYTES + 2 {
        return Err(AdminError::BadRequest(format!(
            "the export is larger than {} MiB; import it with the command line (ferropress-server import wordpress)",
            MAX_EXPORT_BYTES >> 20
        ))
        .on_field("content_base64"));
    }
    STANDARD.decode(data).map_err(|e| {
        AdminError::BadRequest(format!("content_base64 is not valid base64: {e}"))
            .on_field("content_base64")
    })
}
