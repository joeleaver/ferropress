//! The Redirects screen's styles (`design/redirects-mockup.html`): a row reads
//! "from → to", then who made it (an administrator's is marked), its status stamp (solid for a permanent move, dashed for a
//! temporary one) and the edit cue.

pub(super) const REDIRECTS_CSS: &str = r#"
.redir{grid-template-columns:minmax(0,1fr) auto auto auto}
.redir__origin{font-size:.72rem;letter-spacing:.06em;text-transform:uppercase;color:var(--steel-tag)}
.redir__origin--manual{color:var(--ink);font-weight:600}
.redir__note{margin:.9rem 0 0;font-size:.85rem;color:var(--steel);max-width:44rem}
.redir__route{display:flex;flex-wrap:wrap;align-items:baseline;gap:.15rem .6rem;min-width:0;font-family:var(--ff-mono);font-size:.9rem}
.redir__from{color:var(--ink);font-weight:500;overflow-wrap:anywhere}
.redir__arrow{color:var(--minium)}
.redir__to{color:var(--steel);overflow-wrap:anywhere}
.redir__off{font-family:var(--ff-ui);font-size:.72rem;letter-spacing:.06em;text-transform:uppercase;color:var(--steel-tag)}
.stamp--permanent{color:var(--green)}
.stamp--temporary{color:var(--ochre);border-style:dashed}
.redir__intro{margin:.9rem 0 .4rem;font-size:.88rem;color:var(--steel);max-width:44rem}
.redir__empty{padding:2rem 1.6rem;margin-top:1rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
@media (max-width:820px){.redir{grid-template-columns:minmax(0,1fr) auto auto}.redir .row__edit{display:none}}
"#;
