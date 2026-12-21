//! The built-in public theme's MiniJinja templates + stylesheet, ported from the
//! HTML-first design mockup (`crates/ferropress-theme/design/mockup.html`,
//! CLAUDE.md §2) — the reading counterpart to the admin's letterpress
//! "composing room" language.
//!
//! Three templates share one chrome: [`BASE_SRC`] holds the `<head>`, the
//! masthead (site title/tagline + island search mount), the colophon footer, the
//! inline stylesheet, and the island boot script; [`SINGLE_SRC`] and
//! [`HOME_SRC`] `{% extends %}` it and fill the `main` block. The chrome reads
//! **live** site settings (`site.*`) so a settings change needs no page
//! regeneration.
//!
//! The stylesheet lives in [`stylesheet`] and is spliced into [`BASE_SRC`] wrapped in
//! `{% raw %}`, so its CSS braces are never mistaken for MiniJinja delimiters. The
//! block body arrives already rendered by `ferropress-render`; the template only
//! frames it (marked `| safe`).

#[macro_use]
mod stylesheet;

/// Template name for the shared chrome.
pub const BASE_TEMPLATE: &str = "base.html";
/// Template name for a single post/page (the default).
pub const SINGLE_TEMPLATE: &str = "single.html";
/// Template name for the front-page galley (post list).
pub const HOME_TEMPLATE: &str = "home.html";
/// Template name for the built-in Full width **page** template (an alternate a Page may select;
/// see [`crate::page_templates`], which also covers the templates a theme declares).
pub const PAGE_WIDE_TEMPLATE: &str = "page-wide.html";
/// Template name for the not-found page. OPTIONAL for a disk theme: one that ships no
/// `404.html` gets core's minimal fallback document (see [`crate::render_not_found`]).
pub const NOT_FOUND_TEMPLATE: &str = "404.html";
/// Template name for a form's result page (`docs/design/forms.md`, 2.6). OPTIONAL for a disk
/// theme: one that ships no `form.html` gets core's fallback page (see
/// [`crate::render_form_result`]).
pub const FORM_RESULT_TEMPLATE: &str = "form.html";
/// Template name for the keyword-search results page (`/?s=…`,
/// `docs/design/keyword-search.md`). OPTIONAL for a disk theme: one that ships no
/// `search.html` gets core's fallback page (see [`crate::render_search`]).
pub const SEARCH_TEMPLATE: &str = "search.html";

/// The shared chrome: `<head>` (title/description/robots/canonical + the `meta.*` Open Graph /
/// Twitter card tags), the letterpress
/// masthead (live `site.title`/`site.tagline` + the `#fp-search` island mount when `features.search`), the
/// colophon, the inline stylesheet, and the island boot script. Child templates fill
/// `{% block main %}`. The `sidebar` widget area renders as a rail beside the main column
/// (`{% block rail %}`, with `{% block gauge_mod %}` switching the grid on), and the `footer`
/// area as a row above the colophon nav; a template that must span the page (page-wide)
/// empties both rail blocks.
pub const BASE_SRC: &str = concat!(
    r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="alternate" type="application/rss+xml" title="RSS feed" href="/feed.xml">
<link rel="alternate" type="application/atom+xml" title="Atom feed" href="/feed.atom">
<link rel="alternate" type="application/rss+xml" title="Comments feed" href="/comments/feed">
{% if comments_feed %}<link rel="alternate" type="application/rss+xml" title="{{ title }} — Comments feed" href="{{ comments_feed.rss }}">
{% endif %}{% if archive and archive.feed %}<link rel="alternate" type="application/rss+xml" title="{{ archive.name }} — RSS feed" href="{{ archive.feed.rss }}">
<link rel="alternate" type="application/atom+xml" title="{{ archive.name }} — Atom feed" href="{{ archive.feed.atom }}">
{% endif %}<title>{{ page_title }}</title>
{% if page_description %}<meta name="description" content="{{ page_description }}">
{% endif %}{% if site.noindex %}<meta name="robots" content="noindex, nofollow">
{% endif %}{% if canonical %}<link rel="canonical" href="{{ canonical }}">
{% endif %}{% if meta %}<meta property="og:type" content="{{ meta.type }}">
<meta property="og:title" content="{{ meta.title }}">
<meta property="og:site_name" content="{{ meta.site_name }}">
{% if meta.description %}<meta property="og:description" content="{{ meta.description }}">
{% endif %}{% if meta.url %}<meta property="og:url" content="{{ meta.url }}">
{% endif %}{% if meta.image %}<meta property="og:image" content="{{ meta.image }}">
{% endif %}<meta name="twitter:card" content="{{ meta.twitter_card }}">
<meta name="twitter:title" content="{{ meta.title }}">
{% if meta.description %}<meta name="twitter:description" content="{{ meta.description }}">
{% endif %}{% if meta.image %}<meta name="twitter:image" content="{{ meta.image }}">
{% endif %}{% endif %}<style>{% raw %}
"##,
    builtin_stylesheet!(),
    r##"{% endraw %}</style>
</head>
<body>
{%- macro widget_area(items) -%}{% for w in items %}<section class="widget widget--{{ w.kind }}">{% if w.title %}<h2 class="widget__title">{{ w.title }}</h2>{% endif %}{{ w.html | safe }}</section>{% endfor %}{%- endmacro -%}
{%- macro navtree(items, listid, flyout) -%}<ul class="navtree"{% if listid and flyout %} id="{{ listid }}"{% endif %}>{% for item in items %}{% set subid = listid ~ "-" ~ loop.index %}<li{% if item.children and flyout %} class="has-sub"{% endif %}>{% if item.href %}<a href="{{ item.href }}"{% if item.aria_current %} aria-current="page"{% endif %}{% if item.new_tab %} target="_blank" rel="noopener noreferrer"{% endif %}>{{ item.label }}</a>{% if item.children and flyout %}<button type="button" class="navsub-toggle" aria-expanded="false" aria-controls="{{ subid }}" aria-label="Show submenu for {{ item.label }}"><svg width="9" height="9" viewBox="0 0 10 10" aria-hidden="true"><path d="M1 3l4 4 4-4" stroke="currentColor" stroke-width="1.5" fill="none"/></svg></button>{% endif %}{% elif flyout and item.children %}<button type="button" class="navtree__label navsub-toggle" aria-expanded="false" aria-controls="{{ subid }}">{{ item.label }}<svg width="9" height="9" viewBox="0 0 10 10" aria-hidden="true" style="margin-left:.3rem"><path d="M1 3l4 4 4-4" stroke="currentColor" stroke-width="1.5" fill="none"/></svg></button>{% else %}<span class="navtree__label">{{ item.label }}</span>{% endif %}{% if item.children %}{{ navtree(item.children, subid, flyout) }}{% endif %}</li>{% endfor %}</ul>{%- endmacro -%}
<a class="skip" href="#main">Skip to content</a>
{% if preview_status %}<div class="preview-bar" role="status"><span class="preview-bar__tag">Preview</span><span class="preview-bar__msg">{{ preview_status }} &middot; a private draft, not the public page</span></div>
{% endif %}<div class="ruler" aria-hidden="true"></div>
<header class="masthead">
  <div class="gauge">
    <div class="masthead__mark" aria-hidden="true">
      <span class="regmark"><svg width="20" height="20" viewBox="0 0 20 20" fill="none"><circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.4"/><path d="M10 0v6.2M10 13.8V20M0 10h6.2M13.8 10H20" stroke="currentColor" stroke-width="1.4"/></svg></span>
    </div>
    {% if site.logo %}<a href="/" class="nameplate nameplate--logo"><img src="{{ site.logo }}" alt="{{ site.title }}"></a>
    {% else %}<a href="/" class="nameplate">{{ site.title }}</a>
    {% endif %}{% if site.tagline %}<p class="tagline">{{ site.tagline }}</p>{% endif %}
    <nav class="mastnav" aria-label="Primary" data-fp-disclosure>
      {% if nav.primary %}{{ navtree(nav.primary, "nav-primary", true) }}{% else %}<a href="/" {% if is_home %}aria-current="page"{% endif %}>Front page</a>{% endif %}
      {% if features.search %}<div id="fp-search"></div>{% endif %}
    </nav>
  </div>
</header>
<div class="ruler" aria-hidden="true"></div>
<main id="main">
  <div class="gauge{% block gauge_mod %}{% if widgets.sidebar %} gauge--rail{% endif %}{% endblock %}">
    <div class="column">
{% block main %}{% endblock %}
    </div>
    {% block rail %}{% if widgets.sidebar %}<aside class="rail" aria-label="Sidebar" data-fp-area="sidebar">{{ widget_area(widgets.sidebar) }}</aside>{% endif %}{% endblock %}
  </div>
</main>
<footer class="colophon">
  <div class="ruler" aria-hidden="true" style="opacity:.35"></div>
  <div class="gauge">
    {% if widgets.footer %}<div class="colophon-widgets" data-fp-area="footer">{{ widget_area(widgets.footer) }}</div>{% endif %}
    {% if nav.footer %}<nav class="colophon-nav" aria-label="Footer">{{ navtree(nav.footer, "nav-footer", false) }}</nav>
    {% else %}<div class="colophon__inner">
      <span class="colophon__mark"><span class="regmark"><svg width="13" height="13" viewBox="0 0 20 20" fill="none"><circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.6"/><path d="M10 1.5v5M10 13.5v5M1.5 10h5M13.5 10h5" stroke="currentColor" stroke-width="1.6"/></svg></span> &copy; {{ site.title }}</span>
      <span>Set in Ferropress</span>
    </div>{% endif %}
  </div>
</footer>
<script>{% raw %}
/* APG "Disclosure Navigation Menu (with top-level links)" controller. Progressive enhancement:
   marks <html> `fp-js` so the stylesheet switches from the no-JS hover/focus-within fallback to
   aria-expanded being the sole reveal. A submenu opens on button ACTIVATION (click/Enter/Space) or
   mouse hover — never on plain keyboard focus (a collapsed submenu is Tab-skipped; you activate to
   enter) — and closes on focus leaving the item, Escape (refocusing the button), or an outside click. */
(function () {
  document.documentElement.classList.add('fp-js');
  function setExpanded(btn, open) {
    if (!btn || (btn.getAttribute('aria-expanded') === 'true') === open) return;
    btn.setAttribute('aria-expanded', open ? 'true' : 'false');
  }
  document.querySelectorAll('[data-fp-disclosure]').forEach(function (nav) {
    nav.querySelectorAll('.navsub-toggle').forEach(function (btn) {
      var li = btn.closest('li');
      btn.addEventListener('click', function (e) {
        e.preventDefault();
        setExpanded(btn, btn.getAttribute('aria-expanded') !== 'true');
      });
      // Hover-open is a MOUSE-only enhancement: on touch, a tap's pointerenter would open the
      // submenu and the ensuing synthetic click would immediately toggle it shut, leaving the
      // child links unreachable (aria-expanded is the sole reveal once JS is active). Touch/pen
      // fall through to the click-toggle, which opens on the first tap.
      li.addEventListener('pointerenter', function (e) { if (e.pointerType === 'mouse') setExpanded(btn, true); });
      li.addEventListener('pointerleave', function (e) {
        if (e.pointerType === 'mouse' && !li.contains(document.activeElement)) setExpanded(btn, false);
      });
      li.addEventListener('focusout', function () {
        setTimeout(function () {
          if (!li.contains(document.activeElement) && !li.matches(':hover')) setExpanded(btn, false);
        }, 0);
      });
    });
    nav.addEventListener('keydown', function (e) {
      if (e.key !== 'Escape') return;
      var open = nav.querySelectorAll('.navsub-toggle[aria-expanded="true"]');
      if (!open.length) return;
      var btn = open[open.length - 1];
      setExpanded(btn, false);
      btn.focus();
      e.stopPropagation();
    });
  });
  document.addEventListener('click', function (e) {
    if (e.target.closest('[data-fp-disclosure]')) return;
    document.querySelectorAll('[data-fp-disclosure] .navsub-toggle[aria-expanded="true"]').forEach(function (b) {
      b.setAttribute('aria-expanded', 'false');
    });
  });
})();
/* Endless-scroll enhancement (progressive enhancement over the structural /page/{n} pager
   above — that pager is BOTH the no-JS/crawler fallback and this script's fetch source; no
   separate endpoint). Works identically on the home galley and a term archive, since both
   share this template and its data-fp-* hooks. Deliberately theme-agnostic (only data-fp-*
   selectors, no theme classes): a consuming theme that wants the same enhancement can copy
   this script verbatim into its own base template and keep it in sync from there — nothing
   here is specific to the built-in theme's own markup or styling.

   An IntersectionObserver sentinel placed just above the pager fetches the OLDER page's HTML
   (same-origin, plain GET), lifts its [data-fp-rows] children into THIS page's own list, and
   advances the pager's OWN [data-fp-next] href to that fetched page's — so scrolling can walk
   arbitrarily many pages, one fetch at a time, and the pager (if later un-hidden) always
   points at the CORRECT next page, never a stale/already-shown one. The pager stays visible
   and usable through every fetch attempt; it hides ONLY once a fetch actually SUCCEEDS
   (enhancement confirmed working), and reappears if a LATER fetch fails (graceful degrade
   back to manual pagination — no retry loop). It stays hidden once the listing is legitimately
   exhausted (a fetched page carried no further [data-fp-next]). Never steals focus — appended
   rows are inert, static content, exactly like the ones already on the page.

   Hiding the pager sets an INLINE `display` style, not the `hidden` IDL attribute — `hidden`
   only works through the UA stylesheet's `[hidden] { display: none }` rule, which loses to
   ANY author `display` declaration on the same element (both themes give the pager's own
   class `display: flex`), so `pagerNav.hidden = true` was a silent no-op. An inline style wins
   the cascade regardless of what a theme's stylesheet declares; restoring it to `''` (not
   `'flex'`) hands control back to the stylesheet rather than hardcoding a value here.

   Two more corrections past the FIRST successful fetch:
   - `history.replaceState` fires at the actual PAGE BOUNDARY, not when the fetch resolves —
     a one-shot IntersectionObserver on the newly-appended batch's FIRST row flips the address
     bar only once the reader has genuinely scrolled to it. This also fixes an auto-fetch at
     load (a short page 1 whose sentinel starts within the trigger margin) from silently
     rewriting the URL before any interaction, which would destroy the "/" history entry.
   - After a successful append, the sentinel is re-checked directly (`getBoundingClientRect`)
     and another fetch is chained immediately if it's still within the trigger margin — an
     IntersectionObserver callback only fires on a THRESHOLD CROSSING, so a target that was
     already intersecting and is STILL intersecting after the DOM mutation gets no further
     callback; without this, a short appended batch (few rows, no excerpts, a tall viewport)
     could strand the observer in an always-intersecting state with nothing left to trigger it. */
(function () {
  var rows = document.querySelector('[data-fp-rows]');
  var pagerNav = document.querySelector('[data-fp-pager]');
  var nextEl = document.querySelector('[data-fp-next]');
  if (!rows || !pagerNav || !nextEl || typeof IntersectionObserver === 'undefined') return;

  var sentinel = document.createElement('div');
  pagerNav.insertAdjacentElement('beforebegin', sentinel);

  var busy = false;

  function loadNext() {
    if (busy || !nextEl) return;
    var href = nextEl.getAttribute('href');
    busy = true;
    fetch(href, { headers: { 'Accept': 'text/html' } })
      .then(function (res) {
        if (!res.ok) throw new Error('fp-scroll: ' + res.status);
        return res.text();
      })
      .then(function (html) {
        var doc = new DOMParser().parseFromString(html, 'text/html');
        var fetchedRows = doc.querySelector('[data-fp-rows]');
        var firstNewRow = null;
        if (fetchedRows) {
          Array.prototype.slice.call(fetchedRows.children).forEach(function (li) {
            var adopted = document.adoptNode(li);
            rows.appendChild(adopted);
            if (!firstNewRow) firstNewRow = adopted;
          });
        }
        if (firstNewRow) {
          // Name THIS batch's URL only once its own first row is actually in view.
          var boundary = new IntersectionObserver(function (entries) {
            if (entries.some(function (entry) { return entry.isIntersecting; })) {
              history.replaceState(null, '', href);
              boundary.disconnect();
            }
          });
          boundary.observe(firstNewRow);
        }
        pagerNav.style.display = 'none'; // this fetch succeeded — enhancement is confirmed working
        var fetchedNext = doc.querySelector('[data-fp-next]');
        busy = false;
        if (fetchedNext) {
          // Keep the (now-hidden) pager's own link truthful, so a LATER failure can
          // un-hide it pointing at the page that actually failed, not a stale one.
          nextEl.setAttribute('href', fetchedNext.getAttribute('href'));
          // The append may not have pushed the sentinel out of the trigger margin (a short
          // batch on a tall viewport) — re-check directly and keep chaining rather than
          // waiting for an IntersectionObserver callback that a still-intersecting target
          // will never receive. Only on success: a failure leaves the visible fallback pager
          // in control instead of retrying in a loop.
          var rect = sentinel.getBoundingClientRect();
          if (rect.top < window.innerHeight + 400) loadNext();
        } else {
          nextEl = null; // exhausted — nothing further to fetch
          observer.disconnect();
        }
      })
      .catch(function () {
        // A network/server fault — fall back to the visible, manual pager (pointing at
        // whichever page actually failed) rather than silently stalling with no way forward.
        pagerNav.style.display = '';
        busy = false;
        observer.disconnect();
      });
  }

  var observer = new IntersectionObserver(
    function (entries) {
      if (entries.some(function (entry) { return entry.isIntersecting; })) loadNext();
    },
    { rootMargin: '400px' },
  );
  observer.observe(sentinel);
})();
{% endraw %}</script>
<script type="module">
import init from '/_fp/islands/ferropress_islands.js';
init({ module_or_path: '/_fp/islands/ferropress_islands_bg.wasm' });
</script>
</body>
</html>
"##
);

/// A single post/page: the dateline slug-line, headline, optional byline (posts
/// only) + featured image, the rendered proof body, and the comments island mount.
pub const SINGLE_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        {% if dateline or kicker %}<span class="slugline">{% if dateline %}<b>{{ dateline }}</b>{% endif %}{% if dateline and kicker %}<span class="dot"></span>{% endif %}{% if kicker %}{{ kicker }}{% endif %}</span>{% endif %}
        <h1 class="article__title">{{ title }}</h1>
        {% if author %}<div class="byline"><span class="byline__avatar" aria-hidden="true">{{ author_initials }}</span> By {% if author_url %}<a href="{{ author_url }}" rel="author">{{ author }}</a>{% else %}{{ author }}{% endif %}</div>{% endif %}
        {% set cats = terms | selectattr("hierarchical") | list %}{% set tags = terms | rejectattr("hierarchical") | list %}
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
      </header>
      {% if featured_image %}<figure class="figure"><img src="{{ featured_image }}" alt="{{ title }}"{% if featured_image_width %} width="{{ featured_image_width }}" height="{{ featured_image_height }}"{% endif %}{% if featured_image_srcset %} srcset="{{ featured_image_srcset }}" sizes="(max-width: 37rem) 100vw, 34rem"{% endif %} loading="lazy"></figure>{% endif %}
      <div class="proof-body">{{ body | safe }}</div>
      <div class="article__foot">
        <div class="press-rule" aria-hidden="true"></div>
        {% if not preview_status %}<div id="fp-comments"></div>{% endif %}
      </div>
    </article>
{% endblock %}
"##;

/// The front page: a galley of published posts (newest first), each a slug-line, its
/// categories ("filed under"), headline link, excerpt, tag chips, and — when the post has a
/// featured image — a thumbnail. Falls back to an empty-state line when there are none.
pub const HOME_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    {% if archive %}
    <header class="archive-head">
      <p class="eyebrow">{% if archive.kind == "date" %}Set in type · {% elif archive.kind == "author" %}Bylined · {% endif %}{{ archive.total }} {% if archive.total == 1 %}Proof{% else %}Proofs{% endif %} on file</p>
      <h1 class="archive-head__title">{{ archive.name }}</h1>
      {% if archive.description %}<p class="archive-head__desc">{{ archive.description }}</p>{% endif %}
    </header>
    {% else %}
    <p class="eyebrow">Latest from the galley</p>
    {% endif %}
    {% if posts %}
    <ol class="galley" data-fp-rows>
      {% for post in posts %}
      {% set cats = post.terms | selectattr("hierarchical") | list %}{% set tags = post.terms | rejectattr("hierarchical") | list %}
      <li class="proof{% if post.featured_image %} proof--figure{% endif %}">
        <div class="proof__text">
        <span class="slugline">{% if post.dateline %}<b>{{ post.dateline }}</b>{% endif %}{% if post.dateline and post.author %}<span class="dot"></span>{% endif %}{% if post.author %}{% if post.author_url %}<a href="{{ post.author_url }}" rel="author">{{ post.author }}</a>{% else %}{{ post.author }}{% endif %}{% endif %}</span>
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        <h2 class="proof__title"><a href="{{ post.url }}">{{ post.title | trim or "(no title)" }}</a></h2>
        {% if post.excerpt %}<p class="proof__excerpt">{{ post.excerpt }}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
        <a class="proof__more" href="{{ post.url }}">Read the proof &rarr;</a>
        </div>
        {% if post.featured_image %}<a class="proof__thumb" href="{{ post.url }}" tabindex="-1" aria-hidden="true"><img src="{{ post.featured_image }}" alt=""{% if post.featured_image_width %} width="{{ post.featured_image_width }}" height="{{ post.featured_image_height }}"{% endif %}{% if post.featured_image_srcset %} srcset="{{ post.featured_image_srcset }}" sizes="(max-width: 36rem) 100vw, 10rem"{% endif %} loading="lazy"></a>{% endif %}
      </li>
      {% endfor %}
    </ol>
    {% else %}
    {% if archive %}<p class="empty">No proofs filed under {{ archive.name }} yet.</p>{% else %}<p class="empty">Nothing set in type yet.</p>{% endif %}
    {% endif %}
    {% if pager %}
    <nav class="leaf" aria-label="Pagination" data-fp-pager>
      {% if pager.newer %}<a href="{{ pager.newer }}">&larr; Newer type</a>{% else %}<span class="spent">Front of the galley</span>{% endif %}
      {% if pager.older %}<a href="{{ pager.older }}" data-fp-next>Older type &rarr;</a>{% else %}<span class="spent">End of the galley</span>{% endif %}
    </nav>
    {% endif %}
{% endblock %}
"##;

/// The full-width **page** template ([`PAGE_WIDE_TEMPLATE`]): structurally identical to
/// [`SINGLE_SRC`] and consuming the IDENTICAL `SingleCtx`, differing only in the article's
/// `article--wide` class — so a Page that selects it breaks out of the reading gauge to a
/// full-width layout while every context variable (`is_home`, `preview_status`, byline,
/// dateline, featured image) composes exactly as on the default template.
pub const PAGE_WIDE_SRC: &str = r##"{% extends "base.html" %}
{% block gauge_mod %}{% endblock %}
{% block rail %}{% endblock %}
{% block main %}
    <article class="article--wide">
      <header class="article__head">
        {% if dateline or kicker %}<span class="slugline">{% if dateline %}<b>{{ dateline }}</b>{% endif %}{% if dateline and kicker %}<span class="dot"></span>{% endif %}{% if kicker %}{{ kicker }}{% endif %}</span>{% endif %}
        <h1 class="article__title">{{ title }}</h1>
        {% if author %}<div class="byline"><span class="byline__avatar" aria-hidden="true">{{ author_initials }}</span> By {% if author_url %}<a href="{{ author_url }}" rel="author">{{ author }}</a>{% else %}{{ author }}{% endif %}</div>{% endif %}
        {% set cats = terms | selectattr("hierarchical") | list %}{% set tags = terms | rejectattr("hierarchical") | list %}
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
      </header>
      {% if featured_image %}<figure class="figure"><img src="{{ featured_image }}" alt="{{ title }}"{% if featured_image_width %} width="{{ featured_image_width }}" height="{{ featured_image_height }}"{% endif %}{% if featured_image_srcset %} srcset="{{ featured_image_srcset }}" sizes="(max-width: 63rem) 100vw, 60rem"{% endif %} loading="lazy"></figure>{% endif %}
      <div class="proof-body">{{ body | safe }}</div>
      <div class="article__foot">
        <div class="press-rule" aria-hidden="true"></div>
        {% if not preview_status %}<div id="fp-comments"></div>{% endif %}
      </div>
    </article>
{% endblock %}
"##;

/// The not-found page ([`NOT_FOUND_TEMPLATE`]): the shared chrome around a short "not on file"
/// notice naming the requested `path`, with a way back to the front page. Its context is the
/// shared chrome fields plus `title` and `path` (`site.noindex` is always set — a miss is never
/// indexable).
pub const NOT_FOUND_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        <span class="slugline"><b>404</b><span class="dot"></span>Not on file</span>
        <h1 class="article__title">{{ title }}</h1>
      </header>
      <div class="proof-body">
        <p>Nothing is set in type at <code>{{ path }}</code>. It may have moved, or it never existed.</p>
        <p><a href="/">Return to the front page &rarr;</a></p>
      </div>
    </article>
{% endblock %}
"##;

/// A form's result page ([`FORM_RESULT_TEMPLATE`]): the shared chrome around the form's title,
/// the message, the form again when it was invalid, and a way back to the page it was on. Its
/// context is the shared chrome fields plus `title` and `form_result` (`site.noindex` is always
/// set).
pub const FORM_RESULT_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        <span class="slugline"><b>Form</b><span class="dot"></span>{{ form_result.status }}</span>
        <h1 class="article__title">{{ form_result.form.title }}</h1>
      </header>
      <div class="proof-body">
        <p class="fp-form-result fp-form-result--{{ form_result.status }}">{{ form_result.message }}</p>
        {% if form_result.form_html %}{{ form_result.form_html | safe }}{% endif %}
        <p><a href="{{ form_result.back_url }}">&larr; Back</a></p>
      </div>
    </article>
{% endblock %}
"##;

/// The keyword-search results page ([`SEARCH_TEMPLATE`]): the shared chrome around the query's
/// heading, a search box holding it, the results with their dates, bylines, categories and
/// excerpts, and the pager.
/// Its context is the shared chrome fields plus `title` and `search` (`site.noindex` is always
/// set).
pub const SEARCH_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        <span class="slugline"><b>Search</b><span class="dot"></span>{% if search.query %}{{ search.total }} {% if search.total == 1 %}result{% else %}results{% endif %}{% if search.listed < search.total %} &middot; best {{ search.listed }} listed{% endif %}{% else %}The whole site{% endif %}</span>
        <h1 class="article__title">{{ title }}</h1>
      </header>
      <div class="proof-body">
        <form class="search-form" role="search" action="/" method="get">
          <input type="search" name="s" value="{{ search.query }}" aria-label="Search the site">
          <button type="submit">Search</button>
        </form>
        {% if search.results %}
        <ol class="search-results">
          {% for result in search.results %}
          {% set cats = result.terms | selectattr("hierarchical") | list %}
          <li>
            <a class="search-results__title" href="{{ result.url }}">{{ result.title | trim or "(no title)" }}</a>
            {% if result.dateline or result.author %}<span class="search-results__date">{% if result.dateline %}{{ result.dateline }}{% endif %}{% if result.dateline and result.author %} &middot; {% endif %}{% if result.author %}{% if result.author_url %}<a href="{{ result.author_url }}" rel="author">{{ result.author }}</a>{% else %}{{ result.author }}{% endif %}{% endif %}</span>{% endif %}
            {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
            {% if result.excerpt %}<p class="search-results__excerpt">{{ result.excerpt }}</p>{% endif %}
          </li>
          {% endfor %}
        </ol>
        {% elif search.query %}
        <p>Nothing matched <q>{{ search.query }}</q>. Try different or fewer words.</p>
        {% else %}
        <p>Type a word or two to search the site.</p>
        {% endif %}
        {% if search.pager %}
        <nav class="leaf" aria-label="Pages of results">
          {% if search.pager.newer %}<a href="{{ search.pager.newer }}">&larr; Better matches</a>{% else %}<span class="spent">Best matches</span>{% endif %}
          <span class="spent">Page {{ search.pager.page }} of {{ search.pager.total_pages }}</span>
          {% if search.pager.older %}<a href="{{ search.pager.older }}">More matches &rarr;</a>{% else %}<span class="spent">Last of the matches</span>{% endif %}
        </nav>
        {% endif %}
      </div>
    </article>
{% endblock %}
"##;
