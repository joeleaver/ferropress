//! A form's markup (`docs/design/forms.md`, 2.6): the `<form>` around the form's own body,
//! the reserved keys it posts, its honeypot and its status line.
//!
//! ```html
//! <form class="fp-form" method="post" action="/_fp/forms/0193…" data-fp-form="0193…" data-fp-form-v="3">
//!   <input type="hidden" name="fp_from" value="/about">
//!   <input type="hidden" name="fp_v" value="3">
//!   … the form body's blocks, each field a `div.fp-field` (see `form_fields`) …
//!   <button class="fp-form__submit" type="submit">Subscribe</button>
//!   <div class="fp-form__hp" aria-hidden="true" style="…">…the honeypot…</div>
//!   <div class="fp-form__status" data-fp-form-status role="status" aria-live="polite"></div>
//! </form>
//! <script type="module" src="/_fp/forms.js"></script>
//! ```
//!
//! The form's body is an ordinary block tree, rendered through the one dispatch with the
//! form in scope, so its prose and layouts render as they do anywhere. A **closed** form
//! renders its fields disabled, with no `method` or `action`, its closed message in the
//! status line, no honeypot and no script: there is nothing to submit. Ids are prefixed
//! with the embed's own key (the embed block's uid), so one form shown twice on a page
//! stays valid HTML.
//!
//! The text its author wrote follows the site's typography, as a button block's label
//! does: field labels, help lines, choice labels, the submit button and the closed message
//! are curled when the site curls text ([`FormScope::authored`]). Everything else is as
//! given: attributes (names, values, placeholders), what a visitor typed, and the errors and
//! status of a [`FormFill`], which may quote it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ferropress_core::BlockTree;
use ferropress_core::forms::{
    FORMS_SCRIPT_PATH, FROM_KEY, HONEYPOT_MAX_LEN, VERSION_KEY, form_endpoint, honeypot_name,
    safe_from_path,
};

use crate::{Ctx, Embeds, Html, RenderMode, Typography, render_blocks};

/// A form as an embed shows it: what the store holds about it, read by the caller (the
/// renderer has no store).
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedForm {
    /// The form's uuid: where it posts, and its `data-fp-form` hook.
    pub uuid: String,
    /// The latest definition version, posted as `fp_v`, so intake can tell a visitor on a
    /// page rendered before the fields changed.
    pub version: u32,
    /// Whether it takes submissions. A closed form renders disabled.
    pub open: bool,
    /// What a closed form says in its status line (plain text).
    pub closed_message: String,
    /// The form's body: prose, layouts, fields and its submit button.
    pub body: BlockTree,
}

/// Hands the renderer the form a `form_embed` names. `None` (no such form, or one in the
/// trash) renders the embed as nothing. `Send + Sync`, like [`crate::CustomBlockRenderer`], so
/// a render can be held across an `await` in the async serve layer.
pub trait FormResolver: Send + Sync {
    /// The form with uuid `uuid`, ready to render.
    fn form(&self, uuid: &str) -> Option<&EmbeddedForm>;
}

/// A [`FormResolver`] that resolves nothing: every embed renders nothing.
pub struct NoForms;

impl FormResolver for NoForms {
    fn form(&self, _uuid: &str) -> Option<&EmbeddedForm> {
        None
    }
}

/// The forms a body embeds, keyed by uuid, as the serve layer reads them.
impl FormResolver for BTreeMap<String, EmbeddedForm> {
    fn form(&self, uuid: &str) -> Option<&EmbeddedForm> {
        self.get(uuid)
    }
}

/// What a visitor posted and what was wrong with it, for a form rendered again on the
/// invalid result page: their values back in place and an error by each field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormFill {
    /// The values posted, by field name (several for a multiple choice).
    pub values: BTreeMap<String, Vec<String>>,
    /// The error for each field that failed, by field name (plain text).
    pub errors: BTreeMap<String, String>,
    /// A message for the form as a whole, shown in its status line (plain text).
    pub status: Option<String>,
}

/// The form being rendered, as its body's fields and submit button see it.
pub(crate) struct FormScope<'a> {
    /// The id prefix of this rendering of the form (`f-<key>-<name>`), already made safe.
    pub(crate) key: String,
    /// The form is closed: every control renders `disabled`.
    pub(crate) disabled: bool,
    /// Values and errors to show again.
    pub(crate) fill: Option<&'a FormFill>,
    /// How the text the form's author wrote is shown.
    pub(crate) typography: Typography,
}

impl FormScope<'_> {
    /// The id of field `name`'s control (`f-<key>-<name>`); `suffix` names a part of it
    /// (`-help`, `-err`, `-2` for an option).
    pub(crate) fn id(&self, name: &str, suffix: &str) -> String {
        // A saved field name is already `[a-z0-9_]`; filtering again keeps a row written some
        // other way from breaking out of the attribute.
        format!("f-{}-{}{suffix}", self.key, id_safe(name))
    }

    /// `value`, text the form's author wrote, escaped and shown as the site's typography
    /// says.
    pub(crate) fn authored(&self, value: &str) -> String {
        self.typography.html(&text(value))
    }

    /// What was posted for field `name`, when the form is shown again.
    pub(crate) fn values(&self, name: &str) -> &[String] {
        self.fill
            .and_then(|f| f.values.get(name))
            .map_or(&[], Vec::as_slice)
    }

    /// The error to show by field `name`.
    pub(crate) fn error(&self, name: &str) -> Option<&str> {
        self.fill
            .and_then(|f| f.errors.get(name))
            .map(String::as_str)
    }
}

/// An embed of `form`, the embed block's uid `uid` keying its ids, after the body's own
/// [`Embeds::id_prefix`].
pub(crate) fn embed(form: &EmbeddedForm, uid: &str, ctx: Ctx<'_>) -> String {
    let key = format!("{}{}", ctx.embeds.id_prefix, id_safe(uid));
    form_html(form, &key, ctx, None)
}

/// Render `form` on its own: the result page's form (`key` `"r"`), shown again with what
/// the visitor posted and the errors (`fill`), or a form editor's preview. Its body's
/// custom blocks resolve through `embeds.custom`, and `embeds.page_path` is posted as
/// `fp_from`; `embeds.forms` is not read (a form holds no other form).
pub fn render_form(
    form: &EmbeddedForm,
    key: &str,
    mode: RenderMode,
    embeds: &Embeds<'_>,
    fill: Option<&FormFill>,
) -> Html {
    let ctx = Ctx {
        mode,
        embeds,
        form: None,
    };
    Html(form_html(form, key, ctx, fill))
}

/// The form's markup (module docs).
fn form_html(form: &EmbeddedForm, key: &str, ctx: Ctx<'_>, fill: Option<&FormFill>) -> String {
    let scope = FormScope {
        key: id_safe(key),
        disabled: !form.open,
        fill,
        typography: ctx.embeds.typography,
    };
    let uuid = attr(&form.uuid);
    let version = form.version;
    let mut out = String::new();
    if form.open {
        let action = attr(&form_endpoint(&form.uuid));
        let _ = write!(
            out,
            "<form class=\"fp-form\" method=\"post\" action=\"{action}\" data-fp-form=\"{uuid}\" \
             data-fp-form-v=\"{version}\">"
        );
        if let Some(from) = ctx.embeds.page_path.and_then(safe_from_path) {
            let _ = write!(
                out,
                "<input type=\"hidden\" name=\"{FROM_KEY}\" value=\"{}\">",
                attr(from)
            );
        }
        let _ = write!(
            out,
            "<input type=\"hidden\" name=\"{VERSION_KEY}\" value=\"{version}\">"
        );
    } else {
        let _ = write!(
            out,
            "<form class=\"fp-form fp-form--closed\" data-fp-form=\"{uuid}\" \
             data-fp-form-v=\"{version}\" data-fp-form-closed>"
        );
    }
    let inner = Ctx {
        form: Some(&scope),
        ..ctx
    };
    out.push_str(&render_blocks(&form.body.blocks, inner));
    if form.open {
        // After the fields, as the design places it.
        out.push_str(&honeypot(&form.uuid, &scope));
    }
    let status = if form.open {
        text(fill.and_then(|f| f.status.as_deref()).unwrap_or(""))
    } else {
        scope.authored(&form.closed_message)
    };
    let _ = write!(
        out,
        "<div class=\"fp-form__status\" data-fp-form-status role=\"status\" \
         aria-live=\"polite\">{status}</div></form>"
    );
    if form.open {
        let _ = write!(
            out,
            "<script type=\"module\" src=\"{FORMS_SCRIPT_PATH}\"></script>"
        );
    }
    out
}

/// The honeypot: one text input a person never sees or reaches (off-screen, out of the
/// tab order, hidden from assistive technology, never autofilled), which a bot that fills
/// every input fills. Its label is one no autofill heuristic keys on. Styled inline, so it
/// stays hidden whatever the theme's CSS says.
fn honeypot(uuid: &str, scope: &FormScope<'_>) -> String {
    let name = honeypot_name(uuid);
    let id = scope.id(&name, "");
    format!(
        "<div class=\"fp-form__hp\" aria-hidden=\"true\" style=\"position:absolute;\
         left:-10000px;top:auto;width:1px;height:1px;overflow:hidden\">\
         <label for=\"{id}\">Leave this box empty</label>\
         <input type=\"text\" id=\"{id}\" name=\"{name}\" value=\"\" tabindex=\"-1\" \
         autocomplete=\"off\" maxlength=\"{HONEYPOT_MAX_LEN}\"></div>"
    )
}

/// `key` made safe for an id: its ASCII letters, digits, `-` and `_` (`f` if none are
/// left). A block uid is editor-generated, so normally it is kept whole.
fn id_safe(key: &str) -> String {
    let kept: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if kept.is_empty() {
        "f".to_owned()
    } else {
        kept
    }
}

/// `value` escaped for a double-quoted attribute.
pub(crate) fn attr(value: &str) -> String {
    html_escape::encode_double_quoted_attribute(value).into_owned()
}

/// `value` escaped as text.
pub(crate) fn text(value: &str) -> String {
    html_escape::encode_text(value).into_owned()
}
