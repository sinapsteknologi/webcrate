use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Nginx,
    Php,
    MariaDb,
    Mailpit,
    Valkey,
    Node,
    Composer,
}

impl ToolKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolKind::Nginx => "nginx",
            ToolKind::Php => "php",
            ToolKind::MariaDb => "mariadb",
            ToolKind::Mailpit => "mailpit",
            ToolKind::Valkey => "valkey",
            ToolKind::Node => "node",
            ToolKind::Composer => "composer",
        }
    }

    pub fn all() -> &'static [ToolKind] {
        &[
            ToolKind::Nginx,
            ToolKind::Php,
            ToolKind::MariaDb,
            ToolKind::Mailpit,
            ToolKind::Valkey,
            ToolKind::Node,
            ToolKind::Composer,
        ]
    }
}

impl fmt::Display for ToolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ToolKind {
    type Err = WebCrateError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "nginx" => Ok(ToolKind::Nginx),
            "php" => Ok(ToolKind::Php),
            "mariadb" | "mysql" => Ok(ToolKind::MariaDb),
            "mailpit" => Ok(ToolKind::Mailpit),
            "valkey" | "garnet" | "redis" => Ok(ToolKind::Valkey),
            "node" | "nodejs" => Ok(ToolKind::Node),
            "composer" => Ok(ToolKind::Composer),
            other => Err(WebCrateError::ToolNotFound {
                tool: other.to_string(),
                query: String::new(),
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledBinary {
    pub tool: ToolKind,
    /// Folder name directly under `lib/<tool>/`.
    pub id: String,
    /// Best-effort parsed version string from folder name.
    pub version: Option<String>,
    /// Actual installation root directory (handles single nested wrapper directories).
    pub install_dir: PathBuf,
    /// Primary executable path.
    pub executable: PathBuf,
    /// Auxiliary binaries keyed by role (e.g. "php-cgi", "install_db", "admin").
    pub aux_binaries: BTreeMap<String, PathBuf>,
    /// Optional variant tag (e.g. "NTS" or "TS" for PHP).
    pub variant: Option<String>,
    /// Whether this entry matches `config.active` for its tool.
    pub active: bool,
}

pub fn scan_all(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
) -> Result<BTreeMap<ToolKind, Vec<InstalledBinary>>> {
    let mut map = BTreeMap::new();
    for &tool in ToolKind::all() {
        map.insert(tool, scan_tool(layout, config, tool)?);
    }
    Ok(map)
}

pub fn scan_tool(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    tool: ToolKind,
) -> Result<Vec<InstalledBinary>> {
    let tool_dir = layout.lib_tool_dir(tool.as_str());
    if !tool_dir.is_dir() {
        return Ok(Vec::new());
    }

    let active_id = config.active.get(tool.as_str());
    let mut found = Vec::new();

    for entry in fs::read_dir(&tool_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let id = match path.file_name().and_then(|n| n.to_str()) {
            Some(name) if !name.starts_with('.') => name.to_string(),
            _ => continue,
        };

        if let Some(bin) = inspect_candidate(tool, &id, &path, active_id) {
            found.push(bin);
        }
    }

    // Sort newest-looking IDs first (descending lexicographical is good for semver-ish names).
    found.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(found)
}

pub fn resolve_active(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    tool: ToolKind,
) -> Result<InstalledBinary> {
    let installed = scan_tool(layout, config, tool)?;
    let active_id = config.active.get(tool.as_str());

    if let Some(id) = active_id {
        if let Some(bin) = installed.into_iter().find(|b| b.id == id) {
            return Ok(bin);
        }
        return Err(WebCrateError::ToolNotFound {
            tool: tool.as_str().to_string(),
            query: id.to_string(),
        });
    }

    Err(WebCrateError::BinaryMissing {
        tool: tool.as_str().to_string(),
        detail: format!(
            "no active version configured for '{}'. Run `webcrate use {} <version>`.",
            tool.as_str(),
            tool.as_str()
        ),
    })
}

pub fn select_version(
    layout: &WorkspaceLayout,
    config: &mut WebCrateConfig,
    tool: ToolKind,
    query: &str,
) -> Result<InstalledBinary> {
    let installed = scan_tool(layout, config, tool)?;
    let q = query.trim();
    if q.is_empty() {
        return Err(WebCrateError::ToolNotFound {
            tool: tool.as_str().to_string(),
            query: query.to_string(),
        });
    }

    // 1. Exact ID match
    let chosen = if let Some(exact) = installed.iter().find(|b| b.id.eq_ignore_ascii_case(q)) {
        exact.clone()
    } else {
        let ql = q.to_ascii_lowercase();
        let mut matches: Vec<InstalledBinary> = installed
            .into_iter()
            .filter(|b| {
                let id_l = b.id.to_ascii_lowercase();
                let ver_l = b
                    .version
                    .as_deref()
                    .map(|v| v.to_ascii_lowercase())
                    .unwrap_or_default();
                id_l.starts_with(&ql) || id_l.contains(&ql) || ver_l.starts_with(&ql)
            })
            .collect();

        match matches.len() {
            0 => {
                return Err(WebCrateError::ToolNotFound {
                    tool: tool.as_str().to_string(),
                    query: q.to_string(),
                });
            }
            1 => matches.remove(0),
            _ => {
                let list = matches
                    .iter()
                    .map(|m| m.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(WebCrateError::AmbiguousVersion {
                    tool: tool.as_str().to_string(),
                    query: q.to_string(),
                    matches: list,
                });
            }
        }
    };

    config
        .active
        .set(tool.as_str(), Some(chosen.id.clone()));
    if tool == ToolKind::Valkey {
        config.services.valkey.enabled = true;
    }
    layout.save_config(config)?;

    let mut result = chosen;
    result.active = true;
    Ok(result)
}

fn inspect_candidate(
    tool: ToolKind,
    id: &str,
    dir: &Path,
    active_id: Option<&str>,
) -> Option<InstalledBinary> {
    let candidates = candidate_install_roots(dir);
    for root in candidates {
        if let Some((executable, aux_binaries)) = detect_binaries(tool, &root) {
            let version = parse_version_from_id(id);
            let variant = match tool {
                ToolKind::Php => detect_php_variant(id, &root),
                ToolKind::Valkey => detect_valkey_variant(&executable),
                _ => None,
            };
            let active = active_id.is_some_and(|a| a == id);
            return Some(InstalledBinary {
                tool,
                id: id.to_string(),
                version,
                install_dir: root,
                executable,
                aux_binaries,
                variant,
                active,
            });
        }
    }
    None
}

/// Checks `dir` itself and, to handle zip archives with a single wrapper folder,
/// checks one level of subdirectories inside `dir`.
fn candidate_install_roots(dir: &Path) -> Vec<PathBuf> {
    let mut roots = vec![dir.to_path_buf()];
    if let Ok(entries) = fs::read_dir(dir) {
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        // Only unwrap when there is a single nested folder or a few top-level dirs.
        if subdirs.len() == 1 {
            roots.extend(subdirs);
        }
    }
    roots
}

fn detect_binaries(
    tool: ToolKind,
    root: &Path,
) -> Option<(PathBuf, BTreeMap<String, PathBuf>)> {
    let mut aux = BTreeMap::new();
    match tool {
        ToolKind::Nginx => {
            let exe = find_first_existing(root, &["nginx.exe"])?;
            Some((exe, aux))
        }
        ToolKind::Php => {
            let php = find_first_existing(root, &["php.exe"])?;
            if let Some(cgi) = find_first_existing(root, &["php-cgi.exe"]) {
                aux.insert("php-cgi".to_string(), cgi);
            }
            aux.insert("php".to_string(), php.clone());
            Some((php, aux))
        }
        ToolKind::MariaDb => {
            let server = find_first_existing(
                root,
                &[
                    "bin/mariadbd.exe",
                    "bin/mysqld.exe",
                    "mariadbd.exe",
                    "mysqld.exe",
                ],
            )?;
            aux.insert("server".to_string(), server.clone());
            if let Some(install_db) = find_first_existing(
                root,
                &[
                    "bin/mariadb-install-db.exe",
                    "bin/mysql_install_db.exe",
                    "mariadb-install-db.exe",
                    "mysql_install_db.exe",
                ],
            ) {
                aux.insert("install_db".to_string(), install_db);
            }
            if let Some(admin) = find_first_existing(
                root,
                &[
                    "bin/mariadb-admin.exe",
                    "bin/mysqladmin.exe",
                    "mariadb-admin.exe",
                    "mysqladmin.exe",
                ],
            ) {
                aux.insert("admin".to_string(), admin);
            }
            if let Some(client) = find_first_existing(
                root,
                &[
                    "bin/mariadb.exe",
                    "bin/mysql.exe",
                    "mariadb.exe",
                    "mysql.exe",
                ],
            ) {
                aux.insert("client".to_string(), client);
            }
            Some((server, aux))
        }
        ToolKind::Mailpit => {
            let exe = find_first_existing(root, &["mailpit.exe"])?;
            Some((exe, aux))
        }
        ToolKind::Valkey => {
            let exe = find_first_existing(
                root,
                &[
                    "valkey-server.exe",
                    "bin/valkey-server.exe",
                    "GarnetServer.exe",
                    "garnet-server.exe",
                    "redis-server.exe",
                    "bin/redis-server.exe",
                ],
            )?;
            if let Some(cli) = find_first_existing(
                root,
                &[
                    "valkey-cli.exe",
                    "bin/valkey-cli.exe",
                    "redis-cli.exe",
                    "bin/redis-cli.exe",
                ],
            ) {
                aux.insert("cli".to_string(), cli);
            }
            Some((exe, aux))
        }
        ToolKind::Node => {
            let exe = find_first_existing(root, &["node.exe", "bin/node.exe"])?;
            if let Some(npm) = find_first_existing(root, &["npm.cmd", "npm"]) {
                aux.insert("npm".to_string(), npm);
            }
            if let Some(npx) = find_first_existing(root, &["npx.cmd", "npx"]) {
                aux.insert("npx".to_string(), npx);
            }
            if let Some(pnpm) = find_first_existing(root, &["pnpm.cmd", "pnpm"]) {
                aux.insert("pnpm".to_string(), pnpm);
            }
            if let Some(corepack) = find_first_existing(root, &["corepack.cmd", "corepack"]) {
                aux.insert("corepack".to_string(), corepack);
            }
            Some((exe, aux))
        }
        ToolKind::Composer => {
            let exe = find_first_existing(
                root,
                &["composer.phar", "composer.bat", "composer.exe"],
            )?;
            Some((exe, aux))
        }
    }
}

fn find_first_existing(root: &Path, rel_candidates: &[&str]) -> Option<PathBuf> {
    for rel in rel_candidates {
        let p = root.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn detect_valkey_variant(executable: &Path) -> Option<String> {
    let name = executable
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if name.contains("garnet") {
        Some("Garnet".to_string())
    } else if name.contains("valkey") {
        Some("Valkey".to_string())
    } else if name.contains("redis") {
        Some("Redis".to_string())
    } else {
        None
    }
}

fn detect_php_variant(id: &str, root: &Path) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    if lower.contains("-nts") || lower.contains("_nts") {
        return Some("NTS".to_string());
    }
    // Check for php8ts.dll / php7ts.dll indicating Thread Safe build.
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                let nl = name.to_ascii_lowercase();
                if nl.starts_with("php") && nl.ends_with("ts.dll") {
                    return Some("TS".to_string());
                }
            }
        }
    }
    Some("NTS".to_string())
}

/// Extracts the first dotted numeric version token (e.g. `8.4.7`, `11.4.4`, `1.26.2`) from an ID.
pub fn parse_version_from_id(id: &str) -> Option<String> {
    let mut best = String::new();
    let bytes = id.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut has_dot = false;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                if bytes[i] == b'.' {
                    has_dot = true;
                }
                i += 1;
            }
            let candidate = id[start..i].trim_end_matches('.');
            if has_dot && candidate.len() > best.len() {
                best = candidate.to_string();
                break;
            }
        } else {
            i += 1;
        }
    }
    if best.is_empty() {
        None
    } else {
        Some(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_from_folder_names() {
        assert_eq!(
            parse_version_from_id("php-8.4.7-nts-Win32-vs17-x64").as_deref(),
            Some("8.4.7")
        );
        assert_eq!(
            parse_version_from_id("nginx-1.26.2").as_deref(),
            Some("1.26.2")
        );
        assert_eq!(
            parse_version_from_id("mariadb-11.4.4-winx64").as_deref(),
            Some("11.4.4")
        );
        assert_eq!(
            parse_version_from_id("mailpit-windows-amd64").as_deref(),
            None
        );
    }
}
