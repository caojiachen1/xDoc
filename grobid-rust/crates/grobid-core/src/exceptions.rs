//! `org.grobid.core.exceptions.*` — the error taxonomy the parsers raise.
//!
//! Java uses checked exceptions plus a status enum; the port keeps the same
//! names and statuses so a failure can be reported identically, but folds them
//! into one `Error` type because Rust has no checked exceptions.

use std::fmt;

/// `GrobidExceptionStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    General,
    ParsingError,
    TaggingError,
    Timeout,
    NoParser,
    InvalidArguments,
    InternalError,
    ResourceNotFound,
    TooManyRequests,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::General => "GENERAL",
            Status::ParsingError => "PARSING_ERROR",
            Status::TaggingError => "TAGGING_ERROR",
            Status::Timeout => "TIMEOUT",
            Status::NoParser => "NO_PARSER",
            Status::InvalidArguments => "INVALID_ARGUMENTS",
            Status::InternalError => "INTERNAL_ERROR",
            Status::ResourceNotFound => "RESOURCE_NOT_FOUND",
            Status::TooManyRequests => "TOO_MANY_REQUESTS",
        }
    }
}

/// `GrobidException` / `GrobidResourceException` in one place.
#[derive(Debug, Clone)]
pub struct Error {
    pub message: String,
    pub status: Status,
}

impl Error {
    pub fn new(message: impl Into<String>, status: Status) -> Self {
        Self {
            message: message.into(),
            status,
        }
    }

    /// `GrobidException(String)` defaults to `GENERAL`.
    pub fn general(message: impl Into<String>) -> Self {
        Self::new(message, Status::General)
    }

    pub fn parsing(message: impl Into<String>) -> Self {
        Self::new(message, Status::ParsingError)
    }

    pub fn tagging(message: impl Into<String>) -> Self {
        Self::new(message, Status::TaggingError)
    }

    pub fn resource(message: impl Into<String>) -> Self {
        Self::new(message, Status::ResourceNotFound)
    }

    /// The message Java prints in the response payload: `message` only, the
    /// status travels separately.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.status.as_str())
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Error::general(message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Error::general(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_carries_status() {
        let error = Error::parsing("Cannot parse file");
        assert_eq!(error.to_string(), "Cannot parse file (PARSING_ERROR)");
        assert_eq!(error.message(), "Cannot parse file");
    }

    #[test]
    fn string_conversion_defaults_to_general() {
        let error: Error = "boom".into();
        assert_eq!(error.status, Status::General);
    }
}
