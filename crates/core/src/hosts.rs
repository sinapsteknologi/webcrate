use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::error::{Result, WebCrateError};

pub const WINDOWS_HOSTS_PATH: &str = r"C:\Windows\System32\drivers\etc\hosts";
pub const BLOCK_START: &str = "# >>> WEBCRATE MANAGED HOSTS START";
pub const BLOCK_END: &str = "# <<< WEBCRATE MANAGED HOSTS END";

#[derive(Debug, Clone, Serialize)]
pub struct HostsStatus {
    pub hosts_path: String,
    pub present: Vec<String>,
    pub missing: Vec<String>,
    pub extra_managed: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub enum HostsSyncResult {
    Updated {
        added: usize,
        removed: usize,
        total: usize,
    },
    Unchanged {
        total: usize,
    },
}

pub fn check_hosts(hosts_path: &Path, domains: &[String]) -> Result<HostsStatus> {
    let raw = fs::read_to_string(hosts_path).unwrap_or_default();
    let desired: BTreeSet<String> = domains
        .iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();

    let (outside_domains, managed_domains) = parse_hosts_domains(&raw);
    let mut present = Vec::new();
    let mut missing = Vec::new();

    for d in &desired {
        if managed_domains.contains(d) || outside_domains.contains(d) {
            present.push(d.clone());
        } else {
            missing.push(d.clone());
        }
    }

    let extra_managed: Vec<String> = managed_domains.difference(&desired).cloned().collect();

    Ok(HostsStatus {
        hosts_path: hosts_path.to_string_lossy().to_string(),
        present,
        missing,
        extra_managed,
    })
}

/// Idempotently replaces only the WebCrate managed block inside `hosts_path`,
/// preserving all user-authored entries verbatim.
pub fn sync_hosts(hosts_path: &Path, domains: &[String]) -> Result<HostsSyncResult> {
    let raw = fs::read_to_string(hosts_path).unwrap_or_default();
    let desired: BTreeSet<String> = domains
        .iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();

    let (_outside_domains, current_managed) = parse_hosts_domains(&raw);
    let added = desired.difference(&current_managed).count();
    let removed = current_managed.difference(&desired).count();

    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let new_content = build_updated_hosts(&raw, &desired, newline);

    if new_content == raw {
        return Ok(HostsSyncResult::Unchanged {
            total: desired.len(),
        });
    }

    match fs::write(hosts_path, new_content.as_bytes()) {
        Ok(()) => Ok(HostsSyncResult::Updated {
            added,
            removed,
            total: desired.len(),
        }),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(WebCrateError::ElevationRequired {
                action: format!("updating hosts file ({})", hosts_path.display()),
                hint: "Re-run `webcrate hosts sync` from an Administrator terminal.".to_string(),
            })
        }
        Err(err) => Err(err.into()),
    }
}

fn parse_hosts_domains(raw: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut outside = BTreeSet::new();
    let mut managed = BTreeSet::new();
    let mut in_block = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == BLOCK_START {
            in_block = true;
            continue;
        }
        if trimmed == BLOCK_END {
            in_block = false;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Strip inline comments.
        let active = trimmed.split('#').next().unwrap_or("");
        let mut parts = active.split_whitespace();
        let Some(_ip) = parts.next() else { continue };
        for host in parts {
            let h = host.to_ascii_lowercase();
            if in_block {
                managed.insert(h);
            } else {
                outside.insert(h);
            }
        }
    }

    (outside, managed)
}

fn build_updated_hosts(raw: &str, desired: &BTreeSet<String>, newline: &str) -> String {
    let mut kept_lines: Vec<&str> = Vec::new();
    let mut in_block = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == BLOCK_START {
            in_block = true;
            continue;
        }
        if trimmed == BLOCK_END {
            in_block = false;
            continue;
        }
        if !in_block {
            kept_lines.push(line);
        }
    }

    // Trim trailing empty lines before appending our managed block cleanly.
    while kept_lines.last().is_some_and(|l| l.trim().is_empty()) {
        kept_lines.pop();
    }

    let mut out = kept_lines.join(newline);
    if !desired.is_empty() {
        if !out.is_empty() {
            out.push_str(newline);
            out.push_str(newline);
        }
        out.push_str(BLOCK_START);
        out.push_str(newline);
        for d in desired {
            out.push_str(&format!("127.0.0.1 {d}{newline}"));
        }
        out.push_str(BLOCK_END);
        out.push_str(newline);
    } else if !out.is_empty() {
        out.push_str(newline);
    }
    out
}
