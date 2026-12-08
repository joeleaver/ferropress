//! The sign-in screen (and the boot screen that shows while the session is
//! checked): the brand plate on the paper.

pub(super) const LOGIN_CSS: &str = r#"
.login { min-height: 100vh; background: var(--paper); display: grid; grid-template-rows: 6px 1fr auto; }
.login__stage { display: grid; place-items: center; padding: 2rem; }
.login__plate { width: 100%; max-width: 25rem; }
.login .brand { display: flex; align-items: center; gap: .6rem; justify-content: center; margin-bottom: .35rem; }
.login .brand__word {
  font-family: var(--ff-display); font-weight: 700; font-size: 2rem;
  letter-spacing: .06em; text-transform: uppercase; color: var(--ink); margin: 0;
}
.brand__sub {
  text-align: center; font-family: var(--ff-mono); font-size: .72rem;
  letter-spacing: .28em; text-transform: uppercase; color: var(--steel); margin: 0 0 1.75rem;
}
.brand__sub::before, .brand__sub::after { content: "—"; margin: 0 .5rem; color: var(--steel-2); }

.login__footer {
  text-align: center; padding: 1.5rem; font-family: var(--ff-mono);
  font-size: .72rem; letter-spacing: .16em; text-transform: uppercase; color: var(--steel-2);
}
.login .btn--primary { width: 100%; }
"#;
