use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

use crate::error::{Result, WebCrateError};
use crate::process::job::JobObject;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
pub const DETACHED_PROCESS: u32 = 0x0000_0008;

#[derive(Debug)]
pub struct ManagedProcess {
    child: Child,
    pid: u32,
    log_file: PathBuf,
}

impl ManagedProcess {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn log_file(&self) -> &Path {
        &self.log_file
    }

    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    pub fn kill(&mut self) -> Result<()> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        Ok(())
    }
}

/// Spawns a child process with no visible console window, redirects stdout & stderr
/// to `log_file`, and immediately assigns it to `job`.
pub fn spawn_hidden(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
    log_file: &Path,
    job: &JobObject,
) -> Result<ManagedProcess> {
    if let Some(parent) = log_file.parent() {
        fs::create_dir_all(parent)?;
    }

    let stdout_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file)?;
    let stderr_file = stdout_file.try_clone()?;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    let mut child = cmd.spawn().map_err(|e| {
        WebCrateError::Process(format!("failed to spawn '{}': {e}", program.display()))
    })?;

    let pid = child.id();

    if let Err(job_err) = job.assign_child(&child) {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(WebCrateError::Process(format!(
                "process '{}' (pid {pid}) exited immediately with status {status}",
                program.display()
            )));
        }
        let _ = child.kill();
        return Err(job_err);
    }

    Ok(ManagedProcess {
        child,
        pid,
        log_file: log_file.to_path_buf(),
    })
}
