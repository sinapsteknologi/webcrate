use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::ReleaseChannel;
use crate::error::{Result, WebCrateError};
use crate::scanner::ToolKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogTarget {
    Nginx,
    Php,
    MariaDb,
    Mailpit,
    Valkey,
    Node,
    Composer,
    Cacert,
}

impl CatalogTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            CatalogTarget::Nginx => "nginx",
            CatalogTarget::Php => "php",
            CatalogTarget::MariaDb => "mariadb",
            CatalogTarget::Mailpit => "mailpit",
            CatalogTarget::Valkey => "valkey",
            CatalogTarget::Node => "node",
            CatalogTarget::Composer => "composer",
            CatalogTarget::Cacert => "cacert",
        }
    }

    pub fn all() -> &'static [CatalogTarget] {
        &[
            CatalogTarget::Nginx,
            CatalogTarget::Php,
            CatalogTarget::MariaDb,
            CatalogTarget::Mailpit,
            CatalogTarget::Valkey,
            CatalogTarget::Node,
            CatalogTarget::Composer,
            CatalogTarget::Cacert,
        ]
    }

    pub fn to_tool_kind(&self) -> Option<ToolKind> {
        match self {
            CatalogTarget::Nginx => Some(ToolKind::Nginx),
            CatalogTarget::Php => Some(ToolKind::Php),
            CatalogTarget::MariaDb => Some(ToolKind::MariaDb),
            CatalogTarget::Mailpit => Some(ToolKind::Mailpit),
            CatalogTarget::Valkey => Some(ToolKind::Valkey),
            CatalogTarget::Node => Some(ToolKind::Node),
            CatalogTarget::Composer => Some(ToolKind::Composer),
            CatalogTarget::Cacert => None,
        }
    }
}

impl fmt::Display for CatalogTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalogTarget {
    type Err = WebCrateError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "nginx" => Ok(CatalogTarget::Nginx),
            "php" => Ok(CatalogTarget::Php),
            "mariadb" | "mysql" => Ok(CatalogTarget::MariaDb),
            "mailpit" | "mail" => Ok(CatalogTarget::Mailpit),
            "valkey" | "garnet" | "redis" => Ok(CatalogTarget::Valkey),
            "node" | "nodejs" => Ok(CatalogTarget::Node),
            "composer" => Ok(CatalogTarget::Composer),
            "cacert" | "ca" | "ca-bundle" => Ok(CatalogTarget::Cacert),
            other => Err(WebCrateError::Download(format!(
                "unknown package '{other}'; expected one of: nginx, php, mariadb, mailpit, valkey (garnet), node, composer, cacert"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub official_page: String,
    pub target_dir: String,
    pub install_cmd: String,
    pub notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveKind {
    Zip,
    Phar,
    Pem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedArtifact {
    pub target: CatalogTarget,
    pub version: String,
    pub folder_name: String,
    pub filename: String,
    pub download_url: String,
    pub archive_kind: ArchiveKind,
}

/// Returns curated official download sources and install commands for WebCrate.
pub fn official_catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "nginx".into(),
            name: "Nginx (Windows)".into(),
            official_page: "https://nginx.org/en/download.html".into(),
            target_dir: "lib/nginx/<version>/".into(),
            install_cmd: "webcrate install nginx".into(),
            notes: "Latest Stable by default (--channel latest for Mainline).".into(),
        },
        CatalogEntry {
            id: "php".into(),
            name: "PHP NTS x64 (Windows)".into(),
            official_page: "https://windows.php.net/download/".into(),
            target_dir: "lib/php/<version>/".into(),
            install_cmd: "webcrate install php".into(),
            notes: "NTS x64; latest mature branch on lts channel (pin via [defaults] php = \"8.4\").".into(),
        },
        CatalogEntry {
            id: "mariadb".into(),
            name: "MariaDB (Windows x64 ZIP)".into(),
            official_page: "https://mariadb.org/download/".into(),
            target_dir: "lib/mariadb/<version>/".into(),
            install_cmd: "webcrate install mariadb".into(),
            notes: "Latest Long Term Support (LTS) ZIP by default (--channel latest for Rolling).".into(),
        },
        CatalogEntry {
            id: "mailpit".into(),
            name: "Mailpit".into(),
            official_page: "https://github.com/axllent/mailpit/releases".into(),
            target_dir: "lib/mailpit/<version>/".into(),
            install_cmd: "webcrate install mailpit".into(),
            notes: "Local SMTP capture + web UI on 127.0.0.1:8025.".into(),
        },
        CatalogEntry {
            id: "valkey".into(),
            name: "Microsoft Garnet / Valkey".into(),
            official_page: "https://github.com/microsoft/garnet/releases".into(),
            target_dir: "lib/valkey/<version>/".into(),
            install_cmd: "webcrate install valkey".into(),
            notes: "Downloads Garnet (native Windows Redis/Valkey-compatible). Also accepts Valkey/Redis drops.".into(),
        },
        CatalogEntry {
            id: "node".into(),
            name: "Node.js (Windows x64 ZIP)".into(),
            official_page: "https://nodejs.org/en/download".into(),
            target_dir: "lib/node/<version>/".into(),
            install_cmd: "webcrate install node".into(),
            notes: "Latest LTS by default (--channel latest for Current); includes npm, npx, corepack.".into(),
        },
        CatalogEntry {
            id: "composer".into(),
            name: "Composer PHAR".into(),
            official_page: "https://getcomposer.org/download/".into(),
            target_dir: "lib/composer/<version>/".into(),
            install_cmd: "webcrate install composer".into(),
            notes: "Skipped by `shims sync` automatically if system Composer already exists.".into(),
        },
        CatalogEntry {
            id: "cacert".into(),
            name: "Mozilla CA Bundle (cacert.pem)".into(),
            official_page: "https://curl.se/docs/caextract.html".into(),
            target_dir: "etc/ssl/cacert.pem".into(),
            install_cmd: "webcrate install cacert".into(),
            notes: "Fixes outbound HTTPS/cURL/OpenSSL certificate verification in PHP.".into(),
        },
    ]
}

/// Resolves the latest or requested version's official download URL for `channel`.
pub async fn resolve_artifact(
    client: &reqwest::Client,
    target: CatalogTarget,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let req_ver = requested_version
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match target {
        CatalogTarget::Nginx => resolve_nginx(client, req_ver, channel).await,
        CatalogTarget::Php => resolve_php(client, req_ver, channel).await,
        CatalogTarget::MariaDb => resolve_mariadb(client, req_ver, channel).await,
        CatalogTarget::Mailpit => resolve_mailpit(client, req_ver).await,
        CatalogTarget::Valkey => resolve_garnet(client, req_ver).await,
        CatalogTarget::Node => resolve_node(client, req_ver, channel).await,
        CatalogTarget::Composer => Ok(resolve_composer(req_ver)),
        CatalogTarget::Cacert => Ok(resolve_cacert()),
    }
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| WebCrateError::Download(format!("failed to fetch {url}: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(WebCrateError::Download(format!(
            "HTTP {status} when fetching {url}"
        )));
    }
    resp.text()
        .await
        .map_err(|e| WebCrateError::Download(format!("failed reading response from {url}: {e}")))
}

async fn fetch_json(client: &reqwest::Client, url: &str) -> Result<Value> {
    let text = fetch_text(client, url).await?;
    serde_json::from_str(&text)
        .map_err(|e| WebCrateError::Download(format!("invalid JSON from {url}: {e}")))
}

async fn resolve_nginx(
    client: &reqwest::Client,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    // Direct construction if user supplied a full X.Y.Z version.
    if let Some(v) = requested_version {
        if v.split('.').count() == 3 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            let filename = format!("nginx-{v}.zip");
            return Ok(ResolvedArtifact {
                target: CatalogTarget::Nginx,
                version: v.to_string(),
                folder_name: format!("nginx-{v}"),
                download_url: format!("https://nginx.org/download/{filename}"),
                filename,
                archive_kind: ArchiveKind::Zip,
            });
        }
    }

    let html = fetch_text(client, "https://nginx.org/en/download.html").await?;
    parse_nginx_html(&html, requested_version, channel)
}

pub fn parse_nginx_html(
    html: &str,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let marker = "/download/nginx-";
    let mut versions = Vec::new();
    let mut rest = html;
    while let Some(idx) = rest.find(marker) {
        rest = &rest[idx + marker.len()..];
        if let Some(end) = rest.find(".zip") {
            let ver = &rest[..end];
            if !ver.is_empty()
                && ver.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && !versions.iter().any(|v: &String| v == ver)
            {
                versions.push(ver.to_string());
            }
            rest = &rest[end + 4..];
        } else {
            break;
        }
    }

    let chosen = match requested_version {
        Some(q) => versions
            .into_iter()
            .find(|v| v == q || v.starts_with(q))
            .ok_or_else(|| {
                WebCrateError::Download(format!(
                    "no Nginx Windows zip matching '{q}' found on nginx.org/en/download.html"
                ))
            })?,
        None => match channel {
            // nginx.org lists Mainline first and Stable second.
            ReleaseChannel::Lts if versions.len() >= 2 => versions[1].clone(),
            _ => versions.into_iter().next().ok_or_else(|| {
                WebCrateError::Download(
                    "could not find any Nginx Windows zip link on nginx.org/en/download.html"
                        .to_string(),
                )
            })?,
        },
    };

    let filename = format!("nginx-{chosen}.zip");
    Ok(ResolvedArtifact {
        target: CatalogTarget::Nginx,
        version: chosen.clone(),
        folder_name: format!("nginx-{chosen}"),
        download_url: format!("https://nginx.org/download/{filename}"),
        filename,
        archive_kind: ArchiveKind::Zip,
    })
}

async fn resolve_php(
    client: &reqwest::Client,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let json = fetch_json(
        client,
        "https://windows.php.net/downloads/releases/releases.json",
    )
    .await?;
    parse_php_releases_json(&json, requested_version, channel)
}

pub fn parse_php_releases_json(
    json: &Value,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let obj = json.as_object().ok_or_else(|| {
        WebCrateError::Download("unexpected PHP releases.json format (expected object)".into())
    })?;

    let mut branches: Vec<(&String, &Value)> = obj.iter().collect();
    branches.sort_by(|a, b| compare_dotted_versions(b.0, a.0));

    let chosen_branch = match requested_version {
        Some(q) => {
            let prefix = if q.split('.').count() >= 2 {
                let parts: Vec<&str> = q.split('.').collect();
                format!("{}.{}", parts[0], parts[1])
            } else {
                q.to_string()
            };
            branches
                .into_iter()
                .find(|(k, v)| {
                    *k == q
                        || k.starts_with(&prefix)
                        || v.get("version")
                            .and_then(|vv| vv.as_str())
                            .is_some_and(|vs| vs.starts_with(q))
                })
                .ok_or_else(|| {
                    WebCrateError::Download(format!(
                        "no PHP Windows release branch matching '{q}' found in releases.json"
                    ))
                })?
        }
        None => {
            let with_nts: Vec<(&String, &Value)> = branches
                .into_iter()
                .filter(|(_, v)| find_php_nts_x64_zip(v).is_some())
                .collect();
            if with_nts.is_empty() {
                return Err(WebCrateError::Download(
                    "no PHP NTS x64 zip entry found in releases.json".to_string(),
                ));
            }
            match channel {
                // PHP does not publish formal LTS tags; on the LTS channel, skip a
                // brand-new .0/.1/.2 minor branch when a mature branch exists right below.
                ReleaseChannel::Lts if with_nts.len() >= 2 => {
                    let top_patch = with_nts[0]
                        .1
                        .get("version")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.split('.').nth(2))
                        .and_then(|p| p.parse::<u32>().ok())
                        .unwrap_or(99);
                    if top_patch <= 2 {
                        with_nts[1]
                    } else {
                        with_nts[0]
                    }
                }
                _ => with_nts[0],
            }
        }
    };

    let branch_val = chosen_branch.1;
    let version = branch_val
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or(chosen_branch.0)
        .to_string();

    let zip_path = find_php_nts_x64_zip(branch_val).ok_or_else(|| {
        WebCrateError::Download(format!(
            "PHP branch '{}' does not advertise an NTS x64 zip build",
            chosen_branch.0
        ))
    })?;

    let filename = zip_path
        .rsplit('/')
        .next()
        .unwrap_or(&zip_path)
        .to_string();
    let folder_name = filename
        .strip_suffix(".zip")
        .unwrap_or(&filename)
        .to_string();

    let download_url = if zip_path.starts_with("http://") || zip_path.starts_with("https://") {
        zip_path
    } else {
        format!(
            "https://windows.php.net/downloads/releases/{}",
            zip_path.trim_start_matches('/')
        )
    };

    Ok(ResolvedArtifact {
        target: CatalogTarget::Php,
        version,
        folder_name,
        filename,
        download_url,
        archive_kind: ArchiveKind::Zip,
    })
}

fn find_php_nts_x64_zip(branch: &Value) -> Option<String> {
    let map = branch.as_object()?;
    let mut candidates: Vec<(&String, &Value)> = map
        .iter()
        .filter(|(k, _)| {
            let kl = k.to_ascii_lowercase();
            kl.starts_with("nts-") && kl.ends_with("-x64")
        })
        .collect();
    // Highest compiler version key first (e.g. nts-vs17-x64 over nts-vs16-x64).
    candidates.sort_by(|a, b| b.0.cmp(a.0));
    for (_, val) in candidates {
        if let Some(path) = val
            .get("zip")
            .and_then(|z| z.get("path"))
            .and_then(|p| p.as_str())
        {
            return Some(path.to_string());
        }
    }
    None
}

async fn resolve_mariadb(
    client: &reqwest::Client,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let major_json =
        fetch_json(client, "https://downloads.mariadb.org/rest-api/mariadb/").await?;
    let series = parse_mariadb_releases_json(&major_json, requested_version, channel)?;
    let files_url = format!("https://downloads.mariadb.org/rest-api/mariadb/{series}");
    let files_json = fetch_json(client, &files_url).await?;
    parse_mariadb_files_json(&files_json, &series)
}

pub fn parse_mariadb_releases_json(
    json: &Value,
    requested_series: Option<&str>,
    channel: ReleaseChannel,
) -> Result<String> {
    let majors = json
        .get("major_releases")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            WebCrateError::Download(
                "unexpected MariaDB REST API payload (missing major_releases)".into(),
            )
        })?;

    if let Some(q) = requested_series {
        for item in majors {
            if let Some(id) = item.get("release_id").and_then(|v| v.as_str()) {
                if id == q || id.starts_with(q) {
                    return Ok(id.to_string());
                }
            }
        }
        return Err(WebCrateError::Download(format!(
            "no MariaDB release series matching '{q}' found"
        )));
    }

    let stable_entries: Vec<&Value> = majors
        .iter()
        .filter(|m| {
            let st = m
                .get("release_status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            st.contains("stable") || st.contains("ga")
        })
        .collect();

    let mut candidates: Vec<String> = if channel == ReleaseChannel::Lts {
        let lts_only: Vec<String> = stable_entries
            .iter()
            .filter(|m| {
                let sup = m
                    .get("release_support_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                sup.contains("long term support") || sup.contains("lts")
            })
            .filter_map(|m| m.get("release_id").and_then(|v| v.as_str()).map(String::from))
            .collect();
        if lts_only.is_empty() {
            stable_entries
                .iter()
                .filter_map(|m| m.get("release_id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        } else {
            lts_only
        }
    } else {
        stable_entries
            .iter()
            .filter_map(|m| m.get("release_id").and_then(|v| v.as_str()).map(String::from))
            .collect()
    };

    candidates.sort_by(|a, b| compare_dotted_versions(b, a));
    candidates.into_iter().next().ok_or_else(|| {
        WebCrateError::Download("no stable MariaDB release found in REST API".into())
    })
}

pub fn parse_mariadb_files_json(json: &Value, series: &str) -> Result<ResolvedArtifact> {
    let releases = json
        .get("releases")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            WebCrateError::Download(format!(
                "unexpected MariaDB series payload for '{series}' (missing releases)"
            ))
        })?;

    let mut keys: Vec<&String> = releases.keys().collect();
    keys.sort_by(|a, b| compare_dotted_versions(b, a));

    for rel_key in keys {
        let Some(files) = releases[rel_key].get("files").and_then(|f| f.as_array()) else {
            continue;
        };
        if let Some(win_zip) = files.iter().find(|f| {
            f.get("file_name")
                .and_then(|n| n.as_str())
                .is_some_and(|n| {
                    let nl = n.to_ascii_lowercase();
                    nl.ends_with("-winx64.zip") && !nl.contains("debug")
                })
        }) {
            let filename = win_zip
                .get("file_name")
                .and_then(|n| n.as_str())
                .unwrap()
                .to_string();
            let download_url = win_zip
                .get("file_download_url")
                .and_then(|u| u.as_str())
                .map(String::from)
                .unwrap_or_else(|| {
                    format!("https://downloads.mariadb.org/rest-api/mariadb/{rel_key}/{filename}")
                });
            let folder_name = filename
                .strip_suffix(".zip")
                .unwrap_or(&filename)
                .to_string();
            return Ok(ResolvedArtifact {
                target: CatalogTarget::MariaDb,
                version: rel_key.clone(),
                folder_name,
                filename,
                download_url,
                archive_kind: ArchiveKind::Zip,
            });
        }
    }

    Err(WebCrateError::Download(format!(
        "no winx64.zip archive found for MariaDB series '{series}'"
    )))
}

async fn resolve_mailpit(
    client: &reqwest::Client,
    requested_version: Option<&str>,
) -> Result<ResolvedArtifact> {
    let url = match requested_version {
        Some(v) => {
            let tag = if v.starts_with('v') {
                v.to_string()
            } else {
                format!("v{v}")
            };
            format!("https://api.github.com/repos/axllent/mailpit/releases/tags/{tag}")
        }
        None => "https://api.github.com/repos/axllent/mailpit/releases/latest".to_string(),
    };
    let json = fetch_json(client, &url).await?;
    parse_github_release_json(&json, CatalogTarget::Mailpit, "mailpit", |name| {
        let nl = name.to_ascii_lowercase();
        nl.contains("windows") && nl.contains("amd64") && nl.ends_with(".zip")
    })
}

async fn resolve_garnet(
    client: &reqwest::Client,
    requested_version: Option<&str>,
) -> Result<ResolvedArtifact> {
    let url = match requested_version {
        Some(v) => {
            let tag = if v.starts_with('v') {
                v.to_string()
            } else {
                format!("v{v}")
            };
            format!("https://api.github.com/repos/microsoft/garnet/releases/tags/{tag}")
        }
        None => "https://api.github.com/repos/microsoft/garnet/releases/latest".to_string(),
    };
    let json = fetch_json(client, &url).await?;
    // Prefer readytorun win-x64 build, falling back to any win-x64 zip.
    parse_github_release_json(&json, CatalogTarget::Valkey, "garnet", |name| {
        let nl = name.to_ascii_lowercase();
        nl.contains("win-x64") && nl.contains("readytorun") && nl.ends_with(".zip")
    })
    .or_else(|_| {
        parse_github_release_json(&json, CatalogTarget::Valkey, "garnet", |name| {
            let nl = name.to_ascii_lowercase();
            nl.contains("win-x64") && nl.ends_with(".zip")
        })
    })
}

pub fn parse_github_release_json<F>(
    json: &Value,
    target: CatalogTarget,
    folder_prefix: &str,
    matcher: F,
) -> Result<ResolvedArtifact>
where
    F: Fn(&str) -> bool,
{
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            WebCrateError::Download(format!(
                "GitHub release response for '{target}' missing tag_name"
            ))
        })?;
    let version = tag.trim_start_matches('v').to_string();

    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            WebCrateError::Download(format!(
                "GitHub release response for '{target}' missing assets"
            ))
        })?;

    let asset = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()).is_some_and(&matcher))
        .ok_or_else(|| {
            WebCrateError::Download(format!(
                "no matching Windows zip asset found for '{target}' release {tag}"
            ))
        })?;

    let filename = asset
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap()
        .to_string();
    let download_url = asset
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .ok_or_else(|| {
            WebCrateError::Download(format!(
                "asset '{filename}' missing browser_download_url"
            ))
        })?
        .to_string();

    Ok(ResolvedArtifact {
        target,
        version: version.clone(),
        folder_name: format!("{folder_prefix}-{version}"),
        filename,
        download_url,
        archive_kind: ArchiveKind::Zip,
    })
}

async fn resolve_node(
    client: &reqwest::Client,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let json = fetch_json(client, "https://nodejs.org/dist/index.json").await?;
    parse_node_index_json(&json, requested_version, channel)
}

pub fn parse_node_index_json(
    json: &Value,
    requested_version: Option<&str>,
    channel: ReleaseChannel,
) -> Result<ResolvedArtifact> {
    let entries = json.as_array().ok_or_else(|| {
        WebCrateError::Download("unexpected Node.js index.json format (expected array)".into())
    })?;

    let chosen = match requested_version {
        Some(q) => {
            let q_clean = q.trim_start_matches('v');
            entries.iter().find(|e| {
                e.get("version")
                    .and_then(|v| v.as_str())
                    .is_some_and(|vs| vs.trim_start_matches('v').starts_with(q_clean))
            })
        }
        None => match channel {
            ReleaseChannel::Lts => entries.iter().find(|e| {
                e.get("lts")
                    .is_some_and(|l| l.is_string() || l.as_bool() == Some(true))
            }),
            ReleaseChannel::Latest => entries.first(),
        },
    }
    .ok_or_else(|| {
        WebCrateError::Download("no matching Node.js release found in index.json".into())
    })?;

    let raw_ver = chosen
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    let version = raw_ver.trim_start_matches('v').to_string();
    let filename = format!("node-{raw_ver}-win-x64.zip");

    Ok(ResolvedArtifact {
        target: CatalogTarget::Node,
        version: version.clone(),
        folder_name: format!("node-{version}-win-x64"),
        download_url: format!("https://nodejs.org/dist/{raw_ver}/{filename}"),
        filename,
        archive_kind: ArchiveKind::Zip,
    })
}

fn resolve_composer(requested_version: Option<&str>) -> ResolvedArtifact {
    let (version, folder_name, download_url) = match requested_version {
        Some(v) => (
            v.to_string(),
            format!("composer-{v}"),
            format!("https://getcomposer.org/download/{v}/composer.phar"),
        ),
        None => (
            "latest-stable".to_string(),
            "composer-latest".to_string(),
            "https://getcomposer.org/download/latest-stable/composer.phar".to_string(),
        ),
    };
    ResolvedArtifact {
        target: CatalogTarget::Composer,
        version,
        folder_name,
        filename: "composer.phar".to_string(),
        download_url,
        archive_kind: ArchiveKind::Phar,
    }
}

fn resolve_cacert() -> ResolvedArtifact {
    ResolvedArtifact {
        target: CatalogTarget::Cacert,
        version: "latest".to_string(),
        folder_name: "ssl".to_string(),
        filename: "cacert.pem".to_string(),
        download_url: "https://curl.se/ca/cacert.pem".to_string(),
        archive_kind: ArchiveKind::Pem,
    }
}

fn compare_dotted_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let pa: Vec<u32> = a.split('.').filter_map(|p| p.parse().ok()).collect();
    let pb: Vec<u32> = b.split('.').filter_map(|p| p.parse().ok()).collect();
    let max_len = pa.len().max(pb.len());
    for i in 0..max_len {
        let va = pa.get(i).copied().unwrap_or(0);
        let vb = pb.get(i).copied().unwrap_or(0);
        match va.cmp(&vb) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    a.cmp(b)
}
