use serde::Serialize;
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(thiserror::Error, Debug)]
pub enum CoreError {
    #[error("cannot resolve host {host}")]
    Dns { host: String },
    #[error("connection refused by {host}:{port}")]
    Refused { host: String, port: u16 },
    #[error("connection to {host}:{port} timed out")]
    Timeout { host: String, port: u16 },
    #[error("{host}:{port} is unreachable: {reason}")]
    Unreachable {
        host: String,
        port: u16,
        reason: String,
    },
    #[error("host key of {host}:{port} changed")]
    HostKeyMismatch { host: String, port: u16 },
    #[error("host key of {host}:{port} is revoked")]
    HostKeyRevoked { host: String, port: u16 },
    #[error("host key rejected")]
    HostKeyRejected,
    #[error("the server only offers a SHA-1 RSA host key (ssh-rsa)")]
    HostKeyRsaSha1,
    #[error("authentication failed (tried: {})", tried.join(", "))]
    AuthFailed { tried: Vec<String> },
    #[error("cannot read key {path}: {reason}")]
    KeyUnreadable { path: String, reason: String },
    #[error("SSH agent unavailable: {reason}")]
    AgentUnavailable { reason: String },
    #[error("the server only accepts SHA-1 RSA signatures (ssh-rsa)")]
    RsaSha1Only,
    #[error("the server asked {count} keyboard-interactive questions at once")]
    TooManyPrompts { count: usize },
    #[error("secret store unavailable: {reason}")]
    SecretUnavailable { reason: String },
    #[error("port {port} is already in use")]
    PortInUse { port: u16 },
    #[error("permission denied for port {port}")]
    PermissionDenied { port: u16 },
    #[error("forward rejected by the server")]
    ForwardRejected,
    #[error("the server did not answer the port forward")]
    ForwardTimeout,
    #[error("invalid {field}: {reason}")]
    InvalidInput { field: String, reason: String },
    #[error("jump hosts form a cycle")]
    JumpCycle,
    #[error("jump host chain is too deep")]
    JumpTooDeep,
    #[error("unsupported file version {found}")]
    UnsupportedVersion { found: u32 },
    #[error("configuration is read-only")]
    ReadOnly,
    #[error("requires a newer version")]
    NeedsNewer,
    #[error("SFTP is not available on this server")]
    SftpUnavailable,
    // `path` goes to the UI params only, never to logs.
    #[error("SFTP permission denied")]
    SftpPermissionDenied { path: String },
    #[error("SFTP limit exceeded: {what}")]
    SftpLimit { what: String },
    #[error("{what} not found")]
    NotFound { what: String },
    /// The user cancelled a prompt; the session closes as `UserClosed`, never shown as an error.
    #[error("cancelled by the user")]
    Cancelled,
    #[error("SSH error: {0}")]
    Ssh(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

// Lets `CoreError` be the russh handler error, so host-key decisions surface unchanged.
impl From<russh::Error> for CoreError {
    fn from(e: russh::Error) -> Self {
        match e {
            // `ssh-rsa` is left out of our host key algorithms on purpose.
            russh::Error::NoCommonAlgo {
                kind: russh::AlgorithmKind::Key,
                ref theirs,
                ..
            } if !theirs.is_empty() && theirs.iter().all(|a| a == "ssh-rsa") => {
                Self::HostKeyRsaSha1
            }
            e => Self::Ssh(e.to_string()),
        }
    }
}

impl From<russh_sftp::client::error::Error> for CoreError {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        use russh_sftp::client::error::Error as E;
        use russh_sftp::protocol::StatusCode;
        match e {
            E::Status(s) if s.status_code == StatusCode::PermissionDenied => {
                Self::SftpPermissionDenied {
                    path: String::new(),
                }
            }
            E::Status(s) if s.status_code == StatusCode::NoSuchFile => Self::NotFound {
                what: String::new(),
            },
            E::Limited(what) => Self::SftpLimit { what },
            other => Self::Ssh(other.to_string()),
        }
    }
}

/// Error as seen by the UI: a stable code plus params, translated on the UI side.
#[derive(Serialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct ApiError {
    pub code: String,
    pub params: BTreeMap<String, String>,
}

impl CoreError {
    pub fn invalid(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidInput {
            field: field.into(),
            reason: reason.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Dns { .. } => "network.dns",
            Self::Refused { .. } => "network.refused",
            Self::Timeout { .. } => "network.timeout",
            Self::Unreachable { .. } => "network.unreachable",
            Self::HostKeyMismatch { .. } => "hostkey.mismatch",
            Self::HostKeyRevoked { .. } => "hostkey.revoked",
            Self::HostKeyRejected => "hostkey.rejected",
            Self::HostKeyRsaSha1 => "hostkey.rsa_sha1",
            Self::AuthFailed { .. } => "auth.all_failed",
            Self::KeyUnreadable { .. } => "auth.key_unreadable",
            Self::AgentUnavailable { .. } => "auth.agent_unavailable",
            Self::RsaSha1Only => "auth.rsa_sha1",
            Self::TooManyPrompts { .. } => "auth.too_many_prompts",
            Self::SecretUnavailable { .. } => "secret.unavailable",
            Self::PortInUse { .. } => "forward.port_in_use",
            Self::PermissionDenied { .. } => "forward.permission_denied",
            Self::ForwardRejected => "forward.rejected",
            Self::ForwardTimeout => "forward.timeout",
            Self::InvalidInput { .. } => "config.invalid",
            Self::JumpCycle => "config.jump_cycle",
            Self::JumpTooDeep => "config.jump_too_deep",
            Self::UnsupportedVersion { .. } => "config.unsupported_version",
            Self::ReadOnly => "config.read_only",
            Self::NeedsNewer => "config.needs_newer",
            Self::SftpUnavailable => "sftp.unavailable",
            Self::SftpPermissionDenied { .. } => "sftp.permission_denied",
            Self::SftpLimit { .. } => "sftp.limit",
            Self::NotFound { .. } => "not_found",
            Self::Cancelled => "cancelled",
            Self::Ssh(_) => "ssh.protocol",
            Self::Io(_) => "io",
        }
    }

    pub fn to_api(&self) -> ApiError {
        let params: Vec<(&str, String)> = match self {
            Self::Dns { host } => vec![("host", host.clone())],
            Self::Refused { host, port }
            | Self::Timeout { host, port }
            | Self::HostKeyMismatch { host, port }
            | Self::HostKeyRevoked { host, port } => {
                vec![("host", host.clone()), ("port", port.to_string())]
            }
            Self::Unreachable { host, port, reason } => vec![
                ("host", host.clone()),
                ("port", port.to_string()),
                ("reason", reason.clone()),
            ],
            Self::AuthFailed { tried } => vec![("tried", tried.join(","))],
            Self::KeyUnreadable { path, reason } => {
                vec![("path", path.clone()), ("reason", reason.clone())]
            }
            Self::AgentUnavailable { reason } | Self::SecretUnavailable { reason } => {
                vec![("reason", reason.clone())]
            }
            Self::PortInUse { port } | Self::PermissionDenied { port } => {
                vec![("port", port.to_string())]
            }
            Self::InvalidInput { field, reason } => {
                vec![("field", field.clone()), ("reason", reason.clone())]
            }
            Self::UnsupportedVersion { found } => vec![("found", found.to_string())],
            Self::TooManyPrompts { count } => vec![("count", count.to_string())],
            Self::SftpPermissionDenied { path } => vec![("path", path.clone())],
            Self::NotFound { what } | Self::SftpLimit { what } => vec![("what", what.clone())],
            Self::Ssh(reason) => vec![("reason", reason.clone())],
            Self::Io(e) => vec![("reason", e.to_string())],
            Self::HostKeyRejected
            | Self::HostKeyRsaSha1
            | Self::RsaSha1Only
            | Self::ForwardRejected
            | Self::ForwardTimeout
            | Self::JumpCycle
            | Self::JumpTooDeep
            | Self::ReadOnly
            | Self::NeedsNewer
            | Self::SftpUnavailable
            | Self::Cancelled => vec![],
        };
        ApiError {
            code: self.code().into(),
            params: params.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        }
    }
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        e.to_api()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_and_params() {
        assert_eq!(
            CoreError::HostKeyRevoked {
                host: "h".into(),
                port: 22
            }
            .code(),
            "hostkey.revoked"
        );
        assert_eq!(
            CoreError::AuthFailed {
                tried: vec!["publickey".into(), "password".into()]
            }
            .to_api(),
            ApiError {
                code: "auth.all_failed".into(),
                params: [("tried".into(), "publickey,password".into())].into()
            }
        );
        assert_eq!(CoreError::JumpCycle.code(), "config.jump_cycle");
    }

    #[test]
    fn sftp_codes() {
        let p = CoreError::SftpPermissionDenied { path: "/a".into() }.to_api();
        assert_eq!(p.code, "sftp.permission_denied");
        assert_eq!(p.params["path"], "/a");
        let l = CoreError::SftpLimit {
            what: "depth".into(),
        }
        .to_api();
        assert_eq!(
            (l.code.as_str(), l.params["what"].as_str()),
            ("sftp.limit", "depth")
        );
        assert_eq!(CoreError::SftpUnavailable.code(), "sftp.unavailable");
    }

    #[test]
    fn sftp_client_errors() {
        use russh_sftp::client::error::Error;
        use russh_sftp::protocol::{Status, StatusCode};
        let status = |status_code| {
            CoreError::from(Error::Status(Status {
                id: 1,
                status_code,
                error_message: String::new(),
                language_tag: String::new(),
            }))
        };
        assert!(matches!(
            status(StatusCode::PermissionDenied),
            CoreError::SftpPermissionDenied { .. }
        ));
        assert!(matches!(
            status(StatusCode::NoSuchFile),
            CoreError::NotFound { .. }
        ));
        assert!(matches!(status(StatusCode::Failure), CoreError::Ssh(_)));
        assert!(matches!(
            CoreError::from(Error::Limited("handles".into())),
            CoreError::SftpLimit { what } if what == "handles"
        ));
    }
}
