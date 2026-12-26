use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::daemon::protocol::{
    DaemonRequest, DaemonRequestEnvelope, DaemonResponse, DaemonStateFile,
};
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;

#[cfg(windows)]
use crate::process::runner::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS};

pub struct DaemonClient {
    state: DaemonStateFile,
}

impl DaemonClient {
    pub fn connect(layout: &WorkspaceLayout) -> Result<Self> {
        let path = layout.daemon_state_file();
        if !path.is_file() {
            return Err(WebCrateError::DaemonNotRunning);
        }
        let raw = fs::read_to_string(&path)?;
        let state: DaemonStateFile = serde_json::from_str(&raw)?;
        Ok(Self { state })
    }

    pub fn port(&self) -> u16 {
        self.state.port
    }

    pub fn pid(&self) -> u32 {
        self.state.pid
    }

    pub async fn send(&self, request: DaemonRequest) -> Result<DaemonResponse> {
        let stream = TcpStream::connect(("127.0.0.1", self.state.port))
            .await
            .map_err(|_| WebCrateError::DaemonNotRunning)?;

        let (reader, mut writer) = stream.into_split();
        let envelope = DaemonRequestEnvelope {
            token: self.state.token.clone(),
            request,
        };
        let mut payload = serde_json::to_string(&envelope)?;
        payload.push('\n');
        writer.write_all(payload.as_bytes()).await?;
        writer.flush().await?;

        let mut lines = BufReader::new(reader).lines();
        let line = lines
            .next_line()
            .await?
            .ok_or_else(|| WebCrateError::DaemonProtocol("empty response from daemon".into()))?;
        let response: DaemonResponse = serde_json::from_str(&line)?;
        Ok(response)
    }

    /// Connects to an existing daemon, cleaning up stale `daemon.json` if dead,
    /// or spawns a detached background daemon process and waits until it responds to Ping.
    pub async fn ensure_started(layout: &WorkspaceLayout, exe_path: &Path) -> Result<Self> {
        if let Ok(client) = Self::connect(layout) {
            if matches!(client.send(DaemonRequest::Ping).await, Ok(DaemonResponse::Ok { .. })) {
                return Ok(client);
            }
            // Stale state file from a crashed daemon.
            let _ = fs::remove_file(layout.daemon_state_file());
        }

        let mut cmd = Command::new(exe_path);
        cmd.args([
            "--root",
            &layout.root().to_string_lossy(),
            "daemon",
            "run",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        }

        cmd.spawn().map_err(|e| {
            WebCrateError::Process(format!("failed to spawn background daemon: {e}"))
        })?;

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(client) = Self::connect(layout) {
                if matches!(client.send(DaemonRequest::Ping).await, Ok(DaemonResponse::Ok { .. })) {
                    return Ok(client);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        Err(WebCrateError::Process(
            "timed out waiting for background WebCrate daemon to start".to_string(),
        ))
    }
}
