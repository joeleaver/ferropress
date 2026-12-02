//! The one-shot admin subcommands (`create-user`, `set-password`, `post`): open
//! the configured store, write, exit.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use uuid::Uuid;

use ferropress_auth::hash_password;
use ferropress_core::publish::stamp_first_publish;
use ferropress_core::session::set_password_hash;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{Block, BlockKind, BlockTree, InlineRun, POST_TYPE, Status, USER_TYPE};

use crate::config::{CreateUserArgs, PostArgs, SetPasswordArgs};
use crate::store_select::select_store;

/// The `create-user` subcommand: seed a user (username + Argon2-hashed password +
/// role) into the configured store, then exit — so someone can sign in to the admin.
pub async fn create_user_cmd(args: CreateUserArgs) -> Result<()> {
    // Validate the role up front (a clear message beats a store-side failure). The
    // snake_case strings mirror `Role`'s serde representation.
    let role = args.role.to_ascii_lowercase();
    if !matches!(
        role.as_str(),
        "subscriber" | "contributor" | "author" | "editor" | "administrator"
    ) {
        anyhow::bail!(
            "invalid role {:?} (expected subscriber|contributor|author|editor|administrator)",
            args.role
        );
    }

    let store = select_store(&args.store).await?.store;

    // Friendly duplicate check (slug is @unique, so the engine would reject it too).
    let taken = find_user(&store, &args.username)
        .await
        .context("checking for an existing username")?
        .is_some();
    if taken {
        anyhow::bail!("username {:?} already exists", args.username);
    }

    let hash =
        hash_password(&args.password).map_err(|e| anyhow::anyhow!("hashing password: {e}"))?;
    let display_name = args.display_name.unwrap_or_else(|| args.username.clone());
    let email = args
        .email
        .unwrap_or_else(|| format!("{}@localhost", args.username));

    let mut fields: FieldMap = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(args.username.clone()));
    fields.insert("uuid".to_owned(), Value::String(Uuid::now_v7().to_string()));
    fields.insert("email".to_owned(), Value::String(email));
    fields.insert("display_name".to_owned(), Value::String(display_name));
    fields.insert("role".to_owned(), Value::String(role.clone()));
    fields.insert("password_hash".to_owned(), Value::String(hash));
    fields.insert("created_at".to_owned(), Value::DateTime(now_millis()));

    let id = store
        .create(&TypeName::from(USER_TYPE), fields)
        .await
        .context("creating the user")?;
    println!(
        "created user id={} username={} role={role}",
        id.0, args.username
    );
    Ok(())
}

/// The `set-password` subcommand: replace an existing user's password, then exit.
/// Goes through [`set_password_hash`], the one password-write path, so every
/// admin session issued to the user before the change is revoked with it.
pub async fn set_password_cmd(args: SetPasswordArgs) -> Result<()> {
    let store = select_store(&args.store).await?.store;
    let user = find_user(&store, &args.username)
        .await
        .context("looking up the user")?
        .ok_or_else(|| anyhow::anyhow!("no user named {:?}", args.username))?;
    let hash =
        hash_password(&args.password).map_err(|e| anyhow::anyhow!("hashing password: {e}"))?;
    set_password_hash(store.as_ref(), user.id, hash)
        .await
        .context("storing the new password")?;
    println!(
        "password changed for {}; their existing sessions are signed out",
        args.username
    );
    Ok(())
}

/// The user whose login name (the unique `slug`) is `username`, if any.
async fn find_user(store: &Arc<dyn RhypeStore>, username: &str) -> Result<Option<Object>> {
    Ok(store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(USER_TYPE),
            field: "slug".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String(username.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}

/// The `post` subcommand: create a published post in the configured store, then
/// exit. Opens the SAME store the server reads, so a later `serve` (or a
/// running server's render-on-demand) picks the post up at `/<slug>`.
pub async fn create_post_cmd(args: PostArgs) -> Result<()> {
    let store = select_store(&args.store).await?.store;
    let id = create_post(&store, &args.slug, &args.title, &args.body).await?;
    println!("created post id={} at /{}", id.0, args.slug);
    Ok(())
}

/// Build a one-paragraph published post and insert it through the store port.
/// Stamps the same full field set the admin `create` handler does — `uuid`,
/// derived `plaintext` (the `@vectorize` source), `created_at`/`updated_at` and the
/// first-publish `published_at` — so a CLI-seeded post is indistinguishable from an
/// editor-authored one. A CLI post has
/// no `author` (there is no authenticated user on this path); that relation is set
/// only through the admin API.
async fn create_post(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    body: &str,
) -> Result<ObjectId> {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: Uuid::now_v7().to_string(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: body.to_owned(),
                marks: Vec::new(),
                href: None,
            }],
        },
        children: Vec::new(),
    }]);
    let block_tree = tree.to_json_value().context("serializing the block tree")?;

    let now = now_millis();
    let mut fields: FieldMap = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(Uuid::now_v7().to_string()));
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert("block_tree".to_owned(), Value::Json(block_tree));
    fields.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));
    // A CLI post is born Published, so this is its first publish.
    stamp_first_publish(&mut fields, Status::Published, None, now);

    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .context("creating the post")
}
