//! Form tools (`docs/design/forms.md`, 3.3). Each calls
//! [`crate::admin::forms::service`], the code the admin's Forms screen runs, as the
//! token's user: `ManageForms` (Editors and Administrators), but
//! `list_embeddable_forms`, which any author may call. A form's body is block-tree JSON
//! only: fields aren't Markdown. No tool here touches a form's actions.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use ferropress_core::forms::FormStatus;

use crate::admin::AdminError;
use crate::admin::forms::service::{self, FormArgs, FormPatch};

use super::FerropressMcp;
use super::reply::{caller, reply};

/// A form named by its uuid.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ByUuid {
    /// The form's uuid, from list_forms or create_form.
    pub uuid: String,
}

/// `create_form` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreateForm {
    /// Its title (the admin's name for it; at most 200 characters).
    pub title: String,
    /// "open" (takes submissions, the default) or "closed".
    #[serde(default)]
    pub status: Option<String>,
    /// The body as block-tree JSON: `{"schema_version": 1, "blocks": [...]}`, holding prose
    /// and layout blocks, `form_field` blocks (`{"type": "form_field", "name", "label",
    /// "help"?, "required"?, "label_hidden"?, "control": {"type": "text" | "email" |
    /// "textarea" | "number" | "url" | "tel" | "date" | "checkbox" | "choice" | "hidden",
    /// …}}`) and exactly one `{"type": "form_submit", "label"}`. Each block is
    /// `{"uid", "kind": {...}, "children"?}`.
    pub body: serde_json::Value,
    /// Its settings: `{"success_message", "redirect_to": {"kind": "post"|"page", "id"},
    /// "closed_message", "retention": {"days": N} | "forever", "antispam": {"min_seconds"}}`,
    /// every key optional. Omit for every default.
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
}

/// `update_form` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdateForm {
    pub uuid: String,
    /// The `rev` get_form answered: a form saved since is refused (conflict), so read it
    /// again and reapply.
    pub rev: u64,
    #[serde(default)]
    pub title: Option<String>,
    /// "open" or "closed".
    #[serde(default)]
    pub status: Option<String>,
    /// The whole new body, as block-tree JSON (create_form says its shape).
    #[serde(default)]
    pub body: Option<serde_json::Value>,
    /// The whole new settings object.
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
}

/// `duplicate_form` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct DuplicateForm {
    pub uuid: String,
    /// The copy's title; omitted: the original's with " (copy)".
    #[serde(default)]
    pub title: Option<String>,
}

fn status_of(status: Option<&str>) -> Result<Option<FormStatus>, AdminError> {
    status
        .map(|s| {
            FormStatus::parse(s.trim()).ok_or_else(|| {
                AdminError::BadRequest(format!("status {s:?}: use \"open\" or \"closed\""))
                    .on_field("status")
            })
        })
        .transpose()
}

#[tool_router(router = forms_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the site's forms (not those in the trash), newest first: each with its uuid, title, status (open or closed), rev, definition_version (bumped whenever its fields change), action_count, counts of its submissions (total, unread, suspect, spam) and embedded_in (the posts, pages and widgets that show it). Needs ManageForms (Editor or Administrator).",
        annotations(read_only_hint = true)
    )]
    async fn list_forms(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who, false)
                .await
                .map(|forms| json!({ "forms": forms })),
        )
    }

    #[tool(
        description = "List the forms in the trash, as list_forms shows them. Embeds of a trashed form render nothing. Needs ManageForms.",
        annotations(read_only_hint = true)
    )]
    async fn list_trashed_forms(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who, true)
                .await
                .map(|forms| json!({ "forms": forms })),
        )
    }

    #[tool(
        description = "List every form an author may embed: uuid, title, status and whether it is in the trash. To show a form in a post or page, put a block {\"type\": \"form_embed\", \"form\": \"<uuid>\"} in its block-tree JSON. Any role that writes content may call this.",
        annotations(read_only_hint = true)
    )]
    async fn list_embeddable_forms(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::embeddable(&self.state, &who)
                .await
                .map(|forms| json!({ "forms": forms })),
        )
    }

    #[tool(
        description = "Read one form (uuid from list_forms): what list_forms shows, plus its body (block-tree JSON), settings, actions (read-only here) and columns (the fields its submissions are listed under: current fields, then `earlier` ones older versions had). Needs ManageForms.",
        annotations(read_only_hint = true)
    )]
    async fn get_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ByUuid { uuid }): Parameters<ByUuid>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get(&self.state, &who, &uuid).await)
    }

    #[tool(
        description = "Create a form from block-tree JSON (see the body argument). Its rules: field names are [a-z][a-z0-9_]{0,62}, unique, never starting fp_; every field has a label; exactly one form_submit; at least one field that isn't hidden; at most 100 fields; and filled to their maximum lengths the fields fit in 1 MiB (the error names the biggest). Refused with the rule's own words. Answers the form as get_form does. Needs ManageForms."
    )]
    async fn create_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateForm>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let status = match status_of(args.status.as_deref()) {
            Ok(status) => status.unwrap_or(FormStatus::Open),
            Err(e) => return reply::<()>(Err(e)),
        };
        let form = FormArgs {
            title: args.title,
            status,
            body: args.body,
            settings: args.settings,
        };
        reply(service::create(&self.state, &who, form).await)
    }

    #[tool(
        description = "Change a form: give its uuid, the rev get_form answered, and only what changes (title, status, the whole body, the whole settings). Saving puts it live at once (forms have no drafts). Changing its fields makes a new definition version; stored submissions keep theirs. Never changes its actions. Refused when it was saved since (conflict: read it again), when it is in the trash, or when a rule fails (create_form lists them). Needs ManageForms."
    )]
    async fn update_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateForm>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let status = match status_of(args.status.as_deref()) {
            Ok(status) => status,
            Err(e) => return reply::<()>(Err(e)),
        };
        let patch = FormPatch {
            title: args.title,
            status,
            body: args.body,
            settings: args.settings,
        };
        reply(service::update(&self.state, &who, &args.uuid, args.rev, patch).await)
    }

    #[tool(
        description = "Copy a form as a new one: a new uuid, its body, settings and status, no submissions and no actions (an Administrator adds those to the copy deliberately). Answers the copy as get_form does. Needs ManageForms."
    )]
    async fn duplicate_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<DuplicateForm>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::duplicate(&self.state, &who, &args.uuid, args.title).await)
    }

    #[tool(
        description = "Move a form to the trash: its embeds render nothing and it takes no submissions while there; it keeps its status, submissions and actions. restore_form brings it back. Needs ManageForms."
    )]
    async fn delete_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ByUuid { uuid }): Parameters<ByUuid>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::trash(&self.state, &who, &uuid).await)
    }

    #[tool(
        description = "Bring a form back from the trash, open or closed as it was. Needs ManageForms."
    )]
    async fn restore_form(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ByUuid { uuid }): Parameters<ByUuid>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::restore(&self.state, &who, &uuid).await)
    }

    #[tool(
        description = "Delete a form for good, with all its submissions and their deliveries: only a form already in the trash (delete_form), and never while a post, page or widget embeds it (conflict, naming them). Answers how many submissions went with it. Needs ManageForms.",
        annotations(destructive_hint = true)
    )]
    async fn delete_form_permanently(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ByUuid { uuid }): Parameters<ByUuid>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete_permanently(&self.state, &who, &uuid)
                .await
                .map(|n| json!({ "deleted": uuid, "submissions_deleted": n })),
        )
    }
}
