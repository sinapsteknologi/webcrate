use std::fs;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

use crate::config::WebCrateConfig;
use crate::daemon::protocol::{
    DaemonRequest, DaemonRequestEnvelope, DaemonResponse, DaemonStateFile, DaemonStatus,
};
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;
use crate::services::mailpit::MailpitService;
use crate::services::mariadb::MariaDbService;
use crate::services::nginx::NginxService;
use crate::services::php_cgi::PhpCgiService;
use crate::services::valkey::ValkeyService;
use crate::services::{ServiceKind, ServiceStatus};
use crate::templates;

pub struct Supervisor {
    layout: WorkspaceLayout,
    config: WebCrateConfig,
    started_at: String,
    nginx: NginxService,
    php_cgi: PhpCgiService,
    mariadb: MariaDbService,
    mailpit: MailpitService,
    valkey: ValkeyService,
}

impl Supervisor {
    pub fn new(layout: WorkspaceLayout, config: WebCrateConfig) -> Self {
        Self {
            layout,
            config,
            started_at: Utc::now().to_rfc3339(),
            nginx: NginxService::default(),
            php_cgi: PhpCgiService::default(),
            mariadb: MariaDbService::default(),
            mailpit: MailpitService::default(),
            valkey: ValkeyService::default(),
        }
    }

    pub fn reload_config(&mut self) -> Result<()> {
        self.config = self.layout.load_config()?;
        Ok(())
    }

    pub fn status(&self) -> DaemonStatus {
        DaemonStatus {
            pid: std::process::id(),
            root: self.layout.root().to_string_lossy().to_string(),
            started_at: self.started_at.clone(),
            services: self.all_statuses(),
        }
    }

    fn all_statuses(&self) -> Vec<ServiceStatus> {
        vec![
            self.mariadb.status(),
            self.valkey.status(),
            self.php_cgi.status(),
            self.mailpit.status(),
            self.nginx.status(),
        ]
    }

    fn is_enabled(&self, kind: ServiceKind) -> bool {
        match kind {
            ServiceKind::Nginx => self.config.services.nginx.enabled,
            ServiceKind::PhpCgi => self.config.services.php.enabled,
            ServiceKind::MariaDb => self.config.services.mariadb.enabled,
            ServiceKind::Mailpit => self.config.services.mailpit.enabled,
            ServiceKind::Valkey => self.config.services.valkey.enabled,
        }
    }

    pub async fn start_services(&mut self, requested: Vec<ServiceKind>) -> Result<String> {
        self.reload_config()?;
        templates::render_all(&self.layout, &self.config)?;

        let targets: Vec<ServiceKind> = if requested.is_empty() {
            ServiceKind::all_startup_order()
                .iter()
                .copied()
                .filter(|k| self.is_enabled(*k))
                .collect()
        } else {
            ServiceKind::all_startup_order()
                .iter()
                .copied()
                .filter(|k| requested.contains(k))
                .collect()
        };

        let mut errors = Vec::new();
        let mut started = Vec::new();

        for kind in targets {
            let res = match kind {
                ServiceKind::MariaDb => self.mariadb.start(&self.layout, &self.config).await,
                ServiceKind::Valkey => self.valkey.start(&self.layout, &self.config).await,
                ServiceKind::PhpCgi => self.php_cgi.start(&self.layout, &self.config).await,
                ServiceKind::Mailpit => self.mailpit.start(&self.layout, &self.config).await,
                ServiceKind::Nginx => self.nginx.start(&self.layout, &self.config).await,
            };
            match res {
                Ok(()) => started.push(kind.as_str()),
                Err(e) => errors.push(format!("{}: {e}", kind.as_str())),
            }
        }

        if !errors.is_empty() {
            return Err(WebCrateError::Service {
                service: "daemon".to_string(),
                message: format!(
                    "started [{}]; failed: {}",
                    started.join(", "),
                    errors.join(" | ")
                ),
            });
        }

        Ok(format!("started: {}", started.join(", ")))
    }

    pub async fn stop_services(&mut self, requested: Vec<ServiceKind>) -> Result<String> {
        let targets: Vec<ServiceKind> = if requested.is_empty() {
            ServiceKind::all_shutdown_order().to_vec()
        } else {
            ServiceKind::all_shutdown_order()
                .iter()
                .copied()
                .filter(|k| requested.contains(k))
                .collect()
        };

        let mut stopped = Vec::new();
        for kind in targets {
            match kind {
                ServiceKind::Nginx => {
                    let _ = self.nginx.stop(&self.layout).await;
                }
                ServiceKind::PhpCgi => {
                    let _ = self.php_cgi.stop();
                }
                ServiceKind::Mailpit => {
                    let _ = self.mailpit.stop();
                }
                ServiceKind::Valkey => {
                    let _ = self.valkey.stop(&self.config).await;
                }
                ServiceKind::MariaDb => {
                    let _ = self.mariadb.stop(&self.config).await;
                }
            }
            stopped.push(kind.as_str());
        }

        Ok(format!("stopped: {}", stopped.join(", ")))
    }

    pub fn reload_service(&mut self, service: ServiceKind) -> Result<String> {
        self.reload_config()?;
        templates::render_all(&self.layout, &self.config)?;
        match service {
            ServiceKind::Nginx => {
                self.nginx.reload(&self.layout, &self.config)?;
                Ok("reloaded nginx".to_string())
            }
            other => Err(WebCrateError::Service {
                service: other.as_str().to_string(),
                message: "live reload is only supported for nginx; use restart instead".to_string(),
            }),
        }
    }

    pub fn tick_supervise(&mut self) {
        self.php_cgi.tick_supervise(&self.layout, &self.config);
        self.nginx.tick_supervise();
        self.mariadb.tick_supervise();
        self.mailpit.tick_supervise();
        self.valkey.tick_supervise();
    }
}

pub async fn run_daemon(layout: WorkspaceLayout) -> Result<()> {
    layout.ensure_directories()?;
    let config = layout.load_config()?;

    let listener = TcpListener::bind(("127.0.0.1", config.daemon.control_port)).await?;
    let port = listener.local_addr()?.port();
    let token = Uuid::new_v4().to_string();
    let state_file_path = layout.daemon_state_file();

    let supervisor = Arc::new(Mutex::new(Supervisor::new(layout.clone(), config)));
    let started_at = supervisor.lock().await.started_at.clone();

    let state = DaemonStateFile {
        pid: std::process::id(),
        port,
        token: token.clone(),
        root: layout.root().to_string_lossy().to_string(),
        started_at,
    };
    fs::write(&state_file_path, serde_json::to_string_pretty(&state)?)?;

    tracing::info!(port, pid = state.pid, "WebCrate daemon listening");

    let shutdown = Arc::new(Notify::new());
    let mut supervise_tick = tokio::time::interval(Duration::from_millis(500));

    loop {
        tokio::select! {
            accept_res = listener.accept() => {
                if let Ok((stream, _)) = accept_res {
                    let sup = Arc::clone(&supervisor);
                    let tok = token.clone();
                    let sd = Arc::clone(&shutdown);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, sup, tok, sd).await;
                    });
                }
            }
            _ = supervise_tick.tick() => {
                supervisor.lock().await.tick_supervise();
            }
            _ = shutdown.notified() => {
                break;
            }
            _ = tokio::signal::ctrl_c() => {
                break;
            }
        }
    }

    tracing::info!("WebCrate daemon shutting down managed services");
    let _ = supervisor.lock().await.stop_services(Vec::new()).await;
    let _ = fs::remove_file(&state_file_path);
    Ok(())
}

async fn handle_connection(
    stream: TcpStream,
    supervisor: Arc<Mutex<Supervisor>>,
    expected_token: String,
    shutdown: Arc<Notify>,
) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    let Some(line) = lines.next_line().await? else {
        return Ok(());
    };

    let response = match serde_json::from_str::<DaemonRequestEnvelope>(&line) {
        Err(err) => DaemonResponse::Error {
            message: format!("invalid request payload: {err}"),
        },
        Ok(env) if env.token != expected_token => DaemonResponse::Error {
            message: "unauthorized daemon token".to_string(),
        },
        Ok(env) => match env.request {
            DaemonRequest::Ping => DaemonResponse::Ok {
                message: Some("pong".to_string()),
                data: None,
            },
            DaemonRequest::Status => {
                let status = supervisor.lock().await.status();
                DaemonResponse::Ok {
                    message: None,
                    data: Some(status),
                }
            }
            DaemonRequest::Start { services } => {
                let mut sup = supervisor.lock().await;
                match sup.start_services(services).await {
                    Ok(msg) => DaemonResponse::Ok {
                        message: Some(msg),
                        data: Some(sup.status()),
                    },
                    Err(e) => DaemonResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            DaemonRequest::Stop { services } => {
                let mut sup = supervisor.lock().await;
                match sup.stop_services(services).await {
                    Ok(msg) => DaemonResponse::Ok {
                        message: Some(msg),
                        data: Some(sup.status()),
                    },
                    Err(e) => DaemonResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            DaemonRequest::Restart { services } => {
                let mut sup = supervisor.lock().await;
                let _ = sup.stop_services(services.clone()).await;
                match sup.start_services(services).await {
                    Ok(msg) => DaemonResponse::Ok {
                        message: Some(msg),
                        data: Some(sup.status()),
                    },
                    Err(e) => DaemonResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            DaemonRequest::Reload { service } => {
                let mut sup = supervisor.lock().await;
                match sup.reload_service(service) {
                    Ok(msg) => DaemonResponse::Ok {
                        message: Some(msg),
                        data: Some(sup.status()),
                    },
                    Err(e) => DaemonResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            DaemonRequest::Shutdown => {
                shutdown.notify_one();
                DaemonResponse::Ok {
                    message: Some("shutting down".to_string()),
                    data: None,
                }
            }
        },
    };

    let mut encoded = serde_json::to_string(&response)?;
    encoded.push('\n');
    writer.write_all(encoded.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}
