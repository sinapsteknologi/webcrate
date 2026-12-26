use std::process::Command;
use std::time::{Duration, Instant};

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::{to_slash_path, WorkspaceLayout};
use crate::process::{spawn_hidden, wait_for_tcp, JobObject, ManagedProcess};
use crate::scanner::{resolve_active, InstalledBinary, ToolKind};
use crate::services::{ServiceKind, ServiceState, ServiceStatus};

#[cfg(windows)]
use crate::process::runner::CREATE_NO_WINDOW;

pub struct NginxService {
    job: Option<JobObject>,
    process: Option<ManagedProcess>,
    active_bin: Option<InstalledBinary>,
    status: ServiceStatus,
}

impl Default for NginxService {
    fn default() -> Self {
        Self {
            job: None,
            process: None,
            active_bin: None,
            status: ServiceStatus::stopped(ServiceKind::Nginx),
        }
    }
}

impl NginxService {
    pub fn status(&self) -> ServiceStatus {
        self.status.clone()
    }

    pub fn test_config(layout: &WorkspaceLayout, bin: &InstalledBinary) -> Result<()> {
        let prefix = format!("{}/", to_slash_path(layout.root()));
        let conf = to_slash_path(&layout.etc_nginx_dir().join("nginx.conf"));

        let mut cmd = Command::new(&bin.executable);
        cmd.args(["-t", "-p", &prefix, "-c", &conf]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output().map_err(|e| WebCrateError::Service {
            service: "nginx".to_string(),
            message: format!("failed to run nginx -t: {e}"),
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(WebCrateError::Service {
                service: "nginx".to_string(),
                message: format!("nginx config test failed: {}{}", stderr.trim(), stdout.trim()),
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

        let bin = resolve_active(layout, config, ToolKind::Nginx)?;
        self.status.active_version = Some(bin.id.clone());
        self.status.state = ServiceState::Starting;
        self.status.last_error = None;

        if let Err(err) = Self::test_config(layout, &bin) {
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(err);
        }

        let job = JobObject::new()?;
        let prefix = format!("{}/", to_slash_path(layout.root()));
        let conf = to_slash_path(&layout.etc_nginx_dir().join("nginx.conf"));
        let args = vec!["-p".to_string(), prefix, "-c".to_string(), conf];
        let log_file = layout.logs_dir().join("nginx-console.log");

        let proc = match spawn_hidden(
            &bin.executable,
            &args,
            Some(layout.root()),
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

        let http_port = config.services.nginx.http_port;
        if let Err(err) = wait_for_tcp("127.0.0.1", http_port, Duration::from_secs(10)).await {
            let _ = job.terminate(1);
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(WebCrateError::Service {
                service: "nginx".to_string(),
                message: err.to_string(),
            });
        }

        self.status.state = ServiceState::Running;
        self.status.pids = vec![proc.pid()];
        self.status.ports = vec![http_port];
        self.status.workers_ready = 1;
        self.status.workers_desired = 1;
        self.active_bin = Some(bin);
        self.process = Some(proc);
        self.job = Some(job);
        Ok(())
    }

    pub fn reload(&mut self, layout: &WorkspaceLayout, config: &WebCrateConfig) -> Result<()> {
        if self.status.state != ServiceState::Running {
            return Err(WebCrateError::Service {
                service: "nginx".to_string(),
                message: "nginx is not running".to_string(),
            });
        }
        let bin = match self.active_bin.as_ref() {
            Some(b) => b.clone(),
            None => resolve_active(layout, config, ToolKind::Nginx)?,
        };
        Self::test_config(layout, &bin)?;

        let prefix = format!("{}/", to_slash_path(layout.root()));
        let conf = to_slash_path(&layout.etc_nginx_dir().join("nginx.conf"));
        let mut cmd = Command::new(&bin.executable);
        cmd.args(["-p", &prefix, "-c", &conf, "-s", "reload"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output().map_err(|e| WebCrateError::Service {
            service: "nginx".to_string(),
            message: format!("failed to reload nginx: {e}"),
        })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WebCrateError::Service {
                service: "nginx".to_string(),
                message: format!("nginx reload failed: {}", stderr.trim()),
            });
        }
        Ok(())
    }

    pub async fn stop(&mut self, layout: &WorkspaceLayout) -> Result<()> {
        if let Some(bin) = self.active_bin.take() {
            let prefix = format!("{}/", to_slash_path(layout.root()));
            let conf = to_slash_path(&layout.etc_nginx_dir().join("nginx.conf"));
            let mut cmd = Command::new(&bin.executable);
            cmd.args(["-p", &prefix, "-c", &conf, "-s", "quit"]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let _ = cmd.output();
        }

        if let Some(proc) = self.process.as_mut() {
            let deadline = Instant::now() + Duration::from_secs(5);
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
        self.status = ServiceStatus::stopped(ServiceKind::Nginx);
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
                self.status.last_error = Some(format!("nginx exited unexpectedly: {exit}"));
                self.process = None;
                self.job = None;
            }
        }
    }
}
