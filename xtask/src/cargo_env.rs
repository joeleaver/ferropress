//! The environment of one cargo (or rustc) invocation: this process's environment
//! plus overrides. Every build `dist` runs passes none; `dist-repro-check` uses them
//! to build its second copy of the archive with another `CARGO_HOME`, `HOME`,
//! toolchain and target dir ([`crate::dist_repro`]).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

/// Environment overrides for one invocation, on top of this process's environment.
#[derive(Default, Clone)]
pub struct CargoEnv {
    /// In the order they were made; a later one for the same key wins. `None`
    /// removes the variable.
    vars: Vec<(OsString, Option<OsString>)>,
}

impl CargoEnv {
    /// Set `key` to `value` for the invocation.
    pub fn set(&mut self, key: &str, value: impl Into<OsString>) {
        self.vars.push((key.into(), Some(value.into())));
    }

    /// Unset `key` for the invocation.
    pub fn remove(&mut self, key: &str) {
        self.vars.push((key.into(), None));
    }

    /// `key` as the invocation will see it.
    pub fn var_os(&self, key: &str) -> Option<OsString> {
        match self.vars.iter().rev().find(|(k, _)| k == key) {
            Some((_, value)) => value.clone(),
            None => std::env::var_os(key),
        }
    }

    /// Put the overrides on `command`.
    pub fn apply(&self, command: &mut Command) {
        for (key, value) in &self.vars {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
    }

    /// A command that runs `tool` (the program the variable `var` names, else
    /// `default` from `PATH`) in `cwd`, with the overrides.
    fn tool(&self, var: &str, default: &str, cwd: &Path) -> Command {
        let program = self
            .var_os(var)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| default.into());
        let mut command = Command::new(program);
        self.apply(&mut command);
        command.current_dir(cwd);
        command
    }

    /// A command that runs cargo (`CARGO`, as cargo sets it for xtask, else `cargo`)
    /// in `cwd`. The directory matters: cargo reads its config files from there up,
    /// a relative `CARGO_HOME` is relative to it, and rustup picks the toolchain
    /// from the `rust-toolchain.toml` found from there.
    pub fn cargo(&self, cwd: &Path) -> Command {
        self.tool("CARGO", "cargo", cwd)
    }

    /// A command that runs rustc (`RUSTC`, else `rustc`) in `cwd`: the compiler cargo
    /// itself runs when started by [`CargoEnv::cargo`] in the same dir.
    pub fn rustc(&self, cwd: &Path) -> Command {
        self.tool("RUSTC", "rustc", cwd)
    }
}

/// The `CARGO_HOME` cargo uses when it runs in `cwd` with `env`: the variable if
/// set and not empty, joined to `cwd` (so a relative one is relative to the dir
/// cargo runs in, as cargo resolves it), else `.cargo` in the home dir (`HOME`).
pub fn cargo_home(env: &CargoEnv, cwd: &Path) -> Result<PathBuf> {
    if let Some(home) = env.var_os("CARGO_HOME").filter(|h| !h.is_empty()) {
        return Ok(cwd.join(home));
    }
    let home = env
        .var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .context("no CARGO_HOME and no home dir")?;
    Ok(home.join(".cargo"))
}

/// The absolute dir `command` will run in: its own current dir (relative to ours
/// if relative), else ours.
pub fn command_dir(command: &Command) -> Result<PathBuf> {
    let here = std::env::current_dir().context("reading the current dir")?;
    Ok(match command.get_current_dir() {
        Some(dir) => here.join(dir),
        None => here,
    })
}

/// Whether `key` is unset or empty in `env`.
pub fn is_unset(env: &CargoEnv, key: &str) -> bool {
    env.var_os(key)
        .is_none_or(|v| v.as_os_str() == OsStr::new(""))
}

#[cfg(test)]
mod tests {
    use super::{CargoEnv, cargo_home};
    use std::path::Path;

    #[test]
    fn a_relative_cargo_home_is_relative_to_the_dir_cargo_runs_in() {
        let mut env = CargoEnv::default();
        env.set("CARGO_HOME", "vendor/cargo");
        assert_eq!(
            cargo_home(&env, Path::new("/w/checkout")).unwrap(),
            Path::new("/w/checkout/vendor/cargo")
        );
        env.set("CARGO_HOME", "/abs/cargo");
        assert_eq!(
            cargo_home(&env, Path::new("/w/checkout")).unwrap(),
            Path::new("/abs/cargo")
        );
    }

    #[test]
    fn an_empty_cargo_home_means_the_home_dirs() {
        let mut env = CargoEnv::default();
        env.set("CARGO_HOME", "");
        env.set("HOME", "/home/someone");
        assert_eq!(
            cargo_home(&env, Path::new("/w")).unwrap(),
            Path::new("/home/someone/.cargo")
        );
    }

    #[test]
    fn the_last_override_wins_and_remove_unsets() {
        let mut env = CargoEnv::default();
        env.set("XTASK_TEST_VAR", "a");
        env.set("XTASK_TEST_VAR", "b");
        assert_eq!(env.var_os("XTASK_TEST_VAR").unwrap(), "b");
        env.remove("XTASK_TEST_VAR");
        assert_eq!(env.var_os("XTASK_TEST_VAR"), None);
        // PATH is set in any environment a test runs in; removing hides it.
        let mut env = CargoEnv::default();
        assert!(env.var_os("PATH").is_some());
        env.remove("PATH");
        assert!(env.var_os("PATH").is_none());
    }
}
