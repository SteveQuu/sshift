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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn serializes_all_ipc_error_codes_and_messages() {
        let io_err: AppError =
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied").into();
        let json_err: AppError = serde_json::from_str::<Value>("{bad").unwrap_err().into();

        let cases: Vec<(AppError, &str, &str)> = vec![
            (AppError::ReadOnlyMode, "READ_ONLY_MODE", "Read-only mode"),
            (
                AppError::ExternalModification("~/.ssh/config".to_string()),
                "EXTERNAL_MODIFICATION",
                "~/.ssh/config",
            ),
            (
                AppError::Validation("invalid port".to_string()),
                "VALIDATION_ERROR",
                "invalid port",
            ),
            (
                AppError::KeyInUse("Work (github.com)".to_string()),
                "KEY_IN_USE",
                "Work (github.com)",
            ),
            (
                AppError::PassphraseRequired,
                "PASSPHRASE_REQUIRED",
                "Passphrase is required",
            ),
            (
                AppError::NotFound("~/.ssh/missing".to_string()),
                "NOT_FOUND",
                "~/.ssh/missing",
            ),
            (
                AppError::CommandFailed {
                    cmd: "git".to_string(),
                    detail: "exit 128".to_string(),
                },
                "COMMAND_FAILED",
                "exit 128",
            ),
            (io_err, "IO_ERROR", "denied"),
            (json_err, "JSON_ERROR", "JSON error"),
            (
                AppError::Other("unexpected failure".to_string()),
                "INTERNAL_ERROR",
                "unexpected failure",
            ),
        ];

        for (err, expected_code, expected_substr) in cases {
            assert_eq!(err.code(), expected_code);
            let val = serde_json::to_value(&err).expect("AppError must serialize to JSON");
            let obj = val.as_object().expect("serialized AppError must be JSON object");
            assert_eq!(obj.len(), 2);
            assert_eq!(
                obj.get("code").and_then(Value::as_str),
                Some(expected_code)
            );
            let msg = obj
                .get("message")
                .and_then(Value::as_str)
                .expect("message field must be a string");
            assert!(
                msg.contains(expected_substr),
                "expected '{msg}' to contain '{expected_substr}'"
            );
        }
    }
}
