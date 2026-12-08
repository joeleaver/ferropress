//! The sign-in screen (and the boot screen that shows while the session is
//! checked): the brand over one plate on the paper, sentence case throughout,
//! drawn from tokens so it is right in either scheme.

pub(super) const LOGIN_CSS: &str = r#"
.login { min-height: 100vh; background: var(--paper); display: grid; grid-template-rows: 6px 1fr auto; }
.login__stage { display: grid; place-items: center; padding: 2rem 1.25rem; }
.login__plate { width: 100%; max-width: 23rem; }
.login .brand { display: flex; align-items: center; gap: .55rem; justify-content: center; margin-bottom: .3rem; }
.login .brand__word {
  font-family: var(--ff-display); font-weight: 700; font-size: 2rem;
  letter-spacing: .06em; text-transform: uppercase; color: var(--ink); margin: 0;
}
.brand__sub { text-align: center; font-size: .92rem; color: var(--steel); margin: 0 0 1.5rem; }
.login .card { padding: 1.6rem 1.6rem 1.4rem; }
.fp-admin .login :is(.rinch-text-input__label, .rinch-password-input__label) {
  font-size: .86rem; font-weight: 500; letter-spacing: 0; text-transform: none; color: var(--ink-2);
}
.login .field:last-of-type { margin-bottom: 1.25rem; }
.login .btn--primary { width: 100%; }
.login__boot { margin: 0; font-size: .92rem; color: var(--steel); }
.login__footer { text-align: center; padding: 1.5rem; font-size: .8rem; color: var(--steel-2); }
"#;
