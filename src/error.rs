//! One kind of error: a sentence a person can act on.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);
pub type Result<T> = std::result::Result<T, Error>;

pub fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error(text.into()))
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(match e.kind() {
            std::io::ErrorKind::StorageFull => "The disk is full.".into(),
            std::io::ErrorKind::PermissionDenied => {
                "macOS did not allow access to this folder.".into()
            }
            _ => e.to_string(),
        })
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error(format!("Not readable: {e}"))
    }
}
impl From<Box<rustic_core::RusticError>> for Error {
    fn from(e: Box<rustic_core::RusticError>) -> Self {
        if e.is_incorrect_password() {
            return Error("This recovery key does not open the vault.".into());
        }
        // The first line says what happened, the rest is for the engine's authors.
        let text = e.display_log();
        Error(
            text.lines()
                .next()
                .unwrap_or("The vault reported an error")
                .trim()
                .into(),
        )
    }
}
