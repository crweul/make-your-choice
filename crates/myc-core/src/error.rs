use std::fmt;

/// Errors from the core crate. Messages are for logs; the UI shows its own translated text.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network request failed: {0}")]
    Http(String),
    #[error("file access failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("couldn't read {what}: {detail}")]
    Parse { what: &'static str, detail: String },
}

impl Error {
    pub fn parse(what: &'static str, detail: impl fmt::Display) -> Self {
        Self::Parse { what, detail: detail.to_string() }
    }
}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        Self::Http(e.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
