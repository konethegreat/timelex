// Written by Kone Tshivhinda & Claude
//! Errors the store reports, before the HTTP layer turns them into problem details.

use std::fmt;

/// Why a store operation failed.
#[derive(Debug)]
pub enum StoreError {
    /// The caller's input breaks a rule; the message is safe to show.
    Invalid(&'static str),
    /// A unique key already exists within the caller's firm.
    Conflict(&'static str),
    /// No such object in the caller's firm. Objects of other firms look exactly the same.
    NotFound,
    /// The database failed. The detail is for the operator's log, never for the response.
    Internal(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "{message}"),
            Self::Conflict(message) => write!(f, "{message}"),
            Self::NotFound => write!(f, "not found"),
            Self::Internal(message) => write!(f, "internal error: {message}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<sqlx::Error> for StoreError {
    fn from(error: sqlx::Error) -> Self {
        if let sqlx::Error::Database(ref db_err) = error {
            if db_err.code().as_deref() == Some("23505") {
                return Self::Conflict("record already exists for this firm");
            }
        }
        Self::Internal(error.to_string())
    }
}
