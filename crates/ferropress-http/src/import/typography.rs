//! After a run: a site that now holds WordPress content shows its quotes and dashes curled,
//! as WordPress showed them, unless the owner has already chosen
//! (`ferropress_core::typography`; `docs/import.md`, *Curly quotes*).

use ferropress_core::typography::{Defaulted, curl_for_wordpress_import, is_stored};
use ferropress_import::report::{Level, Subject};

use super::Run;
use crate::admin::AdminError;

/// The message of `typography_curled`.
const CURLED: &str = "quotes, apostrophes and dashes are shown curled, as WordPress showed \
     them (Settings › Formatting › Typography turns it off; what was imported stays as typed)";

/// Turn curling on when the typography setting was never stored. A dry run writes
/// nothing, and reports what a real run would do.
pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let store = run.state.store.as_ref();
    let curled = if run.opts.dry_run {
        !is_stored(store).await?
    } else {
        curl_for_wordpress_import(store).await? == Defaulted::TurnedOn
    };
    if curled {
        let msg = if run.opts.dry_run {
            format!("would be turned on: {CURLED}")
        } else {
            CURLED.to_owned()
        };
        run.push(Level::Note, "typography_curled", &Subject::site(), msg);
    }
    Ok(())
}
