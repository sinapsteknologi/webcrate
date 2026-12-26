use std::fs;
use std::path::Path;

use crate::config::{SiteConfig, SitePreset, WebCrateConfig};
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;
use crate::templates;

#[derive(Debug, Clone)]
pub struct AddSiteParams {
    pub domain: String,
    pub preset: SitePreset,
    pub name: Option<String>,
    pub root: Option<String>,
    pub upstream: Option<String>,
    pub php_version: Option<String>,
    pub tls: Option<bool>,
}

pub struct SiteManager;

impl SiteManager {
    pub fn list_sites(config: &WebCrateConfig) -> &[SiteConfig] {
        &config.sites
    }

    pub fn add_site(
        layout: &WorkspaceLayout,
        config: &mut WebCrateConfig,
        params: AddSiteParams,
    ) -> Result<SiteConfig> {
        let domain = validate_domain(&params.domain)?;
        let name = match params.name {
            Some(ref raw) if !raw.trim().is_empty() => sanitize_site_name(raw)?,
            _ => sanitize_site_name(&domain)?,
        };

        if config
            .sites
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(&name))
        {
            return Err(WebCrateError::SiteAlreadyExists(format!(
                "site with name '{name}' already exists"
            )));
        }
        if config
            .sites
            .iter()
            .any(|s| s.domain.eq_ignore_ascii_case(&domain))
        {
            return Err(WebCrateError::SiteAlreadyExists(format!(
                "site with domain '{domain}' already exists"
            )));
        }

        let (root, upstream) = match params.preset {
            SitePreset::Laravel | SitePreset::WordPress => {
                let raw_root = params
                    .root
                    .filter(|r| !r.trim().is_empty())
                    .unwrap_or_else(|| format!("www/{name}"));
                let portable_root = layout.make_portable_path(Path::new(&raw_root));
                // If user passed a relative path like "www/myapp" that doesn't exist yet,
                // keep it relative forward-slash instead of expanding to cwd.
                let final_root = if !Path::new(&raw_root).is_absolute() {
                    raw_root.replace('\\', "/").trim_end_matches('/').to_string()
                } else {
                    portable_root
                };
                if params.upstream.is_some() {
                    return Err(WebCrateError::InvalidSite(
                        "--upstream is only valid for the 'proxy' preset".to_string(),
                    ));
                }
                (Some(final_root), None)
            }
            SitePreset::Proxy => {
                let raw_upstream = params.upstream.ok_or_else(|| {
                    WebCrateError::InvalidSite(
                        "proxy preset requires --upstream <http://host:port>".to_string(),
                    )
                })?;
                let upstream = validate_upstream(&raw_upstream)?;
                (None, Some(upstream))
            }
        };

        let site = SiteConfig {
            name,
            domain,
            preset: params.preset,
            root,
            upstream,
            php_version: params.php_version,
            tls: params.tls,
        };

        config.sites.push(site.clone());
        layout.save_config(config)?;
        templates::render_nginx_sites(layout, config)?;

        Ok(site)
    }

    pub fn remove_site(
        layout: &WorkspaceLayout,
        config: &mut WebCrateConfig,
        name_or_domain: &str,
    ) -> Result<SiteConfig> {
        let needle = name_or_domain.trim();
        let idx = config
            .sites
            .iter()
            .position(|s| {
                s.name.eq_ignore_ascii_case(needle) || s.domain.eq_ignore_ascii_case(needle)
            })
            .ok_or_else(|| WebCrateError::SiteNotFound(needle.to_string()))?;

        let removed = config.sites.remove(idx);
        layout.save_config(config)?;

        let conf_path = layout
            .etc_nginx_sites_dir()
            .join(format!("{}.conf", removed.name));
        if conf_path.exists() {
            let _ = fs::remove_file(conf_path);
        }

        templates::render_nginx_sites(layout, config)?;
        Ok(removed)
    }
}

pub fn validate_domain(raw: &str) -> Result<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(WebCrateError::InvalidSite(
            "domain cannot be empty".to_string(),
        ));
    }
    if trimmed.contains("://") || trimmed.contains('/') || trimmed.contains(' ') {
        return Err(WebCrateError::InvalidSite(format!(
            "invalid domain '{raw}': pass a hostname without scheme or path"
        )));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return Err(WebCrateError::InvalidSite(format!(
            "invalid domain '{raw}': contains unsupported characters"
        )));
    }
    Ok(trimmed)
}

pub fn sanitize_site_name(raw: &str) -> Result<String> {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch == '.' {
            out.push('-');
        }
    }
    let cleaned = out.trim_matches('-').to_string();
    if cleaned.is_empty() {
        return Err(WebCrateError::InvalidSite(format!(
            "cannot derive valid site name from '{raw}'"
        )));
    }
    Ok(cleaned)
}

fn validate_upstream(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(WebCrateError::InvalidSite(format!(
            "invalid upstream '{raw}': must start with http:// or https://"
        )));
    }
    if trimmed.contains(';') || trimmed.contains(' ') || trimmed.contains('\n') {
        return Err(WebCrateError::InvalidSite(format!(
            "invalid upstream '{raw}': contains illegal characters"
        )));
    }
    Ok(trimmed.to_string())
}
