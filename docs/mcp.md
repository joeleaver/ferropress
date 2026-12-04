# MCP: agents on your site

Every Ferropress site serves the [Model Context Protocol](https://modelcontextprotocol.io) at
**`/mcp`**. An AI agent connected there can do what you can do in the admin, as you: write and
publish posts, build pages, upload images, change settings. It can never do more than your role
allows, because it goes through the same code the admin does.

## Connect a client

1. **Get a token.** In the admin, open **Profile → API tokens**, name the token after the agent or
   machine that will use it, and copy it. It looks like `fpat_…` and is shown only once.
   From a shell on the server you can mint one instead:

   ```bash
   ferropress-server create-token --username you --name "laptop agent"
   ```

   `list-tokens --username you` and `revoke-token --username you --id <id>` manage them.

2. **Point the client at the site** with the token as a bearer header. For Claude Code:

   ```bash
   claude mcp add --transport http my-blog https://blog.example.com/mcp --header "Authorization: Bearer fpat_…"
   ```

   Any client that speaks Streamable HTTP works the same way: the URL is `https://<your site>/mcp`,
   and every request carries `Authorization: Bearer <token>`.

## How it works

- **Transport.** Streamable HTTP, stateless: each POST carries one JSON-RPC message and gets its
  answer as JSON. Nothing is kept between requests.
- **Auth.** A request without a valid token is refused with `401` and a
  `WWW-Authenticate: Bearer` challenge before any MCP message is read. The admin's session cookie
  is not accepted at `/mcp`, so a web page can't use your browser session to drive it.
- **Tokens.** A token acts as its owner, with the role the owner has *at that request*: demote a
  user and their tokens shrink with them; delete the user and their tokens go too. Like
  WordPress application passwords, a token is independent of your password and sessions:
  changing your password or signing out leaves it working, and you end it by revoking it.
  Only a SHA-256 digest of each token is stored. A token can't list, mint or revoke tokens, or
  change a password.
- **One code path.** Every tool calls the same service the admin's HTTP API calls, with the same
  caller. Roles, validation, redirects on a slug change, menu updates and page regeneration all
  happen exactly as they do from the admin.

## Content

Posts and pages are read and written as **Markdown** (CommonMark with strikethrough). Every read
returns the body twice: as Markdown and as Ferropress's block-tree JSON, with
`markdown_complete: false` and a list of what was left out when Markdown can't say everything (an
embed, a plugin block). To edit such a body without losing those parts, write `block_tree`
instead of `markdown`.

Images in a body are uploaded media: call `upload_media`, then put the returned URL in the
Markdown as `![alt text](/media/<uuid>)`, alone in its paragraph.

Publish dates are wall-clock times in the site's time zone, `YYYY-MM-DDTHH:MM:SS` (`whoami`
tells you the zone). Publishing with a future date schedules the item.

## Tools

| Area | Tools |
|---|---|
| You | `whoami` |
| Posts | `list_posts`, `get_post`, `create_post`, `update_post`, `publish_post`, `schedule_post`, `unpublish_post`, `delete_post` (to the trash) |
| Pages | `list_pages`, `get_page`, `create_page`, `update_page`, `publish_page`, `schedule_page`, `unpublish_page`, `delete_page`, `list_page_templates` |
| Media | `upload_media`, `list_media`, `get_media`, `set_media_alt`, `delete_media` |
| Settings | `get_settings`, `update_settings` |

`update_*` changes only the fields you give; giving two that contradict each other (a
`featured_media` and `clear_featured_media`, say) is refused. A body may be up to 2 MiB as
block-tree JSON, the same limit the admin editor has. Refusals come back as tool errors the agent can read:
`{"error": "forbidden" | "not_found" | "invalid_input" | "conflict", "message": "…", "field": "…"}`.

## Parity with the admin

The rule is that anything you can do in the admin, an agent can do over MCP.
`crates/ferropress-http/src/mcp/parity.rs` lists every admin route and the tools that do the same
thing, or the unit of work that will add them; a test fails when an admin route has no entry.
Not yet covered: categories and tags (`mcp-terms`), menus (`mcp-menus`), widgets
(`mcp-widgets`), comment moderation (`mcp-comments`), users and your profile (`mcp-users`),
redirects (`mcp-redirects`), plugin settings (`mcp-plugins`) and draft previews (`mcp-preview`).
The theme is chosen in the site settings, which MCP already covers.

Signing in and out, and managing passwords and tokens, stay out of MCP on purpose: a credential
must not be able to manage credentials.

## Notes

- The path `/mcp` is reserved: a post or page can't take the slug `mcp`. A post that had it
  before this release is still stored, but the MCP endpoint answers that URL; give it a new slug.
- There is no standard yet for a site to advertise its MCP endpoint, so Ferropress doesn't guess
  at one; it is always `/mcp`.
