//! [`InvalidInput`]: the one error shape for a typed-in value that breaks a
//! rule, shared by every input validator in core ([`crate::users`],
//! [`crate::redirects`]) so a caller maps all of them to its own error the same
//! way (the admin API turns one into a 400 naming the field).

/// An input that breaks a rule, naming the input it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidInput {
    /// The request field at fault, by its JSON key (`username`, `email`,
    /// `from_path`, …).
    pub field: &'static str,
    /// A message fit to show the person who typed the value.
    pub message: String,
}

impl InvalidInput {
    pub(crate) fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for InvalidInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for InvalidInput {}
