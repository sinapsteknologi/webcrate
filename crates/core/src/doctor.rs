use std::net::ToSocketAddrs;
use std::path::Path;

use serde::Serialize;

use crate::config::WebCrateConfig;
use crate::error::Result;
use crate::hosts::{self, WINDOWS_HOSTS_PATH};
use crate::layout::WorkspaceLayout;
use crate::process::is_port_open;
use crate::scanner::{resolve_active, ToolKind};
use crate::shims;
use crate::tls;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorCheck {
    pub id: String,
    pub title: String,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_hint: Option<String>,
    pub fixed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn has_failures(&self) -> bool {
        self.checks.iter().any(|c| c.status == CheckStatus::Fail)
    }
}

pub fn run_doctor(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    apply_fixes: bool,
    path_env: &str,
) -> Result<DoctorReport> {
    let mut checks = Vec::new();

    // 1. Workspace directories & portable caches
    let required_dirs = [
        layout.lib_dir(),
        layout.etc_nginx_sites_dir(),
        layout.etc_php_dir(),
        layout.etc_mariadb_dir(),
        layout.etc_valkey_dir(),
        layout.etc_ssl_certs_dir(),
        layout.data_mariadb_dir(),
        layout.data_valkey_dir(),
        layout.data_mailpit_dir(),
        layout.data_composer_dir(),
        layout.data_npm_cache_dir(),
        layout.data_pnpm_dir(),
        layout.shims_dir(),
    ];
    let missing_dirs: Vec<_> = required_dirs.iter().filter(|d| !d.is_dir()).collect();
    if missing_dirs.is_empty() {
        checks.push(DoctorCheck {
            id: "workspace_dirs".into(),
            title: "Portable Workspace & Cache Directories".into(),
            status: CheckStatus::Ok,
            detail: "All portable directories and cache folders exist.".into(),
            fix_hint: None,
            fixed: false,
        });
    } else if apply_fixes {
        layout.ensure_directories()?;
        checks.push(DoctorCheck {
            id: "workspace_dirs".into(),
            title: "Portable Workspace & Cache Directories".into(),
            status: CheckStatus::Ok,
            detail: format!("Recreated {} missing directory(ies).", missing_dirs.len()),
            fix_hint: None,
            fixed: true,
        });
    } else {
        checks.push(DoctorCheck {
            id: "workspace_dirs".into(),
            title: "Portable Workspace & Cache Directories".into(),
            status: CheckStatus::Warn,
            detail: format!("{} directory(ies) missing.", missing_dirs.len()),
            fix_hint: Some("Run `webcrate doctor --fix` to create missing directories.".into()),
            fixed: false,
        });
    }

    // 2. Active binaries for enabled services
    let mut missing_bins = Vec::new();
    let enabled_tools = [
        (config.services.nginx.enabled, ToolKind::Nginx),
        (config.services.php.enabled, ToolKind::Php),
        (config.services.mariadb.enabled, ToolKind::MariaDb),
        (config.services.mailpit.enabled, ToolKind::Mailpit),
        (config.services.valkey.enabled, ToolKind::Valkey),
    ];
    for (enabled, tool) in enabled_tools {
        if enabled && resolve_active(layout, config, tool).is_err() {
            missing_bins.push(tool.as_str());
        }
    }
    if missing_bins.is_empty() {
        checks.push(DoctorCheck {
            id: "active_binaries".into(),
            title: "Active Drop-in Binaries".into(),
            status: CheckStatus::Ok,
            detail: "All enabled services have active binaries configured.".into(),
            fix_hint: None,
            fixed: false,
        });
    } else {
        checks.push(DoctorCheck {
            id: "active_binaries".into(),
            title: "Active Drop-in Binaries".into(),
            status: CheckStatus::Warn,
            detail: format!("Missing active binary for: {}", missing_bins.join(", ")),
            fix_hint: Some("Extract binaries into lib/<tool>/<version>/ and run `webcrate use <tool> <version>`.".into()),
            fixed: false,
        });
    }

    // 3. Windows Defender exclusion check
    checks.push(check_defender_exclusion(layout.root()));

    // 4. IPv4 / IPv6 localhost resolution
    checks.push(check_localhost_resolution());

    // 5. Port availability check
    checks.push(check_ports(config));

    // 6. SSL CA bundle + Local Root CA trust
    let cacert_exists = layout.etc_ssl_dir().join("cacert.pem").is_file();
    let mut local_ca_exists = layout.ca_cert_file().is_file();
    let mut ca_fixed = false;
    if !local_ca_exists && apply_fixes {
        if tls::ensure_ca(layout, config).is_ok() {
            local_ca_exists = true;
            ca_fixed = true;
        }
    }
    let trusted = local_ca_exists && tls::is_ca_trusted_windows(&config.tls.ca_common_name);
    let ssl_status = if local_ca_exists && trusted && cacert_exists {
        CheckStatus::Ok
    } else {
        CheckStatus::Warn
    };
    let mut ssl_notes = Vec::new();
    ssl_notes.push(if cacert_exists {
        "cacert.pem: present"
    } else {
        "cacert.pem: missing (outbound PHP cURL/HTTPS may fail without it)"
    });
    ssl_notes.push(if local_ca_exists {
        if trusted {
            "Local Root CA: present & trusted"
        } else {
            "Local Root CA: present (not yet trusted in Windows Root store)"
        }
    } else {
        "Local Root CA: not generated yet"
    });
    let ssl_hint = if !local_ca_exists {
        Some("Run `webcrate tls init` or `webcrate doctor --fix`.".into())
    } else if !trusted {
        Some("Run `webcrate tls trust` to trust the Local Root CA for browser HTTPS.".into())
    } else if !cacert_exists {
        Some("Download Mozilla cacert.pem into etc/ssl/cacert.pem and run `webcrate config render`.".into())
    } else {
        None
    };
    checks.push(DoctorCheck {
        id: "ssl_ca".into(),
        title: "SSL / TLS & CA Certificates".into(),
        status: ssl_status,
        detail: ssl_notes.join("; "),
        fix_hint: ssl_hint,
        fixed: ca_fixed,
    });

    // 7. Hosts file sync
    let domains: Vec<String> = config.sites.iter().map(|s| s.domain.clone()).collect();
    if domains.is_empty() {
        checks.push(DoctorCheck {
            id: "hosts_sync".into(),
            title: "Windows Hosts File".into(),
            status: CheckStatus::Ok,
            detail: "No sites configured yet.".into(),
            fix_hint: None,
            fixed: false,
        });
    } else {
        let hs = hosts::check_hosts(Path::new(WINDOWS_HOSTS_PATH), &domains)?;
        if hs.missing.is_empty() {
            checks.push(DoctorCheck {
                id: "hosts_sync".into(),
                title: "Windows Hosts File".into(),
                status: CheckStatus::Ok,
                detail: format!("All {} site domain(s) resolve in hosts.", hs.present.len()),
                fix_hint: None,
                fixed: false,
            });
        } else {
            checks.push(DoctorCheck {
                id: "hosts_sync".into(),
                title: "Windows Hosts File".into(),
                status: CheckStatus::Warn,
                detail: format!("Missing hosts entries: {}", hs.missing.join(", ")),
                fix_hint: Some("Run `webcrate hosts sync` from an Administrator terminal.".into()),
                fixed: false,
            });
        }
    }

    // 8. Shims & PATH conflict check
    let mut shims_fixed = false;
    if apply_fixes {
        let _ = shims::sync_shims(layout, config, false, path_env);
        shims_fixed = true;
    }
    let shims_on_path = shims::path_contains_dir(path_env, &layout.shims_dir());
    let resolutions = shims::check_cli_resolution(layout, path_env);
    let summary = resolutions
        .iter()
        .filter(|r| matches!(r.command.as_str(), "php" | "composer" | "laravel" | "node" | "npm"))
        .map(|r| format!("{}={}", r.command, r.source))
        .collect::<Vec<_>>()
        .join(", ");
    checks.push(DoctorCheck {
        id: "shims_and_path".into(),
        title: "CLI Shims & PATH Resolution".into(),
        status: if shims_on_path {
            CheckStatus::Ok
        } else {
            CheckStatus::Warn
        },
        detail: if shims_on_path {
            format!("shims/ is on PATH ({summary})")
        } else {
            format!("shims/ is not on current PATH ({summary})")
        },
        fix_hint: if shims_on_path {
            None
        } else {
            Some("Run `webcrate shims sync` then `webcrate env --shell cmd` (or call shims\\activate.cmd / activate.ps1).".into())
        },
        fixed: shims_fixed,
    });

    Ok(DoctorReport { checks })
}

#[cfg(windows)]
fn check_defender_exclusion(root: &Path) -> DoctorCheck {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use crate::process::runner::CREATE_NO_WINDOW;

    let root_norm = root
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "(Get-MpPreference).ExclusionPath",
    ])
    .creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let matched = stdout.lines().any(|line| {
                let l = line
                    .trim()
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_ascii_lowercase();
                !l.is_empty() && (root_norm == l || root_norm.starts_with(&format!("{l}\\")))
            });
            if matched {
                DoctorCheck {
                    id: "defender_exclusion".into(),
                    title: "Windows Defender Exclusion".into(),
                    status: CheckStatus::Ok,
                    detail: format!("{} is excluded from Windows Defender scanning.", root.display()),
                    fix_hint: None,
                    fixed: false,
                }
            } else {
                DoctorCheck {
                    id: "defender_exclusion".into(),
                    title: "Windows Defender Exclusion".into(),
                    status: CheckStatus::Warn,
                    detail: format!("{} is not in Windows Defender exclusions (PHP/Composer/node_modules will be slower).", root.display()),
                    fix_hint: Some(format!(
                        "Run as Administrator: Add-MpPreference -ExclusionPath \"{}\"",
                        root.display()
                    )),
                    fixed: false,
                }
            }
        }
        _ => DoctorCheck {
            id: "defender_exclusion".into(),
            title: "Windows Defender Exclusion".into(),
            status: CheckStatus::Warn,
            detail: "Could not query Windows Defender exclusions (may require Administrator privileges).".into(),
            fix_hint: Some(format!(
                "Run as Administrator: Add-MpPreference -ExclusionPath \"{}\"",
                root.display()
            )),
            fixed: false,
        },
    }
}

#[cfg(not(windows))]
fn check_defender_exclusion(_root: &Path) -> DoctorCheck {
    DoctorCheck {
        id: "defender_exclusion".into(),
        title: "Windows Defender Exclusion".into(),
        status: CheckStatus::Ok,
        detail: "Not applicable on non-Windows platform.".into(),
        fix_hint: None,
        fixed: false,
    }
}

fn check_localhost_resolution() -> DoctorCheck {
    let addrs: Vec<_> = ("localhost", 80)
        .to_socket_addrs()
        .map(|it| it.map(|a| a.ip()).collect())
        .unwrap_or_default();
    let has_v4 = addrs.iter().any(|ip| ip.is_ipv4());
    let has_v6 = addrs.iter().any(|ip| ip.is_ipv6());
    let v6_first = addrs.first().is_some_and(|ip| ip.is_ipv6());

    if v6_first && has_v4 {
        DoctorCheck {
            id: "ipv4_ipv6_localhost".into(),
            title: "IPv4 / IPv6 Loopback Resolution".into(),
            status: CheckStatus::Warn,
            detail: "localhost resolves to IPv6 (::1) before IPv4 (127.0.0.1). Prefer 127.0.0.1 in .env (WebCrate binds services to 127.0.0.1).".into(),
            fix_hint: Some("Use DB_HOST=127.0.0.1 and REDIS_HOST=127.0.0.1 in Laravel/WordPress configs to avoid 1s IPv6 timeouts.".into()),
            fixed: false,
        }
    } else if has_v4 {
        let extra = if has_v6 { " (IPv6 also present)" } else { "" };
        DoctorCheck {
            id: "ipv4_ipv6_localhost".into(),
            title: "IPv4 / IPv6 Loopback Resolution".into(),
            status: CheckStatus::Ok,
            detail: format!("localhost resolves to IPv4 first{extra}."),
            fix_hint: None,
            fixed: false,
        }
    } else {
        DoctorCheck {
            id: "ipv4_ipv6_localhost".into(),
            title: "IPv4 / IPv6 Loopback Resolution".into(),
            status: CheckStatus::Warn,
            detail: "localhost did not resolve to 127.0.0.1.".into(),
            fix_hint: Some("Ensure `127.0.0.1 localhost` exists in C:\\Windows\\System32\\drivers\\etc\\hosts.".into()),
            fixed: false,
        }
    }
}

fn check_ports(config: &WebCrateConfig) -> DoctorCheck {
    let mut checks = Vec::new();
    if config.services.nginx.enabled {
        checks.push(("nginx-http", "127.0.0.1", config.services.nginx.http_port));
    }
    if config.services.php.enabled {
        checks.push((
            "php-cgi-0",
            config.services.php.fastcgi_host.as_str(),
            config.services.php.fastcgi_base_port,
        ));
    }
    if config.services.mariadb.enabled {
        checks.push((
            "mariadb",
            config.services.mariadb.host.as_str(),
            config.services.mariadb.port,
        ));
    }
    if config.services.mailpit.enabled {
        checks.push((
            "mailpit-smtp",
            config.services.mailpit.host.as_str(),
            config.services.mailpit.smtp_port,
        ));
    }
    if config.services.valkey.enabled {
        checks.push((
            "valkey",
            config.services.valkey.host.as_str(),
            config.services.valkey.port,
        ));
    }

    let occupied: Vec<String> = checks
        .into_iter()
        .filter(|(_, host, port)| is_port_open(host, *port))
        .map(|(name, _, port)| format!("{name}:{port}"))
        .collect();

    if occupied.is_empty() {
        DoctorCheck {
            id: "port_conflicts".into(),
            title: "Service Ports".into(),
            status: CheckStatus::Ok,
            detail: "All configured service ports are free.".into(),
            fix_hint: None,
            fixed: false,
        }
    } else {
        DoctorCheck {
            id: "port_conflicts".into(),
            title: "Service Ports".into(),
            status: CheckStatus::Warn,
            detail: format!("Ports currently in use: {}", occupied.join(", ")),
            fix_hint: Some("Normal if WebCrate daemon is already running; otherwise stop conflicting services or adjust ports in webcrate.toml.".into()),
            fixed: false,
        }
    }
}
