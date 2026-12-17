# Analytics

Ferropress can add an analytics provider's script to your public pages, so a site that ran
Google Analytics from its WordPress theme or a plugin keeps measuring after the move. You give
it the provider and your id; core adds the provider's own snippet. Nothing else can be put in
the page this way: there is no free-form "head code" box.

Google Analytics 4 is the provider supported today.

## Privacy: off by default, and consent is yours

- **No analytics by default.** A new site, and an imported one, measures nothing until an
  Administrator chooses a provider. Ferropress itself never collects visitor data for anyone.
- **Consent is the site's responsibility.** Ferropress shows no cookie or consent banner. If
  the law where you or your visitors are needs consent before analytics runs (the EU's GDPR
  and ePrivacy rules, for example), your site has to ask for it. Google's
  [consent mode](https://developers.google.com/tag-platform/security/guides/consent) is one
  way: a theme script that sets the consent defaults runs before the snippet, because core
  adds the snippet at the end of the head (see [For theme authors](#for-theme-authors)).
- Tell visitors what you measure in your privacy policy, as the provider's terms require.

## Setting it up

In the admin, **Settings › Analytics**:

1. **Provider**: choose **Google Analytics 4**.
2. **Measurement ID**: paste the id from Google Analytics (Admin › Data streams › your web
   stream). It is `G-` followed by letters and digits, like `G-ABC123XYZ9`. Space around it is
   dropped and it is saved in upper case.
3. **Save changes.** Every public page has the snippet from the next request on, pages
   already cached included: nothing needs rebuilding.

An id that isn't a GA4 measurement id (an old Universal Analytics `UA-…` id, say, or anything
with spaces or punctuation) is refused, and nothing is saved. Choosing GA4 with no id is
refused too.

To stop measuring, set **Provider** to **None** and save. The snippet leaves every page at
the next request. The id stays stored, so choosing GA4 again brings it back.

Over MCP, `update_settings` does the same with the keys `analytics.provider` (`"none"` or
`"ga4"`) and `analytics.id`, and refuses a bad id as `invalid_input` on `analytics.id`
(see [mcp.md](mcp.md)).

## What is added, and where

With GA4 chosen, core adds Google's standard `gtag.js` snippet:

```html
<script async src="https://www.googletagmanager.com/gtag/js?id=G-ABC123XYZ9"></script>
<script data-fp-analytics="ga4" data-measurement-id="G-ABC123XYZ9">window.dataLayer=window.dataLayer||[];function gtag(){dataLayer.push(arguments);}gtag('js',new Date());gtag('config',document.currentScript.dataset.measurementId);</script>
```

- **Every public page** gets it: posts, pages, the front page and listings, archives, the
  not-found page, and the page that answers a form post.
- **Never the admin**: not its screens, not a draft preview, not the theme preview. Editors
  checking a draft are not counted as visitors.
- It goes **just before `</head>`**, after the theme's own head markup.

### Content Security Policy

Ferropress sends no `Content-Security-Policy` on public pages. If you add one at a proxy in
front of the site, it has to allow the snippet:

- `script-src`: `https://www.googletagmanager.com`, and the inline script by its hash,
  `'sha256-HaBLg6w08INoJNxUO/YIItOb7kmDl/Wjch8AdQGSuyE='`. The inline script reads the id from
  its own attribute, so its bytes, and this hash, are the same for every site and id.
- `connect-src` and `img-src`: the hosts Google Analytics sends hits to (Google lists them in
  its [CSP guide](https://developers.google.com/tag-platform/security/guides/csp)).

The islands' loader in the theme is an inline script too, so a CSP for the site needs its
hash (or a nonce your proxy adds) as well. A page with a [form](themes.md#forms) loads
`/_fp/forms.js` and posts to the site itself: `script-src`, `connect-src` and `form-action` need
`'self'`.

## For theme authors

A theme needs nothing for analytics, and templates see nothing of it: there is no template
variable, and the snippet is not part of `site`. Core adds it to the page your templates
rendered, before the first `</head>` (a `</head>` inside a comment, a script, a style or the
title doesn't count). A template that leaves `</head>` out gets the snippet before `<body>`;
one with neither tag gets none, so keep `</head>` in `base.html` (and `404.html`).

Because the snippet comes after everything in your head, a script of yours there runs first.
That is where a consent default goes, if your theme offers one:

```html
<script>
window.dataLayer = window.dataLayer || [];
function gtag(){dataLayer.push(arguments);}
gtag('consent', 'default', { analytics_storage: 'denied' });
</script>
```

A theme can't turn the snippet off: it follows the site's setting.
