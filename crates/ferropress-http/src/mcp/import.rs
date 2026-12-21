//! WordPress import tools. They run the jobs the admin's Tools › Import screen runs
//! ([`crate::import::jobs`]), as the token's user. Only Administrators may import
//! ([`Importer`]): every tool answers anyone else `forbidden`, "only Administrators can
//! import a WordPress export", as the admin's routes do. The tools stay in `tools/list`
//! for every token, as every role-gated tool does: the server's tool list is the same
//! for all callers.
//!
//! An import can take minutes (every image is downloaded), longer than an MCP call
//! should block. `import_wordpress` starts the job and waits up to [`WAIT`] for it; a
//! job still running then is answered as running, and `get_import_job` waits for it
//! again, as often as needed. `cancel_import_job` stops one; while one runs, a start
//! is refused with the running job (`running_job`), to wait for or cancel.
//!
//! The old site's uploads folder, when the site no longer serves its files, is too large
//! for one call: `add_import_archive` takes it in parts, as the admin's upload does, and
//! `import_wordpress` names it (`uploads_archive_id`).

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
use crate::import::Importer;
use crate::import::jobs::{
    ArchiveInfo, FindingsQuery, MAX_EXPORT_BYTES, MAX_PART_BYTES, StartImport, StartRefused,
    busy_message,
};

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
    /// Convert every post and page again whose export entry is unchanged since an earlier
    /// import of this export, so they take this version's conversion (an upgrade made
    /// columns into layouts, say). What was edited here since is reported and left alone
    /// unless overwrite. Without it, a re-run converts again only what this version
    /// carries over better than the one that imported it (reported as reconverted).
    #[serde(default)]
    pub reconvert: bool,
    /// Download the images posts show from other sites (a CDN, an image host) into this
    /// site's media library, so they stay images (external_image_fetched). Without it
    /// they become links to where they were (external_image). Public addresses only; a
    /// failed download stays a link (external_image_not_fetched). The dry run predicts
    /// the downloads and makes none.
    #[serde(default)]
    pub fetch_external_images: bool,
    /// The role a new author's account gets: subscriber, contributor, author (the
    /// default), editor or administrator.
    #[serde(default)]
    pub author_role: Option<String>,
    /// The page that listed the posts on the old site, by its path there (blog, or
    /// news/blog for a page under another): made this site's posts page
    /// (reading.page_for_posts) once the pages are imported. WordPress exports don't
    /// include it. It must be a published page of the export.
    #[serde(default)]
    pub posts_page: Option<String>,
    /// The archive of the old site's wp-content/uploads folder to read files from
    /// (archive.id of add_import_archive, once it is ready), for a site that no longer
    /// serves them. A file the archive lacks is fetched from its URL as without one.
    #[serde(default)]
    pub uploads_archive_id: Option<String>,
    /// Findings per answer (default 50, at most 500).
    #[serde(default)]
    pub findings_limit: Option<usize>,
}

/// `add_import_archive` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct AddImportArchive {
    /// The archive this part belongs to, from the call that announced it. Leave it out
    /// to announce a new one.
    #[serde(default)]
    pub archive_id: Option<String>,
    /// The whole archive's size in bytes (announcing one; default: the size of
    /// data_base64, for an archive sent in one call). At most 4 GiB.
    #[serde(default)]
    pub size: Option<u64>,
    /// The archive's file name, shown in the admin (announcing one).
    #[serde(default)]
    pub file_name: Option<String>,
    /// Where in the archive this part starts, in bytes: archive.received of the last
    /// answer. Required with archive_id.
    #[serde(default)]
    pub offset: Option<u64>,
    /// The part's bytes, base64-encoded (standard alphabet, padded): at most 16 MiB of
    /// them before encoding. May be left out when announcing.
    #[serde(default)]
    pub data_base64: Option<String>,
}

/// `delete_import_archive` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct DeleteImportArchive {
    /// The archive's id, from add_import_archive.
    pub archive_id: String,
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

/// `cancel_import_job` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CancelImportJob {
    /// The running job's id, from import_wordpress, list_import_jobs, or the
    /// running_job of a refused import_wordpress.
    pub job_id: String,
}

#[tool_router(router = import_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Import a WordPress export (WXR, from WordPress › Tools › Export) into this site: its authors, categories and tags, images, posts and pages, comments, menus, and redirects from the old addresses. Run it with dry_run first: it plans everything and writes nothing, and its report says what would be created, updated or skipped and what would change on the way (findings: error = not imported, warning = changed or lost, note = carried over in another form). Then run it again without dry_run (pass the upload_id the dry run answered instead of the file). Running it again later changes only what changed in the export; what was edited here since is a conflict, left alone unless overwrite. A post or page whose entry is unchanged is converted again when this version carries it over better than the one that imported it (finding reconverted, saying why); pass reconvert to convert every unchanged one again. A WordPress export doesn't include which page listed the posts: pass posts_page (that page's path on the old site, like blog) to make it this site's posts page; the report says whether it was set (posts_page_set) or why not. PDF, text and CSV files become site files at their old address, and links to a path a site file holds stay on this site; other file types are only reported (non_image_attachment). Images and files are downloaded from their URLs (public addresses only); if the old site no longer serves them, send an archive of its wp-content/uploads folder with add_import_archive first and pass its id as uploads_archive_id. Images posts show from other sites become links unless fetch_external_images. Waits up to 20 seconds: a job still running is answered with status \"running\" and its progress; call get_import_job until it has ended (\"done\", \"cancelled\" or \"failed\"). Answers the job: result.tally per kind of object, result.codes (each finding code and how often), and a page of findings. One import runs at a time on a site: while another runs, this is refused as a conflict whose running_job says whose it is, on which export and how far it has got (wait for it with get_import_job, or stop it with cancel_import_job), and whose upload_id runs this export later. Administrators only; exports up to 64 MiB."
    )]
    async fn import_wordpress(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ImportWordpress>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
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
        let name = file_name(args.file_name.as_deref(), "export.xml");
        let (upload_id, upload) = match (args.content, args.content_base64, args.upload_id) {
            (_, _, Some(id)) => (id, None),
            (Some(text), _, _) => match jobs.upload(&importer, &name, text.into_bytes()).await {
                Ok(u) => (u.id.clone(), Some(u)),
                Err(e) => return Ok(refused(e.on_field("content"))),
            },
            (None, Some(data), None) => {
                let bytes = match decode(&data, "content_base64", MAX_EXPORT_BYTES, || {
                    format!(
                        "the export is larger than {} MiB; import it with the command line (ferropress-server import wordpress)",
                        MAX_EXPORT_BYTES >> 20
                    )
                }) {
                    Ok(b) => b,
                    Err(e) => return Ok(refused(e)),
                };
                match jobs.upload(&importer, &name, bytes).await {
                    Ok(u) => (u.id.clone(), Some(u)),
                    Err(e) => return Ok(refused(e.on_field("content_base64"))),
                }
            }
            (None, None, None) => unreachable!("exactly one was given"),
        };
        let started = jobs.start(
            &self.state,
            &importer,
            StartImport {
                upload_id,
                dry_run: args.dry_run,
                overwrite: args.overwrite,
                reconvert: args.reconvert,
                fetch_external_images: args.fetch_external_images,
                author_role: args.author_role,
                posts_page: args.posts_page,
                uploads_archive_id: args.uploads_archive_id,
            },
        );
        let job = match started {
            Ok(job) => job,
            Err(e) => return Ok(refused_start(e, upload.as_ref().map(|u| u.id.as_str()))),
        };
        let query = FindingsQuery {
            offset: None,
            limit: Some(args.findings_limit.unwrap_or(DEFAULT_FINDINGS)),
            level: None,
        };
        reply(
            jobs.get(&importer, &job.id, &query, WAIT)
                .await
                .map(|job| json!({ "job": job })),
        )
    }

    #[tool(
        description = "Send an archive of the old site's wp-content/uploads folder (zip or tar.gz, up to 4 GiB), for import_wordpress to read images and files from when the old site no longer serves them. The folder may be the archive's top (year folders), uploads/, or wp-content/uploads/. An archive of up to 16 MiB goes in one call: data_base64 alone. A larger one goes in parts of up to 16 MiB each: announce it with its size, then call again with archive.id as archive_id, offset (archive.received of the last answer) and data_base64 until archive.ready is true; for a large one, run a script that makes these calls. A part whose answer was lost can be sent again. The part that completes it has it read: archive.files says how many files it holds; an archive that can't be used is refused with the reason and dropped. Then pass archive.id to import_wordpress as uploads_archive_id, for the dry run and the import. You have one at a time (a new one replaces it); it is dropped once an import with it has finished, or an hour after its last use. Administrators only."
    )]
    async fn add_import_archive(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<AddImportArchive>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
        reply(
            self.add_part(&importer, args)
                .await
                .map(|archive| json!({ "archive": archive })),
        )
    }

    #[tool(
        description = "Drop an uploads archive sent with add_import_archive (archive_id), whole or partly sent, without waiting for it to be dropped by itself. An import already reading it finishes with it. Administrators only, and only your own."
    )]
    async fn delete_import_archive(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<DeleteImportArchive>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
        reply(
            self.state
                .imports
                .drop_archive(&importer, &args.archive_id)
                .map(|()| json!({ "deleted": args.archive_id })),
        )
    }

    #[tool(
        description = "An import job (job_id from import_wordpress or list_import_jobs). While it runs, waits up to 20 seconds for it to finish and answers its status (\"running\", \"done\", \"cancelled\" or \"failed\"; cancelled_by says who cancelled it) and progress (the step, and how many of its objects are done). Once done, answers what it did (result: tally, codes) and a page of its findings: page with findings_offset and findings_limit, or ask for one level (error, warning, note). Any import on the site, whoever started it. Administrators only. Finished jobs are kept for an hour.",
        annotations(read_only_hint = true)
    )]
    async fn get_import_job(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<GetImportJob>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
        let query = FindingsQuery {
            offset: args.findings_offset,
            limit: Some(args.findings_limit.unwrap_or(DEFAULT_FINDINGS)),
            level: args.level,
        };
        reply(
            self.state
                .imports
                .get(&importer, &args.job_id, &query, WAIT)
                .await
                .map(|job| json!({ "job": job })),
        )
    }

    #[tool(
        description = "The import jobs on this site from the last hour, newest first, without their findings, whoever started them. Administrators only. Each has its id (for get_import_job), status, whether it was a dry run, its export, and its result's tally.",
        annotations(read_only_hint = true)
    )]
    async fn list_import_jobs(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
        reply(Ok::<_, AdminError>(
            json!({ "jobs": self.state.imports.list(&importer) }),
        ))
    }

    #[tool(
        description = "Cancel a running import job (job_id from import_wordpress, list_import_jobs, or a refused import_wordpress's running_job), whoever started it. It stops before its next object: what it imported before then stays, recorded, and running the same export again finishes it. Waits up to 20 seconds for it to stop and answers the job: status \"cancelled\" with the result of what it did, and a finding import_cancelled naming the step it stopped in (or still \"running\" with cancelled_by set; get_import_job waits for it again; or \"done\" if it finished its last object before the cancel reached it). Refused as a conflict once the job has ended. Administrators only."
    )]
    async fn cancel_import_job(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CancelImportJob>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let importer = match Importer::authorize(&who) {
            Ok(i) => i,
            Err(e) => return Ok(refused(e)),
        };
        let jobs = &self.state.imports;
        if let Err(e) = jobs.cancel(&importer, &args.job_id) {
            return Ok(refused(e));
        }
        let query = FindingsQuery {
            offset: None,
            limit: Some(DEFAULT_FINDINGS),
            level: None,
        };
        reply(
            jobs.get(&importer, &args.job_id, &query, WAIT)
                .await
                .map(|job| json!({ "job": job })),
        )
    }
}

impl FerropressMcp {
    async fn add_part(
        &self,
        importer: &Importer,
        args: AddImportArchive,
    ) -> Result<ArchiveInfo, AdminError> {
        let missing = |field, why: &str| AdminError::BadRequest(why.to_owned()).on_field(field);
        let data = match args.data_base64.as_deref() {
            Some(data) => Some(decode(data, "data_base64", MAX_PART_BYTES, || {
                format!(
                    "a part of the archive may be at most {} MiB before encoding; send it in smaller ones",
                    MAX_PART_BYTES >> 20
                )
            })?),
            None => None,
        };
        let jobs = &self.state.imports;
        let Some(id) = args.archive_id else {
            if args.offset.is_some_and(|o| o != 0) {
                return Err(missing(
                    "archive_id",
                    "a part after the first needs the archive_id it belongs to",
                ));
            }
            let Some(size) = args.size.or(data.as_ref().map(|d| d.len() as u64)) else {
                return Err(missing(
                    "size",
                    "give the archive's size, or all of it as data_base64",
                ));
            };
            let name = file_name(args.file_name.as_deref(), "uploads");
            let archive = jobs.begin_archive(importer, &name, size).await?;
            return match data {
                Some(data) => {
                    jobs.add_to_archive(importer, &archive.id, 0, data.into())
                        .await
                }
                None => Ok(archive),
            };
        };
        let Some(offset) = args.offset else {
            return Err(missing(
                "offset",
                "say where in the archive this part starts",
            ));
        };
        let Some(data) = data else {
            return Err(missing("data_base64", "give the part's bytes"));
        };
        jobs.add_to_archive(importer, &id, offset, data.into())
            .await
    }
}

/// A refused start. A busy site's refusal holds the running job, to wait for or
/// cancel; one on an export just uploaded names the upload, to run it again later
/// without sending it again.
fn refused_start(e: StartRefused, upload_id: Option<&str>) -> CallToolResult {
    let (running, e) = match e {
        StartRefused::Busy(job) => {
            let e = AdminError::Conflict(busy_message(&job));
            (Some(job), e)
        }
        StartRefused::Invalid(e) => (None, e),
    };
    let mut result = refused(e);
    if let Some(body) = result.structured_content.as_mut() {
        if let Some(job) = running {
            body["running_job"] = json!(job);
        }
        if let Some(id) = upload_id {
            body["upload_id"] = json!(id);
        }
    }
    result
}

/// The bytes of argument `field` from base64, refused with `too_large` before decoding
/// when they are more than `max`.
fn decode(
    data: &str,
    field: &'static str,
    max: usize,
    too_large: impl Fn() -> String,
) -> Result<Vec<u8>, AdminError> {
    let data = data.trim();
    if data.len() / 4 * 3 > max + 2 {
        return Err(AdminError::BadRequest(too_large()).on_field(field));
    }
    STANDARD.decode(data).map_err(|e| {
        AdminError::BadRequest(format!("{field} is not valid base64: {e}")).on_field(field)
    })
}
