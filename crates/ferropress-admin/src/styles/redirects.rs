//! The Redirects screen's styles (`design/redirects-mockup.html`, in the revamp's
//! table): a row reads "from → to" in mono (the route opens its editor), then who
//! made it (an administrator's is marked), and its status pill (solid for a
//! permanent move, dashed for a temporary one).

pub(super) const REDIRECTS_CSS: &str = r#"
.redir__intro{margin:0 0 1rem;font-size:.9rem;line-height:1.45;color:var(--steel);max-width:44rem}
.redir__route{display:flex;flex-wrap:wrap;align-items:baseline;gap:.15rem .6rem;min-width:0;padding:0;border:0;background:none;text-align:left;font-family:var(--ff-mono);font-size:.88rem;cursor:pointer}
.redir__route:hover .redir__from{color:var(--minium)}
.redir__from{color:var(--ink);font-weight:500;overflow-wrap:anywhere}
.redir__arrow{color:var(--minium)}
.redir__to{color:var(--steel);overflow-wrap:anywhere}
.redir__off{display:block;margin-top:.15rem;font-size:.76rem;color:var(--steel)}
.redir__origin{font-size:.86rem;color:var(--steel)}
.redir__origin--manual{color:var(--ink-2);font-weight:500}
.redir__note{margin:.4rem 0 0;font-size:.85rem;color:var(--steel);max-width:40rem}
.stamp--permanent{background:var(--green-wash);color:var(--green)}
.stamp--temporary{background:transparent;color:var(--ochre);border:1px dashed var(--ochre-line)}
.redir__empty{padding:2rem 1.6rem;margin-top:1rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
"#;
