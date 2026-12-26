use std::fs::{self, OpenOptions};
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

pub struct MariaDbService {
    job: Option<JobObject>,
    process: Option<ManagedProcess>,
    active_bin: Option<InstalledBinary>,
    status: ServiceStatus,
}

impl Default for MariaDbService {
    fn default() -> Self {
        Self {
            job: None,
            process: None,
            active_bin: None,
            status: ServiceStatus::stopped(ServiceKind::MariaDb),
        }
    }
}

impl MariaDbService {
    pub fn status(&self) -> ServiceStatus {
        self.status.clone()
    }

    pub fn ensure_initialized(
        layout: &WorkspaceLayout,
        config: &WebCrateConfig,
        bin: &InstalledBinary,
    ) -> Result<()> {
        let datadir = layout.data_mariadb_dir();
        if datadir.join("mysql").is_dir() {
            return Ok(());
        }

        let install_db = bin
            .aux_binaries
            .get("install_db")
            .ok_or_else(|| WebCrateError::BinaryMissing {
                tool: "mariadb".to_string(),
                detail: "mariadb-install-db.exe / mysql_install_db.exe not found".to_string(),
            })?;

        fs::create_dir_all(&datadir)?;
        let log_path = layout.logs_dir().join("mariadb-init.log");
        if let Some(parent) = log_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let stdout_log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)?;
        let stderr_log = stdout_log.try_clone()?;

        let mut cmd = Command::new(install_db);
        cmd.arg(format!("--datadir={}", to_slash_path(&datadir)));
        if !config.services.mariadb.root_password.is_empty() {
            cmd.arg(format!("--password={}", config.services.mariadb.root_password));
        }
        cmd.current_dir(&bin.install_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout_log))
            .stderr(Stdio::from(stderr_log));

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let status = cmd.status().map_err(|e| WebCrateError::Service {
            service: "mariadb".to_string(),
            message: format!("failed to run {}: {e}", install_db.display()),
        })?;

        if !status.success() {
            return Err(WebCrateError::Service {
                service: "mariadb".to_string(),
                message: format!(
                    "MariaDB data initialization failed ({status}). Check {}",
                    log_path.display()
                ),
            });
        }
        Ok(())
    }

    pub async fn start(
        &mut self,
        layout: &WorkspaceLayout,
        config: &WebCrateConfig,
    ) -> Result<()> {
        if self.status.state == ServiceState::Running {
            return Ok(());
        }

        let bin = resolve_active(layout, config, ToolKind::MariaDb)?;
        self.status.active_version = Some(bin.id.clone());
        self.status.state = ServiceState::Starting;
        self.status.last_error = None;

        if let Err(err) = Self::ensure_initialized(layout, config, &bin) {
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(err);
        }

        let job = JobObject::new()?;
        let my_ini = to_slash_path(&layout.etc_mariadb_dir().join("my.ini"));
        let args = vec![format!("--defaults-file={my_ini}"), "--console".to_string()];
        let log_file = layout.logs_dir().join("mariadb-console.log");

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

        let host = &config.services.mariadb.host;
        let port = config.services.mariadb.port;
        if let Err(err) = wait_for_tcp(host, port, Duration::from_secs(20)).await {
            let _ = job.terminate(1);
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(WebCrateError::Service {
                service: "mariadb".to_string(),
                message: err.to_string(),
            });
        }

        self.status.state = ServiceState::Running;
        self.status.pids = vec![proc.pid()];
        self.status.ports = vec![port];
        self.status.workers_ready = 1;
        self.status.workers_desired = 1;
        self.active_bin = Some(bin);
        self.process = Some(proc);
        self.job = Some(job);
        Ok(())
    }

    /// Performs a graceful InnoDB shutdown via `mariadb-admin`/`mysqladmin` before
    /// falling back to `TerminateJobObject` if the timeout expires.
    pub async fn stop(&mut self, config: &WebCrateConfig) -> Result<()> {
        if let Some(bin) = self.active_bin.take() {
            if let Some(admin) = bin.aux_binaries.get("admin") {
                let mut cmd = Command::new(admin);
                cmd.args([
                    &format!("--host={}", config.services.mariadb.host),
                    &format!("--port={}", config.services.mariadb.port),
                    "--protocol=TCP",
                    "-u",
                    "root",
                ]);
                if !config.services.mariadb.root_password.is_empty() {
                    cmd.arg(format!("-p{}", config.services.mariadb.root_password));
                }
                cmd.arg("shutdown");
                cmd.stdin(Stdio::null())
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
            let timeout = Duration::from_secs(config.daemon.shutdown_timeout_secs.max(5));
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                if matches!(proc.try_wait(), Ok(Some(_))) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }

        if let Some(job) = self.job.take() {
            let _ = job.terminate(0);
        }
        self.process = None;
        self.status = ServiceStatus::stopped(ServiceKind::MariaDb);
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
                self.status.last_error = Some(format!("mariadb exited unexpectedly: {exit}"));
                self.process = None;
                self.job = None;
            }
        }
    }
}
