//! The Site files screen's styles (`design/site-files-mockup.html`, in the revamp's
//! table): a row's address in mono links to the file on the site; the upload form's
//! file picker row, and the "replace the file there" box; one file's facts.

pub(super) const SITE_FILES_CSS: &str = r#"
.sfile__intro{margin:0 0 1rem;font-size:.9rem;line-height:1.45;color:var(--steel);max-width:44rem}
.sfile__path{font-family:var(--ff-mono);font-size:.88rem;font-weight:500;color:var(--ink);overflow-wrap:anywhere;text-decoration:none}
.sfile__path:hover{color:var(--minium);text-decoration:underline}
.sfile__size,.sfile__when{font-size:.86rem;color:var(--steel);white-space:nowrap}
.sfile__empty{padding:2rem 1.6rem;margin-top:1rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
.sfile__pickrow{display:flex;flex-wrap:wrap;align-items:center;gap:.4rem 1rem}
.sfile__picked{font-family:var(--ff-mono);font-size:.86rem;color:var(--ink);overflow-wrap:anywhere}
.sfile__hint{margin:.4rem 0 0;font-size:.8rem;color:var(--steel)}
.sfile__err{margin:.35rem 0 0;font-size:.84rem;font-weight:600;color:var(--minium-deep)}
.sfile__replace{display:flex;gap:.5rem;align-items:center;margin:.6rem 0 0;font-size:.88rem;color:var(--ink)}
.sfile__facts{margin:.9rem 0 1rem;display:grid;grid-template-columns:auto 1fr;gap:.3rem 1.2rem;font-size:.88rem}
.sfile__facts dt{color:var(--steel)}
.sfile__facts dd{margin:0;font-family:var(--ff-mono);color:var(--ink);overflow-wrap:anywhere}
"#;
