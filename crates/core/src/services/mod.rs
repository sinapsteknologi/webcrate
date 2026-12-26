pub mod mailpit;
pub mod mariadb;
pub mod nginx;
pub mod php_cgi;
pub mod valkey;

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceKind {
    Nginx,
    PhpCgi,
    MariaDb,
    Mailpit,
    Valkey,
}

impl ServiceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ServiceKind::Nginx => "nginx",
            ServiceKind::PhpCgi => "php-cgi",
            ServiceKind::MariaDb => "mariadb",
            ServiceKind::Mailpit => "mailpit",
            ServiceKind::Valkey => "valkey",
        }
    }

    /// Startup order ensures backend services are ready before Nginx begins routing traffic.
    pub fn all_startup_order() -> &'static [ServiceKind] {
        &[
            ServiceKind::MariaDb,
            ServiceKind::Valkey,
            ServiceKind::PhpCgi,
            ServiceKind::Mailpit,
            ServiceKind::Nginx,
        ]
    }

    /// Shutdown order stops frontend traffic first and MariaDB last for safe InnoDB flushing.
    pub fn all_shutdown_order() -> &'static [ServiceKind] {
        &[
            ServiceKind::Nginx,
            ServiceKind::PhpCgi,
            ServiceKind::Mailpit,
            ServiceKind::Valkey,
            ServiceKind::MariaDb,
        ]
    }

    pub fn log_path(&self, layout: &WorkspaceLayout) -> PathBuf {
        match self {
            ServiceKind::Nginx => layout.logs_dir().join("nginx-error.log"),
            ServiceKind::PhpCgi => layout.logs_dir().join("php-cgi.log"),
            ServiceKind::MariaDb => layout.logs_dir().join("mariadb-console.log"),
            ServiceKind::Mailpit => layout.logs_dir().join("mailpit.log"),
            ServiceKind::Valkey => layout.logs_dir().join("valkey.log"),
        }
    }
}

impl fmt::Display for ServiceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ServiceKind {
    type Err = WebCrateError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "nginx" => Ok(ServiceKind::Nginx),
            "php" | "php-cgi" | "phpcgi" => Ok(ServiceKind::PhpCgi),
            "mariadb" | "mysql" => Ok(ServiceKind::MariaDb),
            "mailpit" | "mail" => Ok(ServiceKind::Mailpit),
            "valkey" | "garnet" | "redis" => Ok(ServiceKind::Valkey),
            other => Err(WebCrateError::Service {
                service: other.to_string(),
                message:
                    "unknown service; expected one of: nginx, php-cgi, mariadb, mailpit, valkey"
                        .to_string(),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    Stopped,
    Starting,
    Running,
    Degraded,
    Failed,
}

impl fmt::Display for ServiceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            ServiceState::Stopped => "stopped",
            ServiceState::Starting => "starting",
            ServiceState::Running => "running",
            ServiceState::Degraded => "degraded",
            ServiceState::Failed => "failed",
        };
        f.write_str(label)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub service: ServiceKind,
    pub state: ServiceState,
    pub active_version: Option<String>,
    pub pids: Vec<u32>,
    pub ports: Vec<u16>,
    pub workers_ready: usize,
    pub workers_desired: usize,
    pub restart_count: u64,
    pub last_error: Option<String>,
}

impl ServiceStatus {
    pub fn stopped(service: ServiceKind) -> Self {
        Self {
            service,
            state: ServiceState::Stopped,
            active_version: None,
            pids: Vec::new(),
            ports: Vec::new(),
            workers_ready: 0,
            workers_desired: 0,
            restart_count: 0,
            last_error: None,
        }
    }
}
