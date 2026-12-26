use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use zip::ZipArchive;

use crate::catalog::{ArchiveKind, CatalogTarget, ResolvedArtifact};
use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;
use crate::scanner;
use crate::templates;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallResult {
    pub target: CatalogTarget,
    pub version: String,
    pub folder_name: String,
    pub installed_path: PathBuf,
    pub activated: bool,
    pub download_url: String,
}

pub fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("webcrate/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| WebCrateError::Download(format!("failed to initialize HTTP client: {e}")))
}

/// Downloads, verifies, safely extracts, and optionally activates `artifact`.
pub async fn install_artifact<F>(
    client: &reqwest::Client,
    layout: &WorkspaceLayout,
    config: &mut WebCrateConfig,
    artifact: &ResolvedArtifact,
    activate: bool,
    mut on_progress: F,
) -> Result<InstallResult>
where
    F: FnMut(DownloadProgress),
{
    layout.ensure_directories()?;
    let downloads_dir = layout.data_downloads_dir();
    fs::create_dir_all(&downloads_dir)?;

    let cached_file = downloads_dir.join(&artifact.filename);
    let part_file = downloads_dir.join(format!("{}.part", artifact.filename));

    download_to_file(client, &artifact.download_url, &part_file, &mut on_progress).await?;
    if cached_file.exists() {
        let _ = fs::remove_file(&cached_file);
    }
    fs::rename(&part_file, &cached_file)?;

    let installed_path = match artifact.archive_kind {
        ArchiveKind::Pem => {
            let dest = layout.etc_ssl_dir().join("cacert.pem");
            fs::create_dir_all(layout.etc_ssl_dir())?;
            fs::copy(&cached_file, &dest)?;
            let _ = fs::remove_file(&cached_file);
            templates::render_all(layout, config)?;
            dest
        }
        ArchiveKind::Phar => {
            let dest_dir = layout.lib_tool_dir("composer").join(&artifact.folder_name);
            fs::create_dir_all(&dest_dir)?;
            let dest = dest_dir.join("composer.phar");
            fs::copy(&cached_file, &dest)?;
            let _ = fs::remove_file(&cached_file);
            dest_dir
        }
        ArchiveKind::Zip => {
            let tool = artifact.target.to_tool_kind().ok_or_else(|| {
                WebCrateError::Download(format!(
                    "zip extraction not supported for target '{}'",
                    artifact.target
                ))
            })?;
            let tool_dir = layout.lib_tool_dir(tool.as_str());
            let final_dir = tool_dir.join(&artifact.folder_name);
            let staging_dir = tool_dir.join(format!(".staging-{}", artifact.folder_name));
            if staging_dir.exists() {
                let _ = fs::remove_dir_all(&staging_dir);
            }
            fs::create_dir_all(&staging_dir)?;

            extract_zip_safe(&cached_file, &staging_dir)?;

            if final_dir.exists() {
                fs::remove_dir_all(&final_dir)?;
            }
            fs::rename(&staging_dir, &final_dir)?;
            let _ = fs::remove_file(&cached_file);
            final_dir
        }
    };

    let mut activated = false;
    if activate {
        if let Some(tool) = artifact.target.to_tool_kind() {
            scanner::select_version(layout, config, tool, &artifact.folder_name)?;
            templates::render_all(layout, config)?;
            activated = true;
        }
    }

    Ok(InstallResult {
        target: artifact.target,
        version: artifact.version.clone(),
        folder_name: artifact.folder_name.clone(),
        installed_path,
        activated,
        download_url: artifact.download_url.clone(),
    })
}

/// Builds a `ResolvedArtifact` from a custom user-supplied URL.
pub fn artifact_from_custom_url(
    target: CatalogTarget,
    url: &str,
    version_label: Option<&str>,
) -> Result<ResolvedArtifact> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(WebCrateError::Download(format!(
            "custom URL must start with http:// or https://, got '{trimmed}'"
        )));
    }
    let clean_url = trimmed.split('?').next().unwrap_or(trimmed);
    let filename = clean_url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("download.zip")
        .to_string();

    let archive_kind = match target {
        CatalogTarget::Cacert => ArchiveKind::Pem,
        CatalogTarget::Composer if filename.to_ascii_lowercase().ends_with(".phar") => {
            ArchiveKind::Phar
        }
        _ => ArchiveKind::Zip,
    };

    let ver = version_label
        .map(String::from)
        .or_else(|| scanner::parse_version_from_id(&filename))
        .unwrap_or_else(|| "custom".to_string());

    let folder_name = match archive_kind {
        ArchiveKind::Pem => "ssl".to_string(),
        ArchiveKind::Phar => format!("composer-{ver}"),
        ArchiveKind::Zip => filename
            .strip_suffix(".zip")
            .unwrap_or(&filename)
            .to_string(),
    };

    Ok(ResolvedArtifact {
        target,
        version: ver,
        folder_name,
        filename,
        download_url: trimmed.to_string(),
        archive_kind,
    })
}

async fn download_to_file<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(DownloadProgress),
{
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| WebCrateError::Download(format!("failed to download {url}: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(WebCrateError::Download(format!(
            "HTTP {status} while downloading {url}"
        )));
    }

    let total_bytes = resp.content_length();
    let mut file = File::create(dest)?;
    let mut stream = resp.bytes_stream();
    let mut downloaded_bytes: u64 = 0;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res
            .map_err(|e| WebCrateError::Download(format!("stream error from {url}: {e}")))?;
        file.write_all(&chunk)?;
        downloaded_bytes += chunk.len() as u64;
        on_progress(DownloadProgress {
            downloaded_bytes,
            total_bytes,
        });
    }
    file.flush()?;
    Ok(())
}

/// Extracts a ZIP archive into `dest_dir` with strict Zip-Slip path traversal protection.
pub fn extract_zip_safe(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| WebCrateError::Download(format!("invalid zip archive: {e}")))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| WebCrateError::Download(format!("corrupt zip entry #{i}: {e}")))?;

        let rel_path = entry.enclosed_name().ok_or_else(|| {
            WebCrateError::Download(format!(
                "unsafe path traversal detected in zip entry '{}'",
                entry.name()
            ))
        })?;

        let out_path = dest_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut outfile = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut outfile)?;
        }
    }
    Ok(())
}
