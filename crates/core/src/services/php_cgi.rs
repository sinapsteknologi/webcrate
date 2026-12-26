use std::time::{Duration, Instant};

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;
use crate::process::{spawn_hidden, wait_for_tcp, JobObject, ManagedProcess};
use crate::scanner::{resolve_active, InstalledBinary, ToolKind};
use crate::services::{ServiceKind, ServiceState, ServiceStatus};

const CRASH_WINDOW: Duration = Duration::from_secs(10);
const MAX_CRASHES_IN_WINDOW: usize = 5;

struct WorkerSlot {
    port: u16,
    process: Option<ManagedProcess>,
    recent_crashes: Vec<Instant>,
    halted: bool,
}

pub struct PhpCgiService {
    job: Option<JobObject>,
    workers: Vec<WorkerSlot>,
    active_bin: Option<InstalledBinary>,
    status: ServiceStatus,
}

impl Default for PhpCgiService {
    fn default() -> Self {
        Self {
            job: None,
            workers: Vec::new(),
            active_bin: None,
            status: ServiceStatus::stopped(ServiceKind::PhpCgi),
        }
    }
}

impl PhpCgiService {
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

        let bin = resolve_active(layout, config, ToolKind::Php)?;
        let php_cgi_exe = bin
            .aux_binaries
            .get("php-cgi")
            .cloned()
            .ok_or_else(|| WebCrateError::BinaryMissing {
                tool: "php".to_string(),
                detail: format!("php-cgi.exe not found in {}", bin.install_dir.display()),
            })?;

        let php_cfg = &config.services.php;
        self.status.active_version = Some(bin.id.clone());
        self.status.state = ServiceState::Starting;
        self.status.last_error = None;
        self.status.workers_desired = php_cfg.pool_size;
        self.status.ports = (0..php_cfg.pool_size)
            .map(|i| php_cfg.fastcgi_base_port + i as u16)
            .collect();

        let job = JobObject::new()?;
        let mut slots = Vec::with_capacity(php_cfg.pool_size);

        for i in 0..php_cfg.pool_size {
            let port = php_cfg.fastcgi_base_port + i as u16;
            match spawn_worker(layout, config, &php_cgi_exe, &bin, port, &job) {
                Ok(proc) => {
                    slots.push(WorkerSlot {
                        port,
                        process: Some(proc),
                        recent_crashes: Vec::new(),
                        halted: false,
                    });
                }
                Err(err) => {
                    let _ = job.terminate(1);
                    self.status.state = ServiceState::Failed;
                    self.status.last_error = Some(err.to_string());
                    return Err(err);
                }
            }
        }

        // Wait for worker 0 to bind its FastCGI socket.
        if let Err(err) = wait_for_tcp(
            &php_cfg.fastcgi_host,
            php_cfg.fastcgi_base_port,
            Duration::from_secs(10),
        )
        .await
        {
            let _ = job.terminate(1);
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(WebCrateError::Service {
                service: "php-cgi".to_string(),
                message: err.to_string(),
            });
        }

        self.job = Some(job);
        self.workers = slots;
        self.active_bin = Some(bin);
        self.refresh_status_counts();
        self.status.state = ServiceState::Running;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        if let Some(job) = self.job.take() {
            let _ = job.terminate(0);
        }
        self.workers.clear();
        self.active_bin = None;
        self.status = ServiceStatus::stopped(ServiceKind::PhpCgi);
        Ok(())
    }

    /// Checks every worker slot and automatically respawns workers that exited.
    /// Applies a crash-loop guard if a slot fails more than 5 times in 10 seconds.
    pub fn tick_supervise(&mut self, layout: &WorkspaceLayout, config: &WebCrateConfig) {
        if self.job.is_none() || self.active_bin.is_none() {
            return;
        }
        let job = self.job.as_ref().unwrap();
        let bin = self.active_bin.as_ref().unwrap();
        let Some(php_cgi_exe) = bin.aux_binaries.get("php-cgi") else {
            return;
        };

        let now = Instant::now();
        for slot in &mut self.workers {
            if slot.halted {
                continue;
            }
            let exited = match slot.process.as_mut() {
                Some(proc) => match proc.try_wait() {
                    Ok(Some(status)) => Some(status),
                    Ok(None) => None,
                    Err(_) => None,
                },
                None => continue,
            };

            if let Some(exit_status) = exited {
                slot.process = None;
                let is_clean_recycle = exit_status.success();
                if !is_clean_recycle {
                    slot.recent_crashes
                        .retain(|t| now.duration_since(*t) < CRASH_WINDOW);
                    slot.recent_crashes.push(now);
                    if slot.recent_crashes.len() > MAX_CRASHES_IN_WINDOW {
                        slot.halted = true;
                        self.status.last_error = Some(format!(
                            "php-cgi worker on port {} halted after crash loop ({exit_status})",
                            slot.port
                        ));
                        continue;
                    }
                }

                match spawn_worker(layout, config, php_cgi_exe, bin, slot.port, job) {
                    Ok(proc) => {
                        slot.process = Some(proc);
                        self.status.restart_count += 1;
                    }
                    Err(err) => {
                        slot.halted = true;
                        self.status.last_error = Some(format!(
                            "failed to respawn php-cgi worker on port {}: {err}",
                            slot.port
                        ));
                    }
                }
            }
        }

        self.refresh_status_counts();
        if self.status.workers_ready == 0 {
            self.status.state = ServiceState::Failed;
        } else if self.status.workers_ready < self.status.workers_desired {
            self.status.state = ServiceState::Degraded;
        } else {
            self.status.state = ServiceState::Running;
        }
    }

    fn refresh_status_counts(&mut self) {
        let mut pids = Vec::new();
        for slot in &self.workers {
            if let Some(proc) = &slot.process {
                pids.push(proc.pid());
            }
        }
        self.status.workers_ready = pids.len();
        self.status.pids = pids;
    }
}

fn spawn_worker(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    php_cgi_exe: &std::path::Path,
    bin: &InstalledBinary,
    port: u16,
    job: &JobObject,
) -> Result<ManagedProcess> {
    let php_cfg = &config.services.php;
    let php_ini = layout.etc_php_dir().join("php.ini");
    let bind_addr = format!("{}:{port}", php_cfg.fastcgi_host);
    let max_req = php_cfg.max_requests.to_string();
    let phprc = layout.etc_php_dir().to_string_lossy().to_string();
    let log_file = layout.logs_dir().join("php-cgi.log");

    let args = vec![
        "-b".to_string(),
        bind_addr,
        "-c".to_string(),
        php_ini.to_string_lossy().to_string(),
    ];

    // On Windows, PHP_FCGI_CHILDREN MUST be 0; WebCrate manages N independent workers.
    let envs = [
        ("PHP_FCGI_MAX_REQUESTS", max_req.as_str()),
        ("PHP_FCGI_CHILDREN", "0"),
        ("PHPRC", phprc.as_str()),
    ];

    spawn_hidden(
        php_cgi_exe,
        &args,
        Some(&bin.install_dir),
        &envs,
        &log_file,
        job,
    )
}
