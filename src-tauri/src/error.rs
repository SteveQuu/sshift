use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Read-only mode is active; disable read-only observation mode before modifying config files")]
    ReadOnlyMode,

    #[error("External file modification detected: {0}")]
    ExternalModification(String),

    #[error("Validation failed: {0}")]
    Validation(String),

    #[error("Key is still referenced by active profile endpoints: {0}")]
    KeyInUse(String),

    #[error("Passphrase is required to unlock this private key")]
    PassphraseRequired,

    #[error("Resource not found: {0}")]
    NotFound(String),

    #[error("Command execution failed ({cmd}): {detail}")]
    CommandFailed { cmd: String, detail: String },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorPayload {
    code: &'static str,
    message: String,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::ReadOnlyMode => "READ_ONLY_MODE",
            AppError::ExternalModification(_) => "EXTERNAL_MODIFICATION",
            AppError::Validation(_) => "VALIDATION_ERROR",
            AppError::KeyInUse(_) => "KEY_IN_USE",
            AppError::PassphraseRequired => "PASSPHRASE_REQUIRED",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::CommandFailed { .. } => "COMMAND_FAILED",
            AppError::Io(_) => "IO_ERROR",
            AppError::Json(_) => "JSON_ERROR",
            AppError::Other(_) => "INTERNAL_ERROR",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        ErrorPayload {
            code: self.code(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;
