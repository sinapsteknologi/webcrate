pub mod catalog;
pub mod config;
pub mod daemon;
pub mod doctor;
pub mod downloader;
pub mod error;
pub mod hosts;
pub mod layout;
pub mod process;
pub mod scanner;
pub mod services;
pub mod shims;
pub mod sites;
pub mod templates;
pub mod tls;

pub use config::{
    InstallDefaultsConfig, ReleaseChannel, ShimsConfig, SiteConfig, SitePreset, TlsConfig,
    ValkeyConfig, WebCrateConfig,
};
pub use error::{Result, WebCrateError};
pub use layout::{canonicalize_clean, strip_verbatim_prefix, to_slash_path, WorkspaceLayout};
pub use scanner::{InstalledBinary, ToolKind};
pub use services::{ServiceKind, ServiceState, ServiceStatus};
pub use sites::{AddSiteParams, SiteManager};
pub use templates::RenderReport;
