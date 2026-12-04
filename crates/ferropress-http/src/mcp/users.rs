//! User tools: your own profile (any role), and the Users screen (Administrators).
//! They call [`crate::admin::profile::set_display_name`] and
//! [`crate::admin::users::service`], the code the admin runs, as the token's user,
//! so the guards are the admin's: nobody changes their own role or deletes their
//! own account, the last Administrator can't be demoted or deleted, and a user who
//! authors content can only be deleted by giving it to someone else.
//!
//! **No password ever passes through MCP.** `create_user` takes none: the account
//! starts with no password and can't sign in until an Administrator sets one in the
//! admin (Users → Set password) or with `ferropress-server set-password`. Changing
//! or setting a password, and minting, listing or revoking API tokens, are not
//! tools at all (see [`super::parity`]).

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::profile;
use crate::admin::users::service::{self, NewAccount};
use crate::admin::users::{UpdateUser, UserResponse};

use super::FerropressMcp;
use super::reply::{caller, reply};

/// `update_profile` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateProfile {
    /// Your new display name: the byline shown on your posts and pages.
    pub display_name: String,
}

/// `create_user` arguments. Every tool here refuses unknown fields, so an agent
/// that tries to pass a `password` is told no rather than having it silently
/// dropped (and then reporting a password set that wasn't).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateUser {
    /// The login name: lowercase letters, digits, '-', '_' and '.'. Unique, and it
    /// can't be changed later.
    pub username: String,
    /// The byline shown on their posts (absent: the username).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Their email address. Unique.
    pub email: String,
    /// subscriber, contributor, author, editor or administrator.
    pub role: String,
}

/// `update_user` arguments: each field present is changed, an absent one is left.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateUserArgs {
    /// The user's id, from list_users.
    pub id: u64,
    /// A new role: subscriber, contributor, author, editor or administrator.
    #[serde(default)]
    pub role: Option<String>,
    /// A new display name (their byline).
    #[serde(default)]
    pub display_name: Option<String>,
    /// A new email address.
    #[serde(default)]
    pub email: Option<String>,
}

/// `delete_user` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DeleteUser {
    /// The user's id, from list_users.
    pub id: u64,
    /// The id of the user to give their posts and pages to. Required when they
    /// author any (list_users' `posts` / `pages`); content is never deleted with
    /// its author.
    #[serde(default)]
    pub reassign_to: Option<u64>,
}

#[tool_router(router = users_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Change your own display name (the byline on your posts and pages). Any role. Answers who you now are, as whoami does."
    )]
    async fn update_profile(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(UpdateProfile { display_name }): Parameters<UpdateProfile>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(profile::set_display_name(&self.state, who, &display_name).await)
    }

    #[tool(
        description = "List every account (Administrators only): id, username, display_name, email, role, password_set (false until an Administrator sets a password in the admin; such an account can't sign in), and how many posts and pages each authors.",
        annotations(read_only_hint = true)
    )]
    async fn list_users(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::list(&self.state, &who).await)
    }

    #[tool(
        description = "Create an account (Administrators only). There is no password here: the account can't sign in until an Administrator sets its password in the admin (Users → Set password); tell the person that. A taken username or email is a conflict naming the field. Answers the new user, with its id."
    )]
    async fn create_user(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateUser>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let account = NewAccount {
            username: &args.username,
            display_name: args.display_name.as_deref(),
            email: &args.email,
            role: &args.role,
            password: None,
        };
        reply(
            service::create(&self.state, &who, account)
                .await
                .map(|user| UserResponse { user }),
        )
    }

    #[tool(
        description = "Change another account's role, display name or email (Administrators only); give only what changes. You can't change your own role, and the last Administrator can't be demoted. A new role applies from the user's next request. Answers the user as they now stand."
    )]
    async fn update_user(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateUserArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let changes = UpdateUser {
            role: args.role,
            display_name: args.display_name,
            email: args.email,
        };
        reply(
            service::update(&self.state, &who, args.id, &changes)
                .await
                .map(|user| UserResponse { user }),
        )
    }

    #[tool(
        description = "Delete an account (Administrators only). Not your own, and not the last Administrator. If they author posts or pages, give reassign_to (another user's id from list_users) and their content becomes that user's; without it the delete is refused as a conflict saying how much content they have. Their comments stay, without an author. Their sessions and API tokens stop working."
    )]
    async fn delete_user(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(DeleteUser { id, reassign_to }): Parameters<DeleteUser>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete(&self.state, &who, id, reassign_to)
                .await
                .map(|()| json!({ "deleted": id })),
        )
    }
}
