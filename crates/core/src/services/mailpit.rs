use std::time::Duration;

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;
use crate::process::{spawn_hidden, wait_for_tcp, JobObject, ManagedProcess};
use crate::scanner::{resolve_active, ToolKind};
use crate::services::{ServiceKind, ServiceState, ServiceStatus};

pub struct MailpitService {
    job: Option<JobObject>,
    process: Option<ManagedProcess>,
    status: ServiceStatus,
}

impl Default for MailpitService {
    fn default() -> Self {
        Self {
            job: None,
            process: None,
            status: ServiceStatus::stopped(ServiceKind::Mailpit),
        }
    }
}

impl MailpitService {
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

        let bin = resolve_active(layout, config, ToolKind::Mailpit)?;
        let mail_cfg = &config.services.mailpit;

        self.status.active_version = Some(bin.id.clone());
        self.status.state = ServiceState::Starting;
        self.status.last_error = None;

        let job = JobObject::new()?;
        let smtp_addr = format!("{}:{}", mail_cfg.host, mail_cfg.smtp_port);
        let ui_addr = format!("{}:{}", mail_cfg.host, mail_cfg.ui_port);
        let db_path = layout.data_mailpit_dir().join("mailpit.db");
        let log_file = layout.logs_dir().join("mailpit.log");

        let args = vec![
            "--smtp".to_string(),
            smtp_addr,
            "--listen".to_string(),
            ui_addr,
            "--database".to_string(),
            db_path.to_string_lossy().to_string(),
        ];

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

        if let Err(err) =
            wait_for_tcp(&mail_cfg.host, mail_cfg.smtp_port, Duration::from_secs(10)).await
        {
            let _ = job.terminate(1);
            self.status.state = ServiceState::Failed;
            self.status.last_error = Some(err.to_string());
            return Err(WebCrateError::Service {
                service: "mailpit".to_string(),
                message: err.to_string(),
            });
        }

        self.status.state = ServiceState::Running;
        self.status.pids = vec![proc.pid()];
        self.status.ports = vec![mail_cfg.smtp_port, mail_cfg.ui_port];
        self.status.workers_ready = 1;
        self.status.workers_desired = 1;
        self.process = Some(proc);
        self.job = Some(job);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        if let Some(job) = self.job.take() {
            let _ = job.terminate(0);
        }
        self.process = None;
        self.status = ServiceStatus::stopped(ServiceKind::Mailpit);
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
                self.status.last_error = Some(format!("mailpit exited unexpectedly: {exit}"));
                self.process = None;
                self.job = None;
            }
        }
    }
}
