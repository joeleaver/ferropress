//! What an editor knows about the site's forms (`docs/design/forms.md` 1.1, 1.6):
//!
//! - in a post or page, [`FormChoices`]: the forms the author may embed, for the "+"
//!   menu's Form group and the embed card's title, status and Change list, and the
//!   form an embed card's Edit form asks to open;
//! - in a form, [`FormBody`]: the field names its saved version has, so a field's
//!   name follows its label only while the field is new.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, api};
use crate::api::EmbeddableForm;

/// The forms a post's or page's author may embed (`GET /forms/embeddable`), read
/// again each time the "+" menu or an embed card asks.
#[derive(Clone, Copy)]
pub(super) struct FormChoices {
    pub forms: Signal<Vec<EmbeddableForm>>,
    pub load: Signal<Load>,
    /// The form an embed card's Edit form asked to open; the app opens it once the
    /// open entry may be left.
    pub edit: Signal<Option<String>>,
    auth: AuthCtx,
}

impl FormChoices {
    pub(super) fn new(auth: AuthCtx) -> Self {
        FormChoices {
            forms: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            edit: Signal::new(None),
            auth,
        }
    }

    /// Read the list again (what is shown stays until the answer lands).
    pub(super) fn refresh(self) {
        spawn_local(async move {
            let result = api::embeddable_forms().await;
            if !self.forms.is_alive() {
                return;
            }
            match result {
                Ok(forms) => {
                    self.forms.set(forms);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(_)) => self.load.set(Load::Error),
            }
        });
    }

    /// The form `uuid`, while the list has it.
    pub(super) fn find(self, uuid: &str) -> Option<EmbeddableForm> {
        self.forms
            .with(|forms| forms.iter().find(|f| f.uuid == uuid).cloned())
    }
}

/// The form open in the form editor, as its cards need it.
#[derive(Clone, Copy)]
pub(super) struct FormBody {
    /// The field names of the form as last saved (empty for a new form).
    pub saved: Signal<Vec<String>>,
}
