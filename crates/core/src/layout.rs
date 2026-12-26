use std::fs;
use std::path::{Path, PathBuf};

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};

pub const CONFIG_FILE_NAME: &str = "webcrate.toml";
pub const TOOL_DIRS: &[&str] = &[
    "nginx",
    "php",
    "mariadb",
    "mailpit",
    "valkey",
    "node",
    "composer",
];

/// Represents the portable directory layout of a WebCrate workspace.
#[derive(Debug, Clone)]
pub struct WorkspaceLayout {
    root: PathBuf,
}

impl WorkspaceLayout {
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let p = root.into();
        Self {
            root: strip_verbatim_prefix(&p),
        }
    }

    /// Discovers a WebCrate workspace root containing `webcrate.toml`.
    /// Order:
    /// 1. Explicit path argument (`--root`)
    /// 2. `WEBCRATE_ROOT` environment variable
    /// 3. Walk upward from current working directory
    /// 4. Check directory containing the current executable (and its parent if inside `bin/`)
    pub fn discover(explicit_root: Option<&Path>) -> Result<Self> {
        if let Some(root) = explicit_root {
            let resolved = canonicalize_clean(root).unwrap_or_else(|_| strip_verbatim_prefix(root));
            if resolved.join(CONFIG_FILE_NAME).is_file() {
                return Ok(Self { root: resolved });
            }
            return Err(WebCrateError::RootNotFound);
        }

        if let Ok(env_root) = std::env::var("WEBCRATE_ROOT") {
            let p = PathBuf::from(env_root);
            if p.join(CONFIG_FILE_NAME).is_file() {
                let resolved = canonicalize_clean(&p).unwrap_or_else(|_| strip_verbatim_prefix(&p));
                return Ok(Self { root: resolved });
            }
        }

        if let Ok(cwd) = std::env::current_dir() {
            if let Some(found) = find_root_upward(&cwd) {
                return Ok(Self {
                    root: canonicalize_clean(&found).unwrap_or_else(|_| strip_verbatim_prefix(&found)),
                });
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                if parent.join(CONFIG_FILE_NAME).is_file() {
                    return Ok(Self {
                        root: canonicalize_clean(parent)
                            .unwrap_or_else(|_| strip_verbatim_prefix(parent)),
                    });
                }
                if parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                {
                    if let Some(grandparent) = parent.parent() {
                        if grandparent.join(CONFIG_FILE_NAME).is_file() {
                            return Ok(Self {
                                root: canonicalize_clean(grandparent)
                                    .unwrap_or_else(|_| strip_verbatim_prefix(grandparent)),
                            });
                        }
                    }
                }
            }
        }

        Err(WebCrateError::RootNotFound)
    }

    /// Initializes a new portable WebCrate workspace at `target`.
    pub fn init(target: &Path, force: bool) -> Result<(Self, WebCrateConfig)> {
        fs::create_dir_all(target)?;
        let root = canonicalize_clean(target)?;
        let layout = Self { root };

        if layout.config_file().exists() && !force {
            return Err(WebCrateError::AlreadyInitialized(layout.root.clone()));
        }

        layout.ensure_directories()?;

        let config = if layout.config_file().exists() && force {
            WebCrateConfig::load(&layout.config_file()).unwrap_or_default()
        } else {
            WebCrateConfig::default()
        };
        config.save(&layout.config_file())?;

        // Drop a minimal welcome page only if www/ is empty.
        let index_php = layout.www_dir().join("index.php");
        let www_is_empty = fs::read_dir(layout.www_dir())
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true);
        if www_is_empty && !index_php.exists() {
            fs::write(
                index_php,
                "<?php\n\
header('Content-Type: text/plain; charset=utf-8');\n\
echo \"WebCrate is running!\\n\";\n\
echo \"PHP Version: \" . PHP_VERSION . \"\\n\";\n\
echo \"SAPI: \" . PHP_SAPI . \"\\n\";\n",
            )?;
        }

        Ok((layout, config))
    }

    pub fn ensure_directories(&self) -> Result<()> {
        let mut dirs = vec![
            self.lib_dir(),
            self.etc_dir(),
            self.etc_nginx_dir(),
            self.etc_nginx_sites_dir(),
            self.etc_php_dir(),
            self.etc_mariadb_dir(),
            self.etc_valkey_dir(),
            self.etc_ssl_dir(),
            self.etc_ssl_certs_dir(),
            self.data_dir(),
            self.data_mariadb_dir(),
            self.data_valkey_dir(),
            self.data_mailpit_dir(),
            self.data_cache_dir(),
            self.data_composer_dir(),
            self.data_composer_bin_dir(),
            self.data_npm_cache_dir(),
            self.data_pnpm_dir(),
            self.data_downloads_dir(),
            self.data_nginx_temp_dir(),
            self.data_nginx_temp_dir().join("client_body"),
            self.data_nginx_temp_dir().join("proxy"),
            self.data_nginx_temp_dir().join("fastcgi"),
            self.data_nginx_temp_dir().join("uwsgi"),
            self.data_nginx_temp_dir().join("scgi"),
            self.data_php_sessions_dir(),
            self.data_php_tmp_dir(),
            self.data_php_opcache_dir(),
            self.logs_dir(),
            self.run_dir(),
            self.shims_dir(),
            self.www_dir(),
        ];

        for tool in TOOL_DIRS {
            dirs.push(self.lib_dir().join(tool));
        }

        for dir in dirs {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join(CONFIG_FILE_NAME)
    }

    pub fn lib_dir(&self) -> PathBuf {
        self.root.join("lib")
    }

    pub fn lib_tool_dir(&self, tool: &str) -> PathBuf {
        self.lib_dir().join(tool)
    }

    pub fn etc_dir(&self) -> PathBuf {
        self.root.join("etc")
    }

    pub fn etc_nginx_dir(&self) -> PathBuf {
        self.etc_dir().join("nginx")
    }

    pub fn etc_nginx_sites_dir(&self) -> PathBuf {
        self.etc_nginx_dir().join("sites")
    }

    pub fn etc_php_dir(&self) -> PathBuf {
        self.etc_dir().join("php")
    }

    pub fn etc_mariadb_dir(&self) -> PathBuf {
        self.etc_dir().join("mariadb")
    }

    pub fn etc_valkey_dir(&self) -> PathBuf {
        self.etc_dir().join("valkey")
    }

    pub fn etc_ssl_dir(&self) -> PathBuf {
        self.etc_dir().join("ssl")
    }

    pub fn etc_ssl_certs_dir(&self) -> PathBuf {
        self.etc_ssl_dir().join("certs")
    }

    pub fn ca_cert_file(&self) -> PathBuf {
        self.etc_ssl_dir().join("webcrate-root-ca.crt")
    }

    pub fn ca_key_file(&self) -> PathBuf {
        self.etc_ssl_dir().join("webcrate-root-ca.key")
    }

    pub fn site_cert_file(&self, domain: &str) -> PathBuf {
        self.etc_ssl_certs_dir()
            .join(format!("{}.crt", domain.trim().to_ascii_lowercase()))
    }

    pub fn site_key_file(&self, domain: &str) -> PathBuf {
        self.etc_ssl_certs_dir()
            .join(format!("{}.key", domain.trim().to_ascii_lowercase()))
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn data_mariadb_dir(&self) -> PathBuf {
        self.data_dir().join("mariadb")
    }

    pub fn data_valkey_dir(&self) -> PathBuf {
        self.data_dir().join("valkey")
    }

    pub fn data_mailpit_dir(&self) -> PathBuf {
        self.data_dir().join("mailpit")
    }

    pub fn data_cache_dir(&self) -> PathBuf {
        self.data_dir().join("cache")
    }

    pub fn data_composer_dir(&self) -> PathBuf {
        self.data_cache_dir().join("composer")
    }

    pub fn data_composer_bin_dir(&self) -> PathBuf {
        self.data_composer_dir().join("vendor").join("bin")
    }

    pub fn data_npm_cache_dir(&self) -> PathBuf {
        self.data_cache_dir().join("npm")
    }

    pub fn data_pnpm_dir(&self) -> PathBuf {
        self.data_cache_dir().join("pnpm")
    }

    pub fn data_downloads_dir(&self) -> PathBuf {
        self.data_cache_dir().join("downloads")
    }

    pub fn data_nginx_temp_dir(&self) -> PathBuf {
        self.data_dir().join("nginx").join("temp")
    }

    pub fn data_php_sessions_dir(&self) -> PathBuf {
        self.data_dir().join("php").join("sessions")
    }

    pub fn data_php_tmp_dir(&self) -> PathBuf {
        self.data_dir().join("php").join("tmp")
    }

    pub fn data_php_opcache_dir(&self) -> PathBuf {
        self.data_dir().join("php").join("opcache")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir().join("logs")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.data_dir().join("run")
    }

    pub fn shims_dir(&self) -> PathBuf {
        self.root.join("shims")
    }

    pub fn www_dir(&self) -> PathBuf {
        self.root.join("www")
    }

    pub fn daemon_state_file(&self) -> PathBuf {
        self.run_dir().join("daemon.json")
    }

    pub fn load_config(&self) -> Result<WebCrateConfig> {
        WebCrateConfig::load(&self.config_file())
    }

    pub fn save_config(&self, config: &WebCrateConfig) -> Result<()> {
        config.save(&self.config_file())
    }

    /// Resolves a site root string (relative to workspace root or absolute) to a clean PathBuf.
    pub fn resolve_site_root(&self, raw: &str) -> PathBuf {
        let p = PathBuf::from(raw);
        let joined = if p.is_absolute() {
            p
        } else {
            self.root.join(p)
        };
        strip_verbatim_prefix(&joined)
    }

    /// Converts a path inside the workspace root to a portable relative forward-slash string.
    /// Paths outside the workspace root are returned as absolute forward-slash strings.
    pub fn make_portable_path(&self, path: &Path) -> String {
        let clean = canonicalize_clean(path).unwrap_or_else(|_| strip_verbatim_prefix(path));
        if let Ok(rel) = clean.strip_prefix(&self.root) {
            to_slash_path(rel)
        } else {
            to_slash_path(&clean)
        }
    }
}

fn find_root_upward(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(dir) = current {
        if dir.join(CONFIG_FILE_NAME).is_file() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// Strips the Windows verbatim prefix (`\\?\` or `\\?\UNC\`) that `std::fs::canonicalize`
/// returns on Windows, because Nginx, PHP, and MariaDB reject extended-length verbatim paths.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Canonicalizes a path and strips any Windows verbatim prefix.
pub fn canonicalize_clean(path: &Path) -> std::io::Result<PathBuf> {
    let canon = fs::canonicalize(path)?;
    Ok(strip_verbatim_prefix(&canon))
}

/// Converts a path to forward-slash notation with any Windows verbatim prefix stripped.
pub fn to_slash_path(path: &Path) -> String {
    strip_verbatim_prefix(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_verbatim_handles_drive_and_unc() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\repo\webcrate")),
            PathBuf::from(r"D:\repo\webcrate")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\webcrate")),
            PathBuf::from(r"\\server\share\webcrate")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"D:\repo\webcrate")),
            PathBuf::from(r"D:\repo\webcrate")
        );
    }

    #[test]
    fn to_slash_normalizes_separators() {
        assert_eq!(
            to_slash_path(Path::new(r"\\?\D:\webcrate\etc\nginx\nginx.conf")),
            "D:/webcrate/etc/nginx/nginx.conf"
        );
    }
}
