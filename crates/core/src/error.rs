use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WebCrateError {
    #[error("WebCrate workspace not found (no webcrate.toml found). Run `webcrate init` first.")]
    RootNotFound,

    #[error("WebCrate workspace is already initialized at {0}. Use --force to reinitialize.")]
    AlreadyInitialized(PathBuf),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Failed to parse TOML configuration: {0}")]
    TomlParse(#[from] toml::de::Error),

    #[error("Failed to serialize TOML configuration: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("No installed binary found for tool '{tool}' matching '{query}'")]
    ToolNotFound { tool: String, query: String },

    #[error("Ambiguous version query '{query}' for tool '{tool}'. Matches: {matches}")]
    AmbiguousVersion {
        tool: String,
        query: String,
        matches: String,
    },

    #[error("Required binary missing for '{tool}': {detail}")]
    BinaryMissing { tool: String, detail: String },

    #[error("Invalid site configuration: {0}")]
    InvalidSite(String),

    #[error("Site not found: {0}")]
    SiteNotFound(String),

    #[error("Site already exists: {0}")]
    SiteAlreadyExists(String),

    #[error("Process error: {0}")]
    Process(String),

    #[error("Windows API error in {context} (code {code})")]
    WindowsApi { context: String, code: u32 },

    #[error("Service '{service}' error: {message}")]
    Service { service: String, message: String },

    #[error("WebCrate daemon is not running")]
    DaemonNotRunning,

    #[error("Daemon protocol error: {0}")]
    DaemonProtocol(String),

    #[error("Configuration validation error: {0}")]
    ConfigValidation(String),

    #[error("TLS error: {0}")]
    Tls(String),

    #[error("Administrator elevation required for {action}. {hint}")]
    ElevationRequired { action: String, hint: String },

    #[error("Download/extract error: {0}")]
    Download(String),
}

pub type Result<T> = std::result::Result<T, WebCrateError>;
