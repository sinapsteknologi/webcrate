use serde::{Deserialize, Serialize};

use crate::services::{ServiceKind, ServiceStatus};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStateFile {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub root: String,
    pub started_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonRequestEnvelope {
    pub token: String,
    pub request: DaemonRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    Status,
    Start {
        #[serde(default)]
        services: Vec<ServiceKind>,
    },
    Stop {
        #[serde(default)]
        services: Vec<ServiceKind>,
    },
    Restart {
        #[serde(default)]
        services: Vec<ServiceKind>,
    },
    Reload {
        service: ServiceKind,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonResponse {
    Ok {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<DaemonStatus>,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub pid: u32,
    pub root: String,
    pub started_at: String,
    pub services: Vec<ServiceStatus>,
}
