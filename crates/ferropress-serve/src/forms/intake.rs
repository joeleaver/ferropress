//! Taking a visitor's post (`docs/design/forms.md`, 2.2, steps 5 to 8): the honeypot and the
//! ticket, validation, the challenge, then one transaction storing the submission and a
//! delivery for each of the form's actions. Nothing is written before every check passes.
//!
//! The steps before these (the form is open, the request comes from this site, the client
//! isn't over its limit, the body fits) belong to the HTTP layer, which calls [`submit`]
//! with what is left.
//!
//! What a visitor typed is personal data: nothing here logs it or puts it in an error.

use std::collections::BTreeMap;
use std::sync::Arc;

use ferropress_auth::SigningKey;
use ferropress_auth::form_keys::{TicketError, check_ticket};
use ferropress_core::error::CoreError;
use ferropress_core::forms::{
    FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, PostedForm, Signal, TICKET_KEY, Verdict,
    definition_of, honeypot_name, initial_deliveries, parse_actions, posted_values,
    validate_submission, verdict_of,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::Transaction;
use ferropress_core::value::{FieldMap, ObjectId, Value};
use ferropress_render::{
    CustomBlockRenderer, EmbeddedForm, Embeds, FormFill, Html, NoForms, RenderMode, render_form,
};
use ferropress_render_form::SiteSettings;

use super::{FormError, FormRecord, definition};

/// What became of a post.
#[derive(Debug, Clone, PartialEq)]
pub enum Intake {
    /// Stored. The visitor is told it was sent whatever the verdict: a bot learns nothing.
    Stored(StoredSubmission),
    /// Some fields were wrong: a message for each, by field name. Nothing was stored.
    Invalid(BTreeMap<String, String>),
    /// The fields were right but the form's challenge wasn't passed. Nothing was stored.
    ChallengeFailed,
}

/// A submission as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSubmission {
    pub uuid: String,
    pub verdict: Verdict,
    /// Whether any action is due now, so the delivery worker is worth waking.
    pub actions_due: bool,
}

/// Check `posted` against `form`'s latest definition and store it. `key` is the server's
/// signing key, which signed the ticket; `source_path` the checked `fp_from`, if any; `now`
/// is in epoch milliseconds.
pub async fn submit(
    store: &dyn RhypeStore,
    key: &SigningKey,
    form: &FormRecord,
    posted: &PostedForm,
    source_path: Option<&str>,
    now: i64,
) -> Result<Intake, FormError> {
    let signals = signals(key, form, posted, now);
    // The version the form's own row names, not whichever is newest by now, so the form the
    // visitor gets back and the definition it was checked against are the same.
    let definition = definition(store, &form.uuid, form.definition_version).await?;
    let values = match validate_submission(&definition.fields, posted) {
        Ok(values) => values,
        Err(errors) => return Ok(Intake::Invalid(errors)),
    };
    // No plugin can verify a challenge yet, and a challenge that can't be verified is
    // failed, never passed (2.5).
    if form.settings.antispam.challenge.is_some() {
        return Ok(Intake::ChallengeFailed);
    }
    let new = NewSubmission {
        verdict: verdict_of(&signals),
        signals: &signals,
        values,
        source_path: source_path.unwrap_or(""),
    };
    store_submission(store, form, definition.id, new, now)
        .await
        .map(Intake::Stored)
}

/// What the honeypot and the ticket say.
fn signals(key: &SigningKey, form: &FormRecord, posted: &PostedForm, now: i64) -> Vec<Signal> {
    let mut signals = Vec::new();
    if posted
        .all(&honeypot_name(&form.uuid))
        .any(|value| !value.trim().is_empty())
    {
        signals.push(Signal::Honeypot);
    }
    let min_ms = i64::from(form.settings.antispam.min_seconds) * 1_000;
    match posted.first(TICKET_KEY).filter(|ticket| !ticket.is_empty()) {
        None => signals.push(Signal::NoTicket),
        Some(ticket) => match check_ticket(key, &form.uuid, ticket, now, min_ms) {
            Ok(()) => {}
            Err(TicketError::Early) => signals.push(Signal::TicketEarly),
            Err(TicketError::Expired) => signals.push(Signal::TicketExpired),
            Err(TicketError::Invalid) => signals.push(Signal::TicketInvalid),
        },
    }
    signals
}

/// A checked submission, ready to store.
pub(super) struct NewSubmission<'a> {
    pub(super) verdict: Verdict,
    pub(super) signals: &'a [Signal],
    pub(super) values: serde_json::Map<String, serde_json::Value>,
    pub(super) source_path: &'a str,
}

/// Store `new` for `form`, linked to the definition it was checked against, with one
/// delivery per action, all in one transaction.
pub(super) async fn store_submission(
    store: &dyn RhypeStore,
    form: &FormRecord,
    definition: ObjectId,
    new: NewSubmission<'_>,
    now: i64,
) -> Result<StoredSubmission, FormError> {
    // The parse error could quote an action's config, so it isn't passed on.
    let actions = parse_actions(&form.actions).map_err(|_| {
        FormError::Store(CoreError::Store(format!(
            "Form #{}: `actions` is malformed",
            form.id.0
        )))
    })?;
    let signals = serde_json::to_value(new.signals).map_err(CoreError::from)?;
    let uuid = uuid::Uuid::now_v7().to_string();
    let mut txn = Transaction::new();
    let submission = txn.create_row(
        FORM_SUBMISSION_TYPE,
        FieldMap::from([
            ("uuid".to_owned(), Value::String(uuid.clone())),
            ("created_at".to_owned(), Value::DateTime(now)),
            (
                "verdict".to_owned(),
                Value::String(new.verdict.as_str().to_owned()),
            ),
            ("signals".to_owned(), Value::Json(signals)),
            ("read".to_owned(), Value::Bool(false)),
            (
                "values".to_owned(),
                Value::Json(serde_json::Value::Object(new.values)),
            ),
            (
                "source_path".to_owned(),
                Value::String(new.source_path.to_owned()),
            ),
            ("meta".to_owned(), Value::Json(serde_json::json!({}))),
        ]),
    );
    txn.link(FORM_SUBMISSION_TYPE, submission, "form", form.id);
    txn.link(FORM_SUBMISSION_TYPE, submission, "definition", definition);
    for fields in initial_deliveries(&actions, &uuid, new.verdict, now) {
        let delivery = txn.create_row(FORM_DELIVERY_TYPE, fields);
        txn.link(FORM_DELIVERY_TYPE, delivery, "submission", submission);
    }
    store.transaction(txn).await.map_err(without_values)?;
    Ok(StoredSubmission {
        uuid,
        verdict: new.verdict,
        actions_due: actions.iter().any(|action| action.runs_for(new.verdict)),
    })
}

/// A store's complaint about a row may quote its contents, and callers log the error: keep
/// what kind it was and which field, drop any text the store wrote.
pub(super) fn without_values(e: CoreError) -> CoreError {
    match e {
        CoreError::TypeMismatch {
            type_name, field, ..
        } => CoreError::Store(format!("{type_name}.{field} was refused by the store")),
        CoreError::Validation(_) | CoreError::BlockTree(_) => {
            CoreError::Store("the store refused the submission's contents".to_owned())
        }
        CoreError::Store(_) => CoreError::Store(
            "the store failed to write the submission (its message is left out, since it \
             could quote what the visitor typed)"
                .to_owned(),
        ),
        other => other,
    }
}

/// `form` rendered again for its invalid result page: the visitor's values back in place and
/// `errors` by their fields, with its images' URLs filled in as a page's are. `from` is the
/// checked `fp_from`, which it posts again.
pub async fn filled_form(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    form: &FormRecord,
    posted: &PostedForm,
    errors: BTreeMap<String, String>,
    from: Option<&str>,
) -> Html {
    let fill = FormFill {
        values: posted_values(&definition_of(&form.body), posted),
        errors,
        // The page says what happened above the form.
        status: None,
    };
    let embedded = EmbeddedForm {
        uuid: form.uuid.clone(),
        version: form.definition_version,
        open: true,
        closed_message: form.settings.closed_message.clone(),
        body: form.body.clone(),
    };
    let embeds = Embeds {
        custom,
        forms: &NoForms,
        page_path: from,
        id_prefix: "",
        typography: crate::content::typography(settings),
        frames: ferropress_render::EmbedFrames::Shown,
    };
    let html = render_form(&embedded, "r", RenderMode::Publish, &embeds, Some(&fill));
    Html(crate::content::with_media_urls(store, html.as_str()).await)
}
