use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::WebCrateConfig;
use crate::error::Result;
use crate::layout::WorkspaceLayout;
use crate::scanner::{resolve_active, ToolKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Cmd,
    PowerShell,
    Bash,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ShimStatus {
    Generated {
        shim_path: PathBuf,
        target: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        shadowed_system: Option<PathBuf>,
    },
    SkippedSystemExists {
        system_path: PathBuf,
    },
    Inactive {
        #[serde(skip_serializing_if = "Option::is_none")]
        system_path: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ShimReportEntry {
    pub name: String,
    pub status: ShimStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShimSyncReport {
    pub entries: Vec<ShimReportEntry>,
    pub activate_cmd: PathBuf,
    pub activate_ps1: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvExportPlan {
    pub path_additions: Vec<PathBuf>,
    pub env_vars: Vec<(String, String)>,
}

impl EnvExportPlan {
    pub fn render_shell_script(&self, shell: ShellKind) -> String {
        let mut lines = Vec::new();
        match shell {
            ShellKind::Cmd => {
                if !self.path_additions.is_empty() {
                    let joined = self
                        .path_additions
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join(";");
                    lines.push(format!("set \"PATH={joined};%PATH%\""));
                }
                for (k, v) in &self.env_vars {
                    lines.push(format!("set \"{k}={v}\""));
                }
            }
            ShellKind::PowerShell => {
                if !self.path_additions.is_empty() {
                    let joined = self
                        .path_additions
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join(";");
                    lines.push(format!("$env:PATH = \"{joined};$env:PATH\""));
                }
                for (k, v) in &self.env_vars {
                    lines.push(format!("$env:{k} = \"{v}\""));
                }
            }
            ShellKind::Bash => {
                if !self.path_additions.is_empty() {
                    let joined = self
                        .path_additions
                        .iter()
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .collect::<Vec<_>>()
                        .join(":");
                    lines.push(format!("export PATH=\"{joined}:$PATH\""));
                }
                for (k, v) in &self.env_vars {
                    lines.push(format!("export {k}=\"{v}\""));
                }
            }
        }
        lines.join("\n")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CliResolution {
    pub command: String,
    pub resolved_path: Option<PathBuf>,
    pub source: String, // "webcrate", "system", or "missing"
}

/// Synchronizes CLI shims inside `<root>/shims/` while respecting existing system
/// binaries (such as `composer`, `npm`, `npx`, `pnpm`) unless `force` is true.
pub fn sync_shims(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    force: bool,
    path_env: &str,
) -> Result<ShimSyncReport> {
    let shims_dir = layout.shims_dir();
    fs::create_dir_all(&shims_dir)?;

    let php_bin = resolve_active(layout, config, ToolKind::Php).ok();
    let composer_bin = resolve_active(layout, config, ToolKind::Composer).ok();
    let node_bin = resolve_active(layout, config, ToolKind::Node).ok();
    let mariadb_bin = resolve_active(layout, config, ToolKind::MariaDb).ok();
    let valkey_bin = resolve_active(layout, config, ToolKind::Valkey).ok();

    let php_cli_ini = layout.etc_php_dir().join("php-cli.ini");
    let my_ini = layout.etc_mariadb_dir().join("my.ini");

    let mut entries = Vec::new();

    // Helper closure to evaluate conflict policy and write or remove shim.
    let mut process_shim = |name: &str, spec: Option<(PathBuf, String)>| -> Result<()> {
        let shim_path = shims_dir.join(format!("{name}.cmd"));
        let system_path = find_on_path_excluding(&[name], &shims_dir, path_env);
        let respect = config
            .shims
            .respect_existing
            .iter()
            .any(|r| r.eq_ignore_ascii_case(name));

        if let Some(sys) = &system_path {
            if respect && !force {
                if shim_path.exists() {
                    let _ = fs::remove_file(&shim_path);
                }
                entries.push(ShimReportEntry {
                    name: name.to_string(),
                    status: ShimStatus::SkippedSystemExists {
                        system_path: sys.clone(),
                    },
                });
                return Ok(());
            }
        }

        if let Some((target, body)) = spec {
            fs::write(&shim_path, body)?;
            entries.push(ShimReportEntry {
                name: name.to_string(),
                status: ShimStatus::Generated {
                    shim_path,
                    target,
                    shadowed_system: system_path,
                },
            });
        } else {
            if shim_path.exists() {
                let _ = fs::remove_file(&shim_path);
            }
            entries.push(ShimReportEntry {
                name: name.to_string(),
                status: ShimStatus::Inactive { system_path },
            });
        }
        Ok(())
    };

    // php
    let php_spec = php_bin.as_ref().map(|b| {
        let body = format!(
            "@echo off\r\n\"{}\" -c \"{}\" %*\r\n",
            b.executable.display(),
            php_cli_ini.display()
        );
        (b.executable.clone(), body)
    });
    process_shim("php", php_spec)?;

    // php-cgi
    let php_cgi_spec = php_bin
        .as_ref()
        .and_then(|b| b.aux_binaries.get("php-cgi"))
        .map(|cgi| {
            let php_ini = layout.etc_php_dir().join("php.ini");
            let body = format!(
                "@echo off\r\n\"{}\" -c \"{}\" %*\r\n",
                cgi.display(),
                php_ini.display()
            );
            (cgi.clone(), body)
        });
    process_shim("php-cgi", php_cgi_spec)?;

    // composer
    let composer_spec = composer_bin.as_ref().and_then(|cb| {
        let ext = cb
            .executable
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let cache_lines = if config.shims.portable_caches {
            format!(
                "set \"COMPOSER_HOME={}\"\r\nset \"COMPOSER_CACHE_DIR={}\"\r\n",
                layout.data_composer_dir().display(),
                layout.data_composer_dir().join("cache").display()
            )
        } else {
            String::new()
        };
        if ext == "phar" {
            let php = php_bin.as_ref()?;
            let body = format!(
                "@echo off\r\n{cache_lines}\"{}\" -c \"{}\" \"{}\" %*\r\n",
                php.executable.display(),
                php_cli_ini.display(),
                cb.executable.display()
            );
            Some((cb.executable.clone(), body))
        } else {
            let body = format!(
                "@echo off\r\n{cache_lines}\"{}\" %*\r\n",
                cb.executable.display()
            );
            Some((cb.executable.clone(), body))
        }
    });
    process_shim("composer", composer_spec)?;

    // node
    let node_spec = node_bin.as_ref().map(|b| {
        let body = format!("@echo off\r\n\"{}\" %*\r\n", b.executable.display());
        (b.executable.clone(), body)
    });
    process_shim("node", node_spec)?;

    // npm
    let npm_spec = node_bin.as_ref().and_then(|b| {
        let npm = b.aux_binaries.get("npm")?;
        let cache_line = if config.shims.portable_caches {
            format!(
                "set \"NPM_CONFIG_CACHE={}\"\r\n",
                layout.data_npm_cache_dir().display()
            )
        } else {
            String::new()
        };
        let body = format!(
            "@echo off\r\nset \"PATH={};%PATH%\"\r\n{cache_line}call \"{}\" %*\r\n",
            b.install_dir.display(),
            npm.display()
        );
        Some((npm.clone(), body))
    });
    process_shim("npm", npm_spec)?;

    // npx
    let npx_spec = node_bin.as_ref().and_then(|b| {
        let npx = b.aux_binaries.get("npx")?;
        let cache_line = if config.shims.portable_caches {
            format!(
                "set \"NPM_CONFIG_CACHE={}\"\r\n",
                layout.data_npm_cache_dir().display()
            )
        } else {
            String::new()
        };
        let body = format!(
            "@echo off\r\nset \"PATH={};%PATH%\"\r\n{cache_line}call \"{}\" %*\r\n",
            b.install_dir.display(),
            npx.display()
        );
        Some((npx.clone(), body))
    });
    process_shim("npx", npx_spec)?;

    // pnpm
    let pnpm_spec = node_bin.as_ref().and_then(|b| {
        let cache_lines = if config.shims.portable_caches {
            format!(
                "set \"PNPM_HOME={}\"\r\nset \"PNPM_STORE_DIR={}\"\r\n",
                layout.data_pnpm_dir().display(),
                layout.data_pnpm_dir().join("store").display()
            )
        } else {
            String::new()
        };
        if let Some(pnpm) = b.aux_binaries.get("pnpm") {
            let body = format!(
                "@echo off\r\nset \"PATH={};%PATH%\"\r\n{cache_lines}call \"{}\" %*\r\n",
                b.install_dir.display(),
                pnpm.display()
            );
            Some((pnpm.clone(), body))
        } else if let Some(corepack) = b.aux_binaries.get("corepack") {
            let body = format!(
                "@echo off\r\nset \"PATH={};%PATH%\"\r\n{cache_lines}call \"{}\" pnpm %*\r\n",
                b.install_dir.display(),
                corepack.display()
            );
            Some((corepack.clone(), body))
        } else {
            None
        }
    });
    process_shim("pnpm", pnpm_spec)?;

    // mariadb
    let mariadb_spec = mariadb_bin
        .as_ref()
        .and_then(|b| b.aux_binaries.get("client"))
        .map(|client| {
            let body = format!(
                "@echo off\r\n\"{}\" --defaults-file=\"{}\" %*\r\n",
                client.display(),
                my_ini.display()
            );
            (client.clone(), body)
        });
    process_shim("mariadb", mariadb_spec)?;

    // valkey-cli
    let valkey_cli_spec = valkey_bin
        .as_ref()
        .and_then(|b| b.aux_binaries.get("cli"))
        .map(|cli| {
            let body = format!(
                "@echo off\r\n\"{}\" -h {} -p {} %*\r\n",
                cli.display(),
                config.services.valkey.host,
                config.services.valkey.port
            );
            (cli.clone(), body)
        });
    process_shim("valkey-cli", valkey_cli_spec)?;

    // Generate webcrate.cmd shim pointing to the deployed executable (or current webcrate binary).
    let root_exe = layout.root().join("webcrate.exe");
    let bin_exe = layout.root().join("bin").join("webcrate.exe");
    let current_webcrate = std::env::current_exe().ok().filter(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("webcrate"))
    });
    let webcrate_exe = if root_exe.is_file() {
        Some(root_exe)
    } else if bin_exe.is_file() {
        Some(bin_exe)
    } else {
        current_webcrate
    };
    if let Some(exe) = webcrate_exe {
        let shim_path = shims_dir.join("webcrate.cmd");
        let body = format!(
            "@echo off\r\nset \"WEBCRATE_ROOT={}\"\r\n\"{}\" %*\r\n",
            layout.root().display(),
            exe.display()
        );
        fs::write(&shim_path, body)?;
        entries.push(ShimReportEntry {
            name: "webcrate".to_string(),
            status: ShimStatus::Generated {
                shim_path,
                target: exe,
                shadowed_system: None,
            },
        });
    }

    // Generate activate.cmd and activate.ps1 helper scripts.
    let plan = build_env_plan(layout, config, path_env, false);
    let activate_cmd = shims_dir.join("activate.cmd");
    let activate_ps1 = shims_dir.join("activate.ps1");
    fs::write(
        &activate_cmd,
        format!(
            "@echo off\r\n{}\r\n",
            plan.render_shell_script(ShellKind::Cmd)
                .replace('\n', "\r\n")
        ),
    )?;
    fs::write(
        &activate_ps1,
        format!("{}\n", plan.render_shell_script(ShellKind::PowerShell)),
    )?;

    Ok(ShimSyncReport {
        entries,
        activate_cmd,
        activate_ps1,
    })
}

/// Computes the shell PATH additions and portable cache environment variables.
///
/// Important conflict-avoidance rule: `COMPOSER_HOME`, `NPM_CONFIG_CACHE`, and
/// `PNPM_HOME` are only exported when the matching WebCrate shim is active (or
/// `force_portable_caches` is true), so existing global Composer/npm setups
/// (such as `laravel new` in `%APPDATA%\Composer\vendor\bin`) keep working.
pub fn build_env_plan(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    path_env: &str,
    force_portable_caches: bool,
) -> EnvExportPlan {
    let shims_dir = layout.shims_dir();
    let mut path_additions = Vec::new();
    let mut env_vars = vec![(
        "WEBCRATE_ROOT".to_string(),
        layout.root().to_string_lossy().to_string(),
    )];

    let mut push_if_missing = |dir: PathBuf| {
        if !path_contains_dir(path_env, &dir)
            && !path_additions.iter().any(|p: &PathBuf| same_dir(p, &dir))
        {
            path_additions.push(dir);
        }
    };

    push_if_missing(shims_dir.clone());

    let composer_shimmed = shims_dir.join("composer.cmd").is_file();
    let npm_shimmed = shims_dir.join("npm.cmd").is_file();
    let pnpm_shimmed = shims_dir.join("pnpm.cmd").is_file();

    if (composer_shimmed && config.shims.portable_caches) || force_portable_caches {
        push_if_missing(layout.data_composer_bin_dir());
        env_vars.push((
            "COMPOSER_HOME".to_string(),
            layout.data_composer_dir().to_string_lossy().to_string(),
        ));
        env_vars.push((
            "COMPOSER_CACHE_DIR".to_string(),
            layout
                .data_composer_dir()
                .join("cache")
                .to_string_lossy()
                .to_string(),
        ));
    } else if !composer_shimmed {
        // Respect existing global Composer setup and surface its vendor\bin for `laravel new`.
        if let Ok(appdata) = std::env::var("APPDATA") {
            let global_vendor_bin = PathBuf::from(appdata).join("Composer").join("vendor").join("bin");
            if global_vendor_bin.is_dir() {
                push_if_missing(global_vendor_bin);
            }
        }
    }

    if (npm_shimmed && config.shims.portable_caches) || force_portable_caches {
        env_vars.push((
            "NPM_CONFIG_CACHE".to_string(),
            layout.data_npm_cache_dir().to_string_lossy().to_string(),
        ));
    }

    if (pnpm_shimmed && config.shims.portable_caches) || force_portable_caches {
        push_if_missing(layout.data_pnpm_dir());
        env_vars.push((
            "PNPM_HOME".to_string(),
            layout.data_pnpm_dir().to_string_lossy().to_string(),
        ));
        env_vars.push((
            "PNPM_STORE_DIR".to_string(),
            layout
                .data_pnpm_dir()
                .join("store")
                .to_string_lossy()
                .to_string(),
        ));
    }

    EnvExportPlan {
        path_additions,
        env_vars,
    }
}

/// Checks how key web development CLI tools resolve on the given `PATH`.
pub fn check_cli_resolution(layout: &WorkspaceLayout, path_env: &str) -> Vec<CliResolution> {
    let shims_dir = layout.shims_dir();
    let commands = [
        "php", "composer", "laravel", "node", "npm", "npx", "pnpm", "mariadb",
    ];
    commands
        .into_iter()
        .map(|cmd| {
            let found = find_on_path_with_dir(&[cmd], path_env);
            let source = match &found {
                Some(p) if p.parent().is_some_and(|par| same_dir(par, &shims_dir)) => "webcrate",
                Some(_) => "system",
                None => "missing",
            };
            CliResolution {
                command: cmd.to_string(),
                resolved_path: found,
                source: source.to_string(),
            }
        })
        .collect()
}

/// Finds the first matching executable on `path_env`, skipping `exclude_dir`.
pub fn find_on_path_excluding(
    names: &[&str],
    exclude_dir: &Path,
    path_env: &str,
) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() || same_dir(&dir, exclude_dir) {
            continue;
        }
        if let Some(hit) = probe_dir(&dir, names) {
            return Some(hit);
        }
    }
    None
}

fn find_on_path_with_dir(names: &[&str], path_env: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if let Some(hit) = probe_dir(&dir, names) {
            return Some(hit);
        }
    }
    None
}

fn probe_dir(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    let exts = [".exe", ".cmd", ".bat", ".com"];
    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        for ext in exts {
            let with_ext = dir.join(format!("{name}{ext}"));
            if with_ext.is_file() {
                return Some(with_ext);
            }
        }
    }
    None
}

pub fn path_contains_dir(path_env: &str, target: &Path) -> bool {
    std::env::split_paths(path_env).any(|p| same_dir(&p, target))
}

fn normalize_dir_key(p: &Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    normalize_dir_key(a) == normalize_dir_key(b)
}
