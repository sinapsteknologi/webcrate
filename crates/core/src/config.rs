use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{Result, WebCrateError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebCrateConfig {
    pub schema_version: u32,
    pub defaults: InstallDefaultsConfig,
    pub active: ActiveVersions,
    pub services: ServicesConfig,
    pub daemon: DaemonConfig,
    pub shims: ShimsConfig,
    pub tls: TlsConfig,
    #[serde(default)]
    pub sites: Vec<SiteConfig>,
}

impl Default for WebCrateConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            defaults: InstallDefaultsConfig::default(),
            active: ActiveVersions::default(),
            services: ServicesConfig::default(),
            daemon: DaemonConfig::default(),
            shims: ShimsConfig::default(),
            tls: TlsConfig::default(),
            sites: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    /// Prefer the latest Long Term Support / Stable / mature release branch.
    #[default]
    Lts,
    /// Prefer the newest available stable/mainline release branch.
    Latest,
}

impl ReleaseChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReleaseChannel::Lts => "lts",
            ReleaseChannel::Latest => "latest",
        }
    }
}

impl fmt::Display for ReleaseChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReleaseChannel {
    type Err = WebCrateError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "lts" | "stable" => Ok(ReleaseChannel::Lts),
            "latest" | "current" | "mainline" => Ok(ReleaseChannel::Latest),
            other => Err(WebCrateError::ConfigValidation(format!(
                "unknown release channel '{other}'; expected 'lts' or 'latest'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallDefaultsConfig {
    /// Default channel used by `webcrate install` when no version is specified.
    pub channel: ReleaseChannel,
    pub nginx: Option<String>,
    pub php: Option<String>,
    pub mariadb: Option<String>,
    pub mailpit: Option<String>,
    pub valkey: Option<String>,
    pub node: Option<String>,
    pub composer: Option<String>,
}

impl InstallDefaultsConfig {
    pub fn get(&self, key: &str) -> Option<&str> {
        let raw = match key {
            "nginx" => self.nginx.as_deref(),
            "php" => self.php.as_deref(),
            "mariadb" => self.mariadb.as_deref(),
            "mailpit" => self.mailpit.as_deref(),
            "valkey" => self.valkey.as_deref(),
            "node" => self.node.as_deref(),
            "composer" => self.composer.as_deref(),
            _ => None,
        };
        raw.map(str::trim).filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActiveVersions {
    pub nginx: Option<String>,
    pub php: Option<String>,
    pub mariadb: Option<String>,
    pub mailpit: Option<String>,
    pub valkey: Option<String>,
    pub node: Option<String>,
    pub composer: Option<String>,
}

impl ActiveVersions {
    pub fn get(&self, key: &str) -> Option<&str> {
        match key {
            "nginx" => self.nginx.as_deref(),
            "php" => self.php.as_deref(),
            "mariadb" => self.mariadb.as_deref(),
            "mailpit" => self.mailpit.as_deref(),
            "valkey" => self.valkey.as_deref(),
            "node" => self.node.as_deref(),
            "composer" => self.composer.as_deref(),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, value: Option<String>) {
        match key {
            "nginx" => self.nginx = value,
            "php" => self.php = value,
            "mariadb" => self.mariadb = value,
            "mailpit" => self.mailpit = value,
            "valkey" => self.valkey = value,
            "node" => self.node = value,
            "composer" => self.composer = value,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServicesConfig {
    pub nginx: NginxConfig,
    pub php: PhpConfig,
    pub mariadb: MariaDbConfig,
    pub mailpit: MailpitConfig,
    pub valkey: ValkeyConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NginxConfig {
    pub enabled: bool,
    pub http_port: u16,
    pub https_port: u16,
    pub worker_processes: u32,
    pub worker_connections: u32,
}

impl Default for NginxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            http_port: 80,
            https_port: 443,
            worker_processes: 1,
            worker_connections: 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhpConfig {
    pub enabled: bool,
    pub fastcgi_host: String,
    pub fastcgi_base_port: u16,
    pub pool_size: usize,
    pub max_requests: u32,
    pub memory_limit: String,
    pub upload_max_filesize: String,
    pub post_max_size: String,
    pub max_execution_time: u32,
    pub timezone: String,
    pub extensions: Vec<String>,
}

impl Default for PhpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            fastcgi_host: "127.0.0.1".to_string(),
            fastcgi_base_port: 9000,
            pool_size: 4,
            max_requests: 500,
            memory_limit: "512M".to_string(),
            upload_max_filesize: "128M".to_string(),
            post_max_size: "128M".to_string(),
            max_execution_time: 120,
            timezone: "UTC".to_string(),
            extensions: vec![
                "curl",
                "exif",
                "fileinfo",
                "gd",
                "intl",
                "mbstring",
                "mysqli",
                "openssl",
                "pdo_mysql",
                "pdo_sqlite",
                "sodium",
                "sqlite3",
                "zip",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MariaDbConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub root_password: String,
    pub innodb_buffer_pool_size: String,
}

impl Default for MariaDbConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".to_string(),
            port: 3306,
            root_password: String::new(),
            innodb_buffer_pool_size: "256M".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MailpitConfig {
    pub enabled: bool,
    pub host: String,
    pub smtp_port: u16,
    pub ui_port: u16,
}

impl Default for MailpitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".to_string(),
            smtp_port: 1025,
            ui_port: 8025,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ValkeyConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub maxmemory: String,
    pub appendonly: bool,
}

impl Default for ValkeyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 6379,
            maxmemory: "256mb".to_string(),
            appendonly: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShimsConfig {
    /// Tools to skip generating shims for when an existing binary is already on system PATH.
    pub respect_existing: Vec<String>,
    /// Route Composer/npm/pnpm caches into data/cache/ for tools managed by WebCrate shims.
    pub portable_caches: bool,
}

impl Default for ShimsConfig {
    fn default() -> Self {
        Self {
            respect_existing: vec!["composer", "npm", "npx", "pnpm"]
                .into_iter()
                .map(String::from)
                .collect(),
            portable_caches: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TlsConfig {
    pub enabled: bool,
    pub auto_https_redirect: bool,
    pub ca_common_name: String,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_https_redirect: false,
            ca_common_name: "WebCrate Local Development CA".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    /// 0 means bind an ephemeral loopback port automatically.
    pub control_port: u16,
    pub health_interval_ms: u64,
    pub shutdown_timeout_secs: u64,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            control_port: 0,
            health_interval_ms: 2000,
            shutdown_timeout_secs: 15,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SitePreset {
    Laravel,
    WordPress,
    Proxy,
}

impl SitePreset {
    pub fn as_str(&self) -> &'static str {
        match self {
            SitePreset::Laravel => "laravel",
            SitePreset::WordPress => "wordpress",
            SitePreset::Proxy => "proxy",
        }
    }
}

impl fmt::Display for SitePreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SitePreset {
    type Err = WebCrateError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "laravel" => Ok(SitePreset::Laravel),
            "wordpress" | "wp" => Ok(SitePreset::WordPress),
            "proxy" | "reverse-proxy" => Ok(SitePreset::Proxy),
            other => Err(WebCrateError::InvalidSite(format!(
                "unknown preset '{other}'; expected one of: laravel, wordpress, proxy"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteConfig {
    pub name: String,
    pub domain: String,
    pub preset: SitePreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub php_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<bool>,
}

impl WebCrateConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)?;
        let cfg: WebCrateConfig = toml::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)?;
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("webcrate.toml"),
            std::process::id()
        );
        let tmp_path = path.with_file_name(tmp_name);
        fs::write(&tmp_path, encoded)?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            // On Windows, rename may fail if target exists in some filesystems/handles; replace explicitly.
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(&tmp_path, path)?;
            } else {
                let _ = fs::remove_file(&tmp_path);
                return Err(err.into());
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.services.php.pool_size == 0 {
            return Err(WebCrateError::ConfigValidation(
                "services.php.pool_size must be at least 1".to_string(),
            ));
        }
        let max_port = self
            .services
            .php
            .fastcgi_base_port
            .checked_add((self.services.php.pool_size.saturating_sub(1)) as u16);
        if max_port.is_none() {
            return Err(WebCrateError::ConfigValidation(
                "services.php.fastcgi_base_port + pool_size overflows u16".to_string(),
            ));
        }
        Ok(())
    }
}
