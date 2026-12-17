//! What made a submission suspicious (`docs/design/forms.md`, 2.3), and the verdict that
//! follows.

use super::Verdict;

/// One thing intake noticed about a submission, stored in `FormSubmission.signals`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// The honeypot was filled in.
    Honeypot,
    /// No time-to-submit ticket: JavaScript was off, or a bot posted. Recorded, and on its
    /// own nothing more (D6).
    NoTicket,
    /// The form was sent sooner after the page loaded than its `min_seconds`.
    TicketEarly,
    /// The ticket is more than 24 hours old.
    TicketExpired,
    /// The ticket is not one this server made for this form.
    TicketInvalid,
}

impl Signal {
    /// The verdict this signal alone gives.
    fn verdict(self) -> Verdict {
        match self {
            Signal::Honeypot => Verdict::Spam,
            Signal::NoTicket => Verdict::Ok,
            Signal::TicketEarly | Signal::TicketExpired | Signal::TicketInvalid => Verdict::Suspect,
        }
    }
}

/// The verdict on a submission with these signals: the worst any of them gives.
pub fn verdict_of(signals: &[Signal]) -> Verdict {
    let verdicts = || signals.iter().map(|s| s.verdict());
    if verdicts().any(|v| v == Verdict::Spam) {
        Verdict::Spam
    } else if verdicts().any(|v| v == Verdict::Suspect) {
        Verdict::Suspect
    } else {
        Verdict::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_signal_decides() {
        use Signal::*;
        for (signals, verdict) in [
            (&[][..], Verdict::Ok),
            (&[NoTicket], Verdict::Ok),
            (&[TicketEarly], Verdict::Suspect),
            (&[TicketExpired], Verdict::Suspect),
            (&[TicketInvalid], Verdict::Suspect),
            (&[Honeypot], Verdict::Spam),
            (&[NoTicket, Honeypot], Verdict::Spam),
            (&[TicketEarly, Honeypot], Verdict::Spam),
        ] {
            assert_eq!(verdict_of(signals), verdict, "{signals:?}");
        }
    }

    #[test]
    fn signals_are_stored_by_name() {
        assert_eq!(
            serde_json::to_value([Signal::NoTicket, Signal::TicketEarly]).unwrap(),
            serde_json::json!(["no_ticket", "ticket_early"])
        );
    }
}
