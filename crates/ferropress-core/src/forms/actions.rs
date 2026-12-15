//! A form's actions and their deliveries (`docs/design/forms.md`, 4.1 and 4.2): the
//! vocabulary every layer that touches them shares.
//!
//! `Form.actions` is an ordered list of [`FormAction`]s, written only by the actions
//! service (it needs `ManageFormActions`). Every accepted submission is stored in the same
//! transaction as one `FormDelivery` per action ([`initial_deliveries`]): `pending`, or
//! `held` when the action doesn't run for the submission's [`Verdict`]. The delivery
//! worker in `ferropress-serve` runs the pending ones.

use crate::error::{CoreError, Result};
use crate::value::{FieldMap, Value};

/// The `kind` of core's signed webhook action (4.4).
pub const WEBHOOK_KIND: &str = "webhook";
/// The prefix of a plugin action's `kind`: `plugin:<plugin id>/<action name>` (4.5).
pub const PLUGIN_KIND_PREFIX: &str = "plugin:";

/// A submission's verdict (`docs/design/forms.md`, 2.3), stored on `FormSubmission.verdict`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Nothing looked wrong.
    Ok,
    /// A weak signal (a ticket too young, too old or forged): stored and shown, actions
    /// held unless they run on suspect submissions.
    Suspect,
    /// Caught (the honeypot): kept 7 days for the owner to check, never runs actions.
    Spam,
}

impl Verdict {
    /// The stored value (`ok`, `suspect`, `spam`).
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Suspect => "suspect",
            Verdict::Spam => "spam",
        }
    }

    /// The verdict a stored value names.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Verdict::Ok),
            "suspect" => Some(Verdict::Suspect),
            "spam" => Some(Verdict::Spam),
            _ => None,
        }
    }
}

/// Where a delivery is (`FormDelivery.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    /// Waiting for its `next_attempt_at`.
    Pending,
    /// Not run for its submission's verdict until the owner decides ("not spam" makes it
    /// pending).
    Held,
    /// A worker holds its lease and is running it.
    Running,
    /// Delivered.
    Done,
    /// Given up: out of attempts, refused by the receiver, or its action removed.
    Dead,
}

impl DeliveryState {
    /// The stored value.
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryState::Pending => "pending",
            DeliveryState::Held => "held",
            DeliveryState::Running => "running",
            DeliveryState::Done => "done",
            DeliveryState::Dead => "dead",
        }
    }

    /// The state a stored value names.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(DeliveryState::Pending),
            "held" => Some(DeliveryState::Held),
            "running" => Some(DeliveryState::Running),
            "done" => Some(DeliveryState::Done),
            "dead" => Some(DeliveryState::Dead),
            _ => None,
        }
    }

    /// Whether the delivery may still run without the owner doing anything: the
    /// retention sweep never deletes a submission with one of these.
    pub fn in_flight(self) -> bool {
        matches!(self, DeliveryState::Pending | DeliveryState::Running)
    }
}

/// What an action is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    /// Core's signed webhook (4.4).
    Webhook,
    /// A plugin's `[[form_actions]]` entry, run through the `form_actions` capability.
    Plugin { plugin: String, action: String },
}

impl ActionKind {
    /// The kind a stored `kind` names, or `None` for one that is malformed.
    pub fn parse(kind: &str) -> Option<Self> {
        if kind == WEBHOOK_KIND {
            return Some(ActionKind::Webhook);
        }
        let (plugin, action) = kind.strip_prefix(PLUGIN_KIND_PREFIX)?.split_once('/')?;
        let name_ok = !action.is_empty()
            && action
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        (crate::entity::is_valid_plugin_id(plugin) && name_ok).then(|| ActionKind::Plugin {
            plugin: plugin.to_owned(),
            action: action.to_owned(),
        })
    }

    /// The stored `kind`.
    pub fn as_kind(&self) -> String {
        match self {
            ActionKind::Webhook => WEBHOOK_KIND.to_owned(),
            ActionKind::Plugin { plugin, action } => {
                format!("{PLUGIN_KIND_PREFIX}{plugin}/{action}")
            }
        }
    }
}

impl serde::Serialize for ActionKind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_kind())
    }
}

impl<'de> serde::Deserialize<'de> for ActionKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let kind = String::deserialize(d)?;
        ActionKind::parse(&kind)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown action kind {kind:?}")))
    }
}

/// One of a form's actions, as `Form.actions` stores it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormAction {
    /// Random, never reused within the form; deliveries name it.
    pub id: String,
    pub kind: ActionKind,
    /// Whether it runs for suspect submissions (spam never runs actions).
    #[serde(default)]
    pub on_suspect: bool,
    /// The per-form config: `{url}` for a webhook, the plugin's own schema for a plugin.
    #[serde(default)]
    pub config: serde_json::Value,
    /// A webhook's signing secret, sealed (`ferropress_auth::sealed`) for the slot
    /// [`webhook_secret_slot`] names. Never shown: reads answer only whether it is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

impl FormAction {
    /// Whether it runs for a submission with `verdict`.
    pub fn runs_for(&self, verdict: Verdict) -> bool {
        match verdict {
            Verdict::Ok => true,
            Verdict::Suspect => self.on_suspect,
            Verdict::Spam => false,
        }
    }
}

/// A webhook action's config.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// Where to `POST` (`https`, or plain `http` to a host the operator allows).
    pub url: String,
}

/// The slot a webhook's sealed secret is bound to: `webhook:<form uuid>:<action id>`.
pub fn webhook_secret_slot(form_uuid: &str, action_id: &str) -> String {
    format!("webhook:{form_uuid}:{action_id}")
}

/// Read a form's stored `actions` (`null` reads as none).
pub fn parse_actions(value: &serde_json::Value) -> Result<Vec<FormAction>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(value.clone())
        .map_err(|e| CoreError::Validation(format!("form actions: {e}")))
}

/// The `FormDelivery` key of `action_id`'s delivery of submission `submission_uuid`:
/// `"<submission uuid>:<action id>"`. Every attempt sends it as the idempotency key.
pub fn delivery_key(submission_uuid: &str, action_id: &str) -> String {
    format!("{submission_uuid}:{action_id}")
}

/// The `FormDelivery` rows to create, in the same transaction as the submission
/// `submission_uuid` (each then linked to it through `submission`): one per action,
/// `pending` and due at once, or `held` when the action doesn't run for `verdict`. `now`
/// is epoch milliseconds.
pub fn initial_deliveries(
    actions: &[FormAction],
    submission_uuid: &str,
    verdict: Verdict,
    now: i64,
) -> Vec<FieldMap> {
    actions
        .iter()
        .map(|action| {
            let state = if action.runs_for(verdict) {
                DeliveryState::Pending
            } else {
                DeliveryState::Held
            };
            FieldMap::from([
                (
                    "key".to_owned(),
                    Value::String(delivery_key(submission_uuid, &action.id)),
                ),
                ("action".to_owned(), Value::String(action.id.clone())),
                ("kind".to_owned(), Value::String(action.kind.as_kind())),
                ("state".to_owned(), Value::String(state.as_str().to_owned())),
                ("attempts".to_owned(), Value::U32(0)),
                ("next_attempt_at".to_owned(), Value::DateTime(now)),
                ("lease_until".to_owned(), Value::DateTime(now)),
                ("log".to_owned(), Value::Json(serde_json::json!([]))),
                ("updated_at".to_owned(), Value::DateTime(now)),
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn kinds_round_trip_and_malformed_ones_are_refused() {
        for kind in ["webhook", "plugin:list-sync/subscribe"] {
            assert_eq!(ActionKind::parse(kind).unwrap().as_kind(), kind);
        }
        for bad in [
            "",
            "email",
            "plugin:",
            "plugin:x",
            "plugin:x/",
            "plugin:/a",
            "plugin:x/a b",
        ] {
            assert_eq!(ActionKind::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn stored_actions_parse_and_unknown_keys_are_refused() {
        let actions = parse_actions(&json!([
            {"id": "a1", "kind": "webhook", "config": {"url": "https://hooks.example.org/in"},
             "secret": "fps1.x"},
            {"id": "a2", "kind": "plugin:list-sync/subscribe", "on_suspect": true,
             "config": {"list": "main"}}
        ]))
        .unwrap();
        assert_eq!(actions[0].kind, ActionKind::Webhook);
        assert!(!actions[0].on_suspect);
        assert_eq!(actions[0].secret.as_deref(), Some("fps1.x"));
        assert!(actions[1].on_suspect);
        assert_eq!(parse_actions(&serde_json::Value::Null).unwrap(), vec![]);
        assert!(parse_actions(&json!([{"id": "a", "kind": "webhook", "colour": 1}])).is_err());
    }

    #[test]
    fn deliveries_start_pending_or_held_by_verdict() {
        let actions = parse_actions(&json!([
            {"id": "a1", "kind": "webhook"},
            {"id": "a2", "kind": "webhook", "on_suspect": true}
        ]))
        .unwrap();
        let states = |verdict| {
            initial_deliveries(&actions, "s1", verdict, 5)
                .into_iter()
                .map(|row| match row.get("state") {
                    Some(Value::String(s)) => s.clone(),
                    _ => panic!("no state"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(states(Verdict::Ok), ["pending", "pending"]);
        assert_eq!(states(Verdict::Suspect), ["held", "pending"]);
        assert_eq!(states(Verdict::Spam), ["held", "held"]);
        let row = &initial_deliveries(&actions, "s1", Verdict::Ok, 5)[0];
        assert_eq!(row.get("key"), Some(&Value::String("s1:a1".to_owned())));
        assert_eq!(row.get("next_attempt_at"), Some(&Value::DateTime(5)));
        assert_eq!(row.get("attempts"), Some(&Value::U32(0)));
    }
}
