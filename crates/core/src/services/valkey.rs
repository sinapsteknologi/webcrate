use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::{to_slash_path, WorkspaceLayout};
use crate::process::{spawn_hidden, wait_for_tcp, JobObject, ManagedProcess};
use crate::scanner::{resolve_active, InstalledBinary, ToolKind};
use crate::services::{ServiceKind, ServiceState, ServiceStatus};

#[cfg(windows)]
use crate::process::runner::CREATE_NO_WINDOW;

pub struct ValkeyService {
    job: Option<JobObject>,
    process: Option<ManagedProcess>,
    active_bin: Option<InstalledBinary>,
    status: ServiceStatus,
}

impl Default for ValkeyService {
    fn default() -> Self {
        Self {
            job: None,
            process: None,
            active_bin: None,
            status: ServiceStatus::stopped(ServiceKind::Valkey),
        }
    }
}

impl ValkeyService {
    pub fn status(&self) -> ServiceStatus {
        self.status.clone()
    }

    pub async fn start(
        &mut self,
        layout: &WorkspaceLayout,
        config: &WebCrateConfig,
    ) -> Result<()> {
        if self.status.state == ServiceState::Running {
            return Ok(());
        }

        let bin = resolve_active(layout, config, ToolKind::Valkey)?;
        let cfg = &config.services.valkey;

        self.status.active_version = Some(bin.id.clone());
        self.status.state = ServiceState::Starting;
        self.status.last_error = None;

        let job = JobObject::new()?;
        let log_file = layout.logs_dir().join("valkey.log");

        let is_garnet = bin
            .variant
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("garnet"));

        let args = if is_garnet {
            vec![
                "--bind".to_string(),
                cfg.host.clone(),
                "--port".to_string(),
                cfg.port.to_string(),
                "--checkpointdir".to_string(),
                to_slash_path(&layout.data_valkey_dir()),
            ]
        } else {
            let conf_path = to_slash_path(&layout.etc_valkey_dir().join("valkey.conf"));
            vec![conf_path]
        };

        let proc = match spawn_hidden(
            &bin.executable,
            &args,
            Some(&bin.install_dir),
            &[],
            &log_file,
            &job,
        ) {
            Ok(p) => p,
            Err(err) => {
                self.status.state = ServiceState::Failed;
                self.status.last_error = Some(err.to_string());
                return Err(err);
            }
        };

        if let Err(err) = wait_for_tcp(&cfg.host, cfg.port, Duration::from_secs(10)).await {
            let _ = job.terminate(1);
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(WebCrateError::Service {
                service: "valkey".to_string(),
                message: err.to_string(),
            });
        }

        self.status.state = ServiceState::Running;
        self.status.pids = vec![proc.pid()];
        self.status.ports = vec![cfg.port];
        self.status.workers_ready = 1;
        self.status.workers_desired = 1;
        self.active_bin = Some(bin);
        self.process = Some(proc);
        self.job = Some(job);
        Ok(())
    }

    pub async fn stop(&mut self, config: &WebCrateConfig) -> Result<()> {
        if let Some(bin) = self.active_bin.take() {
            if let Some(cli) = bin.aux_binaries.get("cli") {
                let mut cmd = Command::new(cli);
                cmd.args([
                    "-h",
                    &config.services.valkey.host,
                    "-p",
                    &config.services.valkey.port.to_string(),
                    "shutdown",
                    "nosave",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                let _ = cmd.output();
            }
        }

        if let Some(proc) = self.process.as_mut() {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if matches!(proc.try_wait(), Ok(Some(_))) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }

        if let Some(job) = self.job.take() {
            let _ = job.terminate(0);
        }
        self.process = None;
        self.status = ServiceStatus::stopped(ServiceKind::Valkey);
        Ok(())
    }

    pub fn tick_supervise(&mut self) {
        if self.status.state != ServiceState::Running {
            return;
        }
        if let Some(proc) = self.process.as_mut() {
            if let Ok(Some(exit)) = proc.try_wait() {
                self.status.state = ServiceState::Failed;
                self.status.pids.clear();
                self.status.workers_ready = 0;
                self.status.last_error = Some(format!("valkey exited unexpectedly: {exit}"));
                self.process = None;
                self.job = None;
            }
        }
    }
}
