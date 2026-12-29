use thiserror::Error;

pub type Result<T> = std::result::Result<T, OpsError>;

#[derive(Debug, Error)]
pub enum OpsError {
    #[error("could not run `{program}`: {source}")]
    Spawn { program: String, source: std::io::Error },
    #[error("`{program}` failed: {stderr}")]
    Failed { program: String, stderr: String },
    #[error("`{program}` timed out")]
    TimedOut { program: String },
    #[error("unexpected output from `{program}`: {message}")]
    Parse { program: String, message: String },
    #[error("{service} {reason}")]
    Unhealthy {
        service: String,
        reason: String,
        /// "(exit 1): refused", what its last check printed. It can hold a password, so it is not in
        /// the reason, which also goes out as a notification.
        said: Option<String>,
    },
    /// The engine gave no verdict on the container, which may be fine.
    #[error("{service} {reason}")]
    Unseen { service: String, reason: String },
    #[error("invalid {what}: {value}")]
    Invalid { what: &'static str, value: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
