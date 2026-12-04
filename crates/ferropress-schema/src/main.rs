//! Ferropress schema tool. Prints the canonical SDL, validates it, and drives the
//! additive open-time reconcile against a data directory.
//!
//! `print`   — emit the canonical rhypedb SDL (the single source of truth in
//!             `ferropress-schema-sdl`).
//! `check`   — parse + validate the canonical SDL (cheap CI/pre-commit guard).
//! `migrate` — open the embedded store under `--data-dir`, which runs rhypedb's
//!             additive open-time reconcile (creating any missing types/fields),
//!             then provision the default taxonomies (once per site) and date
//!             any Published post/page with no `published_at` and rewrite any
//!             redirect stored before the escaped path form in that form (the
//!             same code the server runs on every start), and report success.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use ferropress_core::publish::backfill_published_at;
use ferropress_core::redirects::backfill_escaped_paths;
use ferropress_core::seed::{Provisioned, SeedOutcome, provision_defaults};

#[derive(Parser)]
#[command(
    name = "ferropress-schema",
    about = "Ferropress schema + migration tool"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the canonical rhypedb SDL.
    Print,
    /// Parse + validate the canonical SDL.
    Check,
    /// Open `--data-dir` on the canonical schema (runs the additive reconcile).
    Migrate {
        #[arg(long, env = "FERROPRESS_DATA_DIR")]
        data_dir: std::path::PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Print => {
            println!("{}", ferropress_schema_sdl::SCHEMA_SDL);
            Ok(())
        }
        Cmd::Check => {
            ferropress_schema_sdl::parsed_schema()
                .context("canonical Ferropress SDL failed to parse/validate")?;
            eprintln!("ok: canonical schema parses + validates");
            Ok(())
        }
        Cmd::Migrate { data_dir } => {
            // Opening the embedded store materializes the canonical schema and runs
            // rhypedb's additive open-time reconcile (missing types/fields are
            // created; existing data is left in place). That IS the migration for
            // additive changes; a destructive cutover would go through
            // `run_migrations` in a later pass.
            let store = ferropress_store_embedded::EmbeddedStore::open(&data_dir)
                .with_context(|| format!("opening embedded store at {}", data_dir.display()))?;
            // Provision the default taxonomies: the same once-per-site seed the
            // server runs on every start (a site seeded before, even one whose
            // owner deleted a default since, is left alone). The store verbs are
            // async — one small runtime drives them.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("building the seed runtime")?;
            let provisioned = runtime
                .block_on(provision_defaults(&store))
                .context("provisioning the default taxonomies")?;
            match provisioned {
                Provisioned::AlreadySeeded => {
                    eprintln!("seed: default taxonomies were seeded before; nothing to do")
                }
                Provisioned::Seeded(report) => {
                    for (key, outcome) in report {
                        match outcome {
                            SeedOutcome::Created => eprintln!("seed: created taxonomy {key:?}"),
                            SeedOutcome::AlreadyPresent => {
                                eprintln!("seed: taxonomy {key:?} already present")
                            }
                        }
                    }
                }
            }
            // Date Published posts/pages written before the publish-date stamp
            // existed (idempotent: a dated row is never touched).
            let dated = runtime
                .block_on(backfill_published_at(&store))
                .context("backfilling publish dates")?;
            eprintln!(
                "backfill: dated {} published post(s)/page(s) from their creation time",
                dated.updated
            );
            if dated.undatable > 0 {
                eprintln!(
                    "backfill: {} published post(s)/page(s) have no creation date and stay undated",
                    dated.undatable
                );
            }
            // Rewrite redirects stored before the escaped path form (idempotent: a row in
            // that form is never touched).
            let paths = runtime
                .block_on(backfill_escaped_paths(&store))
                .context("rewriting redirect paths in the escaped form")?;
            eprintln!(
                "backfill: rewrote {} redirect(s) in the escaped path form",
                paths.updated
            );
            if paths.clashed > 0 {
                eprintln!(
                    "backfill: {} redirect(s) stay in the decoded form: another redirect has their source",
                    paths.clashed
                );
            }
            eprintln!(
                "ok: store at {} opened + reconciled against the canonical schema",
                data_dir.display()
            );
            Ok(())
        }
    }
}
