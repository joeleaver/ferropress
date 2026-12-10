//! The theme preview (`docs/design/theme-editing.md` section 4.3): minting preview tokens,
//! turning a token back into what it grants, and rendering a page or serving an asset of
//! the draft or a revision on the site's real content.
//!
//! **Who.** Minting needs `ManageThemes`, like every theme-editing operation. A token is
//! then the preview frame's whole credential (the frame runs in an opaque origin and never
//! has the session cookie), so [`grant`] checks it as the credential that minted it is
//! checked: the user still exists and still holds `ManageThemes`, and that credential still
//! stands. A token minted in the admin dies with the session (the user logged out or changed
//! their password since: the session generation signed into the token moved); one minted
//! over MCP dies with the API token that minted it (revoked). Anything else is no grant, and
//! the frame routes answer 404.
//!
//! **What.** A draft token shows the theme's draft as it is at each request; once the
//! draft is published or discarded, the frame says so ([`Previewed::Gone`]). A revision
//! token shows that revision whatever live has become since.
//!
//! The rendered tree is loaded once per tree and kept ([`ThemePreviews`]), whatever token
//! shows it; each rendered page has its asset URLs under the token's own prefix
//! ([`asset_base`]), which the frame routes serve.
//!
//! [`ThemePreviews`]: crate::theme_preview::ThemePreviews

use std::sync::Arc;

use ferropress_auth::preview_token::{self, PreviewBinding, PreviewClaims, PreviewTarget};
use ferropress_core::USER_TYPE;
use ferropress_core::actor::{Credential, TokenRef};
use ferropress_core::api_tokens;
use ferropress_core::error::CoreError;
use ferropress_core::session::session_gen;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_serve::themes::assets::ThemeAsset;
use ferropress_serve::themes::preview::{PreviewPage, PreviewTheme};
use ferropress_serve::themes::stored::StoredThemeError;

use super::super::wire::PreviewDto;
use super::{Refuse, StateRef, editor, stored};
use crate::AppState;
use crate::admin::session::caller_of;
use crate::admin::{AdminError, AuthedUser};
use crate::theme_preview::{PreviewKey, THEME_PREVIEW_MOUNT};

/// What a verified preview token lets its holder see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewGrant {
    /// The token itself (its asset URLs carry it).
    pub token: String,
    pub theme: String,
    pub target: PreviewTarget,
}

/// The outcome of previewing a page or an asset.
#[derive(Debug)]
pub enum Previewed<T> {
    /// The page (or asset) of the previewed tree.
    Shown(T),
    /// What the token shows is gone: the draft was published or discarded, or the theme's
    /// stored lineage no longer exists. Says so for a person.
    Gone(String),
}

/// The URL prefix of the assets of the preview shown by `token`:
/// `/_fp/theme-preview/{token}/_assets`, under which each asset is `{version}/{path}`.
pub fn asset_base(token: &str) -> String {
    format!("{THEME_PREVIEW_MOUNT}/{token}/_assets")
}

/// The URL of the preview frame for `token` at the public URL `path`.
pub fn frame_url(token: &str, path: &str) -> String {
    format!(
        "{THEME_PREVIEW_MOUNT}/{token}/{}",
        path.trim_start_matches('/')
    )
}

/// Mint a preview token for theme `theme_id`'s `target` for the caller (needs
/// `ManageThemes`), bound to the credential the caller presented (module docs). The theme
/// must have a stored lineage, and a revision target must exist; a draft target needs no
/// draft yet (the frame says there is none).
pub async fn mint(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    target: PreviewTarget,
) -> Result<String, AdminError> {
    editor(who)?;
    let admin = state.admin.as_ref().ok_or(AdminError::Unauthorized)?;
    let stored = stored(state);
    match target {
        PreviewTarget::Revision(n) => {
            stored.revision(theme_id, n).await.refused()?;
        }
        PreviewTarget::Draft => {
            if stored.state(theme_id).await.refused()?.is_none() {
                return Err(AdminError::NotFoundBecause(format!(
                    "theme {theme_id} has no stored revisions, so it has no draft to preview"
                )));
            }
        }
    }
    let bound = match &who.credential {
        Credential::Session => {
            let user = read_user(state, who.id).await?;
            PreviewBinding::Session {
                session_gen: session_gen(&user).map_err(AdminError::Internal)?,
            }
        }
        Credential::Token(token) => PreviewBinding::ApiToken { id: token.id.0 },
        // A preview link is opened in a browser and dies with the credential it is bound
        // to; a server command has neither, so it gets none.
        Credential::Cli => return Err(AdminError::Forbidden),
    };
    let claims = PreviewClaims::new(who.id.0, bound, theme_id, target, state.clock.now_millis());
    Ok(preview_token::mint(&claims, &admin.signing_key))
}

/// What `token` grants, if it is a live preview token whose user may still preview (module
/// docs); `None` otherwise. A store fault is an error, not a refusal.
pub async fn grant(state: &AppState, token: &str) -> Result<Option<PreviewGrant>, AdminError> {
    let Some(admin) = state.admin.as_ref() else {
        return Ok(None);
    };
    let Ok(claims) = preview_token::verify(token, &admin.signing_key, state.clock.now_millis())
    else {
        return Ok(None);
    };
    let user = match state
        .store
        .get(&TypeName::from(USER_TYPE), ObjectId(claims.sub))
        .await
    {
        Ok(user) => user,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(other) => return Err(AdminError::Internal(other)),
    };
    let credential = match claims.bound {
        PreviewBinding::Session {
            session_gen: signed,
        } => {
            if session_gen(&user).map_err(AdminError::Internal)? != signed {
                return Ok(None);
            }
            Credential::Session
        }
        PreviewBinding::ApiToken { id } => {
            match api_tokens::find(state.store.as_ref(), ObjectId(id)).await? {
                Some((token, owner)) if owner == user.id => Credential::Token(TokenRef {
                    id: token.id,
                    hint: token.hint,
                }),
                // Revoked, or (never minted so) not this user's.
                _ => return Ok(None),
            }
        }
    };
    if caller_of(&user, credential)?.theme_editor().is_err() {
        return Ok(None);
    }
    Ok(Some(PreviewGrant {
        token: token.to_owned(),
        theme: claims.theme,
        target: claims.target,
    }))
}

/// Render the public URL `path` with what `grant` shows.
pub async fn render(
    state: &AppState,
    grant: &PreviewGrant,
    path: &str,
) -> Result<Previewed<PreviewPage>, AdminError> {
    let theme = match load(state, grant).await? {
        Previewed::Shown(Ok(theme)) => theme,
        Previewed::Shown(Err(problem)) => {
            return Ok(Previewed::Shown(PreviewPage::does_not_load(problem)));
        }
        Previewed::Gone(why) => return Ok(Previewed::Gone(why)),
    };
    let chrome = state.chrome();
    Ok(Previewed::Shown(
        theme
            .render(
                &state.store,
                state.custom.as_ref(),
                &chrome.chrome(),
                path,
                &asset_base(&grant.token),
            )
            .await,
    ))
}

/// The asset at `path` (relative to `assets/`) of what `grant` shows, `None` when the tree
/// ships no such file or does not load. Any `version` gets the current file: every preview
/// response is `no-store`, so a page rendered before a save that loads its stylesheet after
/// it gets the stylesheet now, as the page would on a reload.
pub async fn asset(
    state: &AppState,
    grant: &PreviewGrant,
    path: &str,
) -> Result<Previewed<Option<ThemeAsset>>, AdminError> {
    Ok(match load(state, grant).await? {
        Previewed::Shown(Ok(theme)) => Previewed::Shown(theme.asset(path).cloned()),
        Previewed::Shown(Err(_)) => Previewed::Shown(None),
        Previewed::Gone(why) => Previewed::Gone(why),
    })
}

/// `preview_theme`: render the public URL `path` with theme `theme_id` as of `from`
/// (`draft`, the default; `live`; or a revision number), for the caller. The page's asset
/// URLs carry a preview token minted for the caller, so they load for 15 minutes.
pub async fn preview_theme(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    path: &str,
    from: Option<&str>,
) -> Result<PreviewDto, AdminError> {
    editor(who)?;
    let path = page_path(path)?;
    let target = match from {
        None => PreviewTarget::Draft,
        Some(raw) => target_of(state, theme_id, StateRef::parse(raw, "from")?).await?,
    };
    let token = mint(state, who, theme_id, target).await?;
    let grant = PreviewGrant {
        token,
        theme: theme_id.to_owned(),
        target,
    };
    match render(state, &grant, &path).await? {
        Previewed::Shown(page) => Ok(PreviewDto {
            status: page.status,
            html: page.html,
            problems: page.problems,
        }),
        Previewed::Gone(why) => Err(AdminError::NotFoundBecause(why)),
    }
}

/// The preview target `state` names for theme `theme_id`: the draft, a revision, or the
/// live revision as it is now. `base` is no tree of its own, so it is refused.
pub async fn target_of(
    state: &AppState,
    theme_id: &str,
    at: StateRef,
) -> Result<PreviewTarget, AdminError> {
    Ok(match at {
        StateRef::Draft => PreviewTarget::Draft,
        StateRef::Revision(n) => PreviewTarget::Revision(n),
        StateRef::Live => {
            let live = stored(state)
                .state(theme_id)
                .await
                .refused()?
                .ok_or_else(|| {
                    AdminError::NotFoundBecause(format!("theme {theme_id} has no stored revisions"))
                })?
                .live;
            PreviewTarget::Revision(live)
        }
        StateRef::Base => {
            return Err(AdminError::BadRequest(
                "a preview shows the draft, live or a revision; base is not a tree of its own"
                    .to_owned(),
            )
            .on_field("from"));
        }
    })
}

/// `raw`, a public URL path to preview, normalized to start with one `/`. Refused when it
/// is no path: a scheme, a host (`//…`), a `.` or `..` segment (the browser would resolve the
/// frame's URL out of the preview), a query or fragment, a backslash or a control character.
pub fn page_path(raw: &str) -> Result<String, AdminError> {
    let trimmed = raw.trim();
    let invalid = || {
        AdminError::BadRequest(format!(
            "{raw:?} is not a path on this site; give one such as / or /hello-world"
        ))
        .on_field("path")
    };
    if trimmed.contains("://")
        || trimmed.starts_with("//")
        || trimmed.split('/').any(is_dot_segment)
        || trimmed
            .chars()
            .any(|c| matches!(c, '?' | '#' | '\\') || c.is_control())
    {
        return Err(invalid());
    }
    Ok(format!("/{}", trimmed.trim_start_matches('/')))
}

/// Whether `segment` is one a browser resolves as `.` or `..`, `%2e` counting as a dot
/// (WHATWG URL, "single-dot" and "double-dot" segments).
fn is_dot_segment(segment: &str) -> bool {
    let dots = segment.to_ascii_lowercase().replace("%2e", ".");
    dots == "." || dots == ".."
}

/// The loaded tree `grant` shows now, or the load error of a tree that does not load.
async fn load(
    state: &AppState,
    grant: &PreviewGrant,
) -> Result<Previewed<Result<Arc<PreviewTheme>, ferropress_serve::themes::gate::Issue>>, AdminError>
{
    let stored = stored(state);
    let theme_id = grant.theme.as_str();
    let tree = match grant.target {
        PreviewTarget::Draft => match stored.draft(theme_id).await.refused()? {
            Some(draft) => draft.tree,
            None => {
                return Ok(Previewed::Gone(format!(
                    "Theme {theme_id} has no draft now: it was published or discarded. \
                     Open the preview again from the editor to see what is live."
                )));
            }
        },
        PreviewTarget::Revision(n) => match stored.revision(theme_id, n).await {
            Ok(revision) => revision.tree,
            Err(StoredThemeError::NotFound(_)) => {
                return Ok(Previewed::Gone(format!(
                    "Revision {n} of theme {theme_id} no longer exists."
                )));
            }
            Err(e) => return Err(super::refusal(e)),
        },
    };
    let theme_values = ferropress_serve::load_theme_values(&state.store).await?;
    let key = PreviewKey {
        theme: theme_id.to_owned(),
        tree_hash: tree.hash(),
        values: serde_json::to_string(&theme_values).unwrap_or_default(),
    };
    let loaded = state
        .theme_previews
        .get_or_load(key, || async {
            let files = stored
                .files_of(&tree)
                .await
                .map_err(|e| missing_bytes(theme_id, e))?;
            let theme_id = theme_id.to_owned();
            tokio::task::spawn_blocking(move || PreviewTheme::load(&theme_id, files, &theme_values))
                .await
                .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
        })
        .await;
    Ok(Previewed::Shown(loaded))
}

/// A tree whose bytes could not be read, as the preview's problem.
fn missing_bytes(theme_id: &str, error: StoredThemeError) -> ferropress_serve::themes::gate::Issue {
    ferropress_serve::themes::gate::Issue::error(
        "files",
        format!("the files of theme {theme_id} could not be read: {error}"),
    )
}

/// The `User` row `id`.
async fn read_user(
    state: &AppState,
    id: ObjectId,
) -> Result<ferropress_core::value::Object, AdminError> {
    state
        .store
        .get(&TypeName::from(USER_TYPE), id)
        .await
        .map_err(AdminError::from)
}
