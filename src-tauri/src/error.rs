use serde::{Serialize, Serializer, ser::SerializeStruct};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("You are signed out. Sign in with Google again.")]
    SignedOut,
    #[error("Sign-in was cancelled.")]
    Cancelled,
    #[error("Ada could not reach Google.")]
    Offline,
    /// Only for background work, which stops at Google's limit where everything else waits.
    #[error("Google limits how much Ada can fetch per minute.")]
    Busy,
    /// Something the person can read and act on.
    #[error("{0}")]
    Google(String),
    /// Google answered with this status. Kept apart so callers can treat 404 as "gone".
    #[error("Google answered with an error ({0}).")]
    Status(u16),
    /// Something about Claude or Ollama.
    #[error("{0}")]
    Ai(String),
    /// Something about fetching or installing a new version of Ada.
    #[error("{0}")]
    Update(String),
    #[error("Something went wrong on this computer: {0}")]
    Internal(String),
}

impl Error {
    fn kind(&self) -> &'static str {
        match self {
            Error::SignedOut => "signed-out",
            Error::Cancelled => "cancelled",
            Error::Offline => "offline",
            Error::Google(_) | Error::Status(_) | Error::Busy => "google",
            Error::Ai(_) => "ai",
            Error::Update(_) => "update",
            Error::Internal(_) => "internal",
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut out = s.serialize_struct("Error", 2)?;
        out.serialize_field("kind", self.kind())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Internal(e.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Internal(e.to_string())
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        if e.is_decode() {
            Error::Google("Google sent an answer Ada could not read.".into())
        } else {
            Error::Offline
        }
    }
}
