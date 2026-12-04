//! The API-token subcommands (`create-token`, `list-tokens`, `revoke-token`): manage a
//! user's MCP bearer tokens from a shell, for an install with no admin session yet
//! (or none at all). They issue through [`api_tokens::issue`], the same path the
//! admin's Profile → Your API tokens section takes, so the same name rules and per-user cap
//! apply.

use anyhow::{Context, Result};

use ferropress_auth::api_token;
use ferropress_core::api_tokens::{self, ApiTokenRow};
use ferropress_core::store::RhypeStore;
use ferropress_core::users;
use ferropress_core::value::{ObjectId, now_millis};

use crate::config::{CreateTokenArgs, RevokeTokenArgs, UserTokensArgs};
use crate::store_select::select_store;

/// `create-token`: mint a token for `--username`, print its secret once.
pub async fn create_token_cmd(args: CreateTokenArgs) -> Result<()> {
    let store = select_store(&args.store).await?.store;
    let (row, secret) = issue_for(store.as_ref(), &args.username, &args.name).await?;
    println!(
        "created API token {} ({:?}) for {}. It is shown once; store it now:\n{secret}",
        row.id.0, row.name, args.username
    );
    Ok(())
}

/// `list-tokens`: print `--username`'s tokens, newest first.
pub async fn list_tokens_cmd(args: UserTokensArgs) -> Result<()> {
    let store = select_store(&args.store).await?.store;
    let user = user_id(store.as_ref(), &args.username).await?;
    let tokens = api_tokens::list_for_user(store.as_ref(), user)
        .await
        .context("listing tokens")?;
    if tokens.is_empty() {
        println!("{} has no API tokens", args.username);
    }
    for t in tokens {
        println!(
            "{}\t{}\t{:?}\tcreated {}\tlast used {}",
            t.id.0,
            t.hint,
            t.name,
            t.created_at.map_or("?".to_owned(), |ms| ms.to_string()),
            t.last_used_at
                .map_or("never".to_owned(), |ms| ms.to_string()),
        );
    }
    Ok(())
}

/// `revoke-token`: delete `--username`'s token `--id`.
pub async fn revoke_token_cmd(args: RevokeTokenArgs) -> Result<()> {
    let store = select_store(&args.store).await?.store;
    revoke_for(store.as_ref(), &args.username, args.id).await?;
    println!("revoked API token {} of {}", args.id, args.username);
    Ok(())
}

/// Mint and store a token for the user named `username`: its row and its secret.
async fn issue_for(
    store: &dyn RhypeStore,
    username: &str,
    name: &str,
) -> Result<(ApiTokenRow, String)> {
    let user = user_id(store, username).await?;
    let minted = api_token::mint();
    let row = api_tokens::issue(
        store,
        user,
        name,
        &minted.digest,
        &minted.hint,
        now_millis(),
    )
    .await?;
    Ok((row, minted.secret))
}

/// Revoke token `id` if `username` owns it. Naming another user's token is refused
/// the same way as a missing one.
async fn revoke_for(store: &dyn RhypeStore, username: &str, id: u64) -> Result<()> {
    let user = user_id(store, username).await?;
    let id = ObjectId(id);
    let owner = match api_tokens::owner_of(store, id).await {
        Ok(owner) => owner,
        Err(ferropress_core::error::CoreError::NotFound { .. }) => None,
        Err(e) => return Err(e).context("looking up the token"),
    };
    if owner != Some(user) {
        anyhow::bail!("{username} has no API token {}", id.0);
    }
    api_tokens::revoke(store, id)
        .await
        .context("revoking the token")
}

async fn user_id(store: &dyn RhypeStore, username: &str) -> Result<ObjectId> {
    Ok(users::find_user_by(store, "slug", username)
        .await
        .context("looking up the user")?
        .ok_or_else(|| anyhow::anyhow!("no user named {username:?}"))?
        .id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ferropress_core::USER_TYPE;
    use ferropress_core::value::{TypeName, Value};
    use ferropress_store_embedded::EmbeddedStore;

    use super::*;

    async fn seed(store: &dyn RhypeStore, slug: &str) -> ObjectId {
        let fields = HashMap::from([
            ("slug".to_owned(), Value::String(slug.to_owned())),
            ("email".to_owned(), Value::String(format!("{slug}@x.test"))),
            ("uuid".to_owned(), Value::String(format!("uuid-{slug}"))),
            ("role".to_owned(), Value::String("author".to_owned())),
            ("display_name".to_owned(), Value::String(slug.to_owned())),
        ]);
        store
            .create(&TypeName::from(USER_TYPE), fields)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_cli_token_is_stored_by_digest_and_revocable_only_by_its_owner() {
        let store = EmbeddedStore::open_in_memory().unwrap();
        let ann = seed(&store, "ann").await;
        seed(&store, "bob").await;

        let (row, secret) = issue_for(&store, "ann", "deploy bot").await.unwrap();
        assert!(api_token::is_well_formed(&secret));
        let (found, owner) = api_tokens::find_by_digest(&store, &api_token::digest(&secret))
            .await
            .unwrap()
            .expect("found by digest");
        assert_eq!((found.id, owner), (row.id, ann));

        assert!(issue_for(&store, "nobody", "x").await.is_err());
        assert!(issue_for(&store, "ann", "  ").await.is_err());
        assert!(revoke_for(&store, "bob", row.id.0).await.is_err());
        revoke_for(&store, "ann", row.id.0).await.unwrap();
        assert!(
            api_tokens::find_by_digest(&store, &api_token::digest(&secret))
                .await
                .unwrap()
                .is_none()
        );
        assert!(revoke_for(&store, "ann", row.id.0).await.is_err());
    }
}
