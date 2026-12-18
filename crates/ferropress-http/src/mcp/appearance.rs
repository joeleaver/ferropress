//! Appearance tools: a theme's own options (what its `theme.toml` declares under
//! `[settings]`). They call [`crate::admin::theme_settings::service`], the code the admin's
//! Appearance screen runs, as the token's user (`ManageSettings`: Administrators). Which
//! theme the site uses is a site setting (`appearance.theme`), covered by
//! `get_settings`/`update_settings`. `list_block_styles` lists the styles the active theme
//! declares (`[block_styles]`), as the editor's Style menu does
//! ([`crate::admin::block_styles`]), `list_font_sizes` its font sizes
//! (`[[font_sizes]]`), as the Size menu does ([`crate::admin::font_sizes`]), and
//! `list_colors` its text colours (`[[colors]]`), as the colour menu does
//! ([`crate::admin::colors`]).

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::theme_settings::service;
use crate::admin::{block_styles, colors, font_sizes};

use super::FerropressMcp;
use super::reply::{caller, reply};

/// `get_theme_settings` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct GetThemeSettings {
    /// The theme's id, e.g. "minimal". Omit it for the theme the site renders now. The
    /// registered themes are the choices of the `appearance.theme` field in get_settings'
    /// `schema`.
    #[serde(default)]
    pub theme: Option<String>,
}

/// `update_theme_settings` arguments. Any other argument is refused, so a misspelt
/// `reset` can't pass as a no-op write.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateThemeSettings {
    /// The theme's id, e.g. "minimal". Omit it for the theme the site renders now. Any
    /// registered theme can be set up, active or not; each keeps its own values.
    #[serde(default)]
    pub theme: Option<String>,
    /// Options to save, `key -> value`, using the keys and types get_theme_settings'
    /// `schema` lists. Keys you leave out are unchanged.
    #[serde(default)]
    pub values: serde_json::Map<String, serde_json::Value>,
    /// Option keys to reset: their saved value is deleted and the theme's default applies
    /// again. A key can't be both in `values` and here.
    #[serde(default)]
    pub reset: Vec<String>,
}

#[tool_router(router = appearance_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the block styles the active theme declares: each style's `name`, `label` and the block kinds it applies to (`blocks`, from layout, cell, image, gallery, button). A block wears one by name as its `style` field in block-tree JSON (`{\"uid\": …, \"kind\": {…}, \"style\": \"card\"}`) and renders with the class `fp-style-<name>`, which the theme's CSS draws. A style the theme doesn't declare is kept but draws nothing under this theme. Markdown has no styles: markdown_omits names any it would lose.",
        annotations(read_only_hint = true)
    )]
    async fn list_block_styles(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(block_styles::list(&self.state, &who).map(|styles| json!({ "styles": styles })))
    }

    #[tool(
        description = "List the font sizes the active theme declares, in its order: each size's `name` and `label`. A paragraph or heading takes one by name as the `font_size` field of its kind in block-tree JSON (`{\"uid\": …, \"kind\": {\"type\": \"paragraph\", \"runs\": […], \"font_size\": \"large\"}}`) and renders with the class `fp-size-<name>`, which the theme's CSS draws; leave it out for the theme's own size. A size the theme doesn't declare is kept but changes nothing under this theme. Markdown has no sizes: markdown_omits names any it would lose.",
        annotations(read_only_hint = true)
    )]
    async fn list_font_sizes(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(font_sizes::list(&self.state, &who).map(|sizes| json!({ "sizes": sizes })))
    }

    #[tool(
        description = "List the text colours the active theme declares, in its order: each colour's `name` (lowercase letters only), `label` and `swatch` (`#rrggbb`, how it looks). A run of text takes one by name as its `color` in block-tree JSON (`{\"text\": \"word\", \"color\": \"accent\"}`), or in Markdown as `<span style=\"color:accent\">word</span>`, and renders with the class `fp-color-<name>`, which the theme's CSS draws. A run may instead hold an exact colour, `#rrggbb` or `#rrggbbaa` in lowercase (as an import keeps the colour the old site showed), rendered as that colour whatever the theme. A letters-only value is always a theme colour, never a CSS colour keyword; a name the theme doesn't declare is kept but shows as normal text under this theme. Leave `color` out for the theme's own text colour.",
        annotations(read_only_hint = true)
    )]
    async fn list_colors(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(colors::list(&self.state, &who).map(|colors| json!({ "colors": colors })))
    }

    #[tool(
        description = "Get a theme's own options (what the theme declares it can be configured with): `theme` (its id), `label`, the `schema` describing each option (label, type, range or choices, default), `values` (every option's current value, the saved one or else the theme's default), and `saved` (the keys whose value was saved; a key not listed shows the default). Use `saved` to avoid overwriting a choice someone already made.",
        annotations(read_only_hint = true)
    )]
    async fn get_theme_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(GetThemeSettings { theme }): Parameters<GetThemeSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let id = theme.unwrap_or_else(|| self.state.theme.rendered_id());
        reply(service::get(&self.state, &who, &id).await)
    }

    #[tool(
        description = "Change a theme's own options: save `values` and/or `reset` keys to the theme's default. Every key is checked against the theme's schema (an undeclared key, a value out of range or not among the choices, or a key both set and reset is refused, naming each bad key, and nothing is saved). The public site shows the change within moments, with no restart. Answers what get_theme_settings answers, after the change."
    )]
    async fn update_theme_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(UpdateThemeSettings {
            theme,
            values,
            reset,
        }): Parameters<UpdateThemeSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let id = theme.unwrap_or_else(|| self.state.theme.rendered_id());
        reply(service::put(&self.state, &who, &id, &values, &reset).await)
    }
}
