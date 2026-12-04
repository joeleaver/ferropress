//! The theme code editor spike's styles (`app/code_editor.rs`): the open file's
//! path and grammar over the editor, which fills a fixed-height well (rinch-ce's
//! `CodeEditor` fills its container and scrolls inside it).

pub(super) const CODE_EDITOR_CSS: &str = r#"
.code-file{margin-top:.4rem;border:1px solid var(--rule);border-radius:var(--radius);background:var(--paper-raise);box-shadow:var(--shadow)}
.code-file__head{display:flex;align-items:baseline;gap:.8rem;padding:.55rem .9rem;border-bottom:1px solid var(--rule)}
.code-file__path{font-family:var(--ff-mono);font-size:.85rem;color:var(--ink);overflow-wrap:anywhere}
.code-file__lang{margin-left:auto;font-family:var(--ff-ui);font-size:.72rem;letter-spacing:.06em;text-transform:uppercase;color:var(--steel-tag)}
.code-file__editor{height:min(32rem,70vh);overflow:hidden;border-radius:0 0 var(--radius) var(--radius)}
"#;
