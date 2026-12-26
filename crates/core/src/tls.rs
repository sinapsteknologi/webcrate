use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Duration, Utc};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use serde::Serialize;

use crate::config::WebCrateConfig;
use crate::error::{Result, WebCrateError};
use crate::layout::WorkspaceLayout;

#[cfg(windows)]
use crate::process::runner::CREATE_NO_WINDOW;

#[derive(Debug, Clone, Serialize)]
pub struct CaInfo {
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    pub common_name: String,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CertInfo {
    pub domain: String,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

/// Ensures the portable WebCrate Local Root CA exists under `etc/ssl/`.
pub fn ensure_ca(layout: &WorkspaceLayout, config: &WebCrateConfig) -> Result<CaInfo> {
    fs::create_dir_all(layout.etc_ssl_dir())?;
    let cert_path = layout.ca_cert_file();
    let key_path = layout.ca_key_file();
    let cn = config.tls.ca_common_name.clone();

    if cert_path.is_file() && key_path.is_file() {
        return Ok(CaInfo {
            cert_path,
            key_path,
            common_name: cn,
            created: false,
        });
    }

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, &cn);
    dn.push(DnType::OrganizationName, "WebCrate");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];

    use chrono::Datelike;
    let now = Utc::now();
    let nb = now - Duration::days(1);
    let na = now + Duration::days(3650);
    params.not_before = rcgen::date_time_ymd(nb.year(), nb.month() as u8, nb.day() as u8);
    params.not_after = rcgen::date_time_ymd(na.year(), na.month() as u8, na.day() as u8);

    let key_pair = KeyPair::generate().map_err(|e| WebCrateError::Tls(e.to_string()))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| WebCrateError::Tls(e.to_string()))?;

    fs::write(&cert_path, cert.pem())?;
    fs::write(&key_path, key_pair.serialize_pem())?;

    Ok(CaInfo {
        cert_path,
        key_path,
        common_name: cn,
        created: true,
    })
}

/// Generates a leaf TLS certificate for `domain` (and `www.<domain>`) signed by WebCrate's Root CA.
pub fn issue_site_cert(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    domain: &str,
) -> Result<CertInfo> {
    let domain = domain.trim().to_ascii_lowercase();
    if domain.is_empty() {
        return Err(WebCrateError::Tls("domain cannot be empty".to_string()));
    }

    let ca = ensure_ca(layout, config)?;
    fs::create_dir_all(layout.etc_ssl_certs_dir())?;

    let ca_key_pem = fs::read_to_string(&ca.key_path)?;
    let ca_cert_pem = fs::read_to_string(&ca.cert_path)?;
    let ca_key = KeyPair::from_pem(&ca_key_pem).map_err(|e| WebCrateError::Tls(e.to_string()))?;
    let ca_params = CertificateParams::from_ca_cert_pem(&ca_cert_pem)
        .map_err(|e| WebCrateError::Tls(e.to_string()))?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .map_err(|e| WebCrateError::Tls(e.to_string()))?;

    let mut sans = vec![domain.clone()];
    if !domain.starts_with("www.") && !domain.eq_ignore_ascii_case("localhost") {
        sans.push(format!("www.{domain}"));
    }

    let mut leaf_params =
        CertificateParams::new(sans).map_err(|e| WebCrateError::Tls(e.to_string()))?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, &domain);
    dn.push(DnType::OrganizationName, "WebCrate Local");
    leaf_params.distinguished_name = dn;
    leaf_params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf_params
        .subject_alt_names
        .retain(|s| matches!(s, SanType::DnsName(_) | SanType::IpAddress(_)));

    use chrono::Datelike;
    let now = Utc::now();
    let nb = now - Duration::days(1);
    // 390 days stays within modern browser max lifetime (398 days).
    let na = now + Duration::days(390);
    leaf_params.not_before = rcgen::date_time_ymd(nb.year(), nb.month() as u8, nb.day() as u8);
    leaf_params.not_after = rcgen::date_time_ymd(na.year(), na.month() as u8, na.day() as u8);

    let leaf_key = KeyPair::generate().map_err(|e| WebCrateError::Tls(e.to_string()))?;
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &ca_cert, &ca_key)
        .map_err(|e| WebCrateError::Tls(e.to_string()))?;

    let cert_path = layout.site_cert_file(&domain);
    let key_path = layout.site_key_file(&domain);
    fs::write(&cert_path, leaf_cert.pem())?;
    fs::write(&key_path, leaf_key.serialize_pem())?;

    Ok(CertInfo {
        domain,
        cert_path,
        key_path,
    })
}

pub fn issue_all_sites(layout: &WorkspaceLayout, config: &WebCrateConfig) -> Result<Vec<CertInfo>> {
    ensure_ca(layout, config)?;
    let mut issued = Vec::new();
    for site in &config.sites {
        if site.tls.unwrap_or(config.tls.enabled) {
            issued.push(issue_site_cert(layout, config, &site.domain)?);
        }
    }
    Ok(issued)
}

#[cfg(windows)]
pub fn is_ca_trusted_windows(ca_cn: &str) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    for user_flag in [true, false] {
        let mut cmd = Command::new("certutil.exe");
        if user_flag {
            cmd.arg("-user");
        }
        cmd.args(["-verifystore", "Root", ca_cn])
            .creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                return true;
            }
        }
    }
    false
}

#[cfg(not(windows))]
pub fn is_ca_trusted_windows(_ca_cn: &str) -> bool {
    false
}

#[cfg(windows)]
pub fn trust_ca_windows(ca_cert_path: &Path, machine: bool) -> Result<String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    if !ca_cert_path.is_file() {
        return Err(WebCrateError::Tls(format!(
            "CA certificate not found at {}",
            ca_cert_path.display()
        )));
    }

    let mut cmd = Command::new("certutil.exe");
    if !machine {
        cmd.arg("-user");
    }
    cmd.args([
        "-addstore",
        "Root",
        &ca_cert_path.to_string_lossy(),
    ])
    .creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|e| WebCrateError::Tls(format!("failed to invoke certutil.exe: {e}")))?;

    if output.status.success() {
        let scope = if machine {
            "Local Machine"
        } else {
            "Current User"
        };
        return Ok(format!(
            "Trusted WebCrate Root CA in Windows {scope} Root store."
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout.trim(), stderr.trim());

    if machine
        || combined.to_ascii_lowercase().contains("access is denied")
        || combined.contains("0x80070005")
    {
        return Err(WebCrateError::ElevationRequired {
            action: "installing WebCrate Root CA into Windows Root certificate store".to_string(),
            hint: format!(
                "Run from an elevated terminal: certutil -addstore Root \"{}\"",
                ca_cert_path.display()
            ),
        });
    }

    Err(WebCrateError::Tls(format!(
        "certutil failed: {combined}"
    )))
}

#[cfg(not(windows))]
pub fn trust_ca_windows(_ca_cert_path: &Path, _machine: bool) -> Result<String> {
    Err(WebCrateError::Tls(
        "Windows certificate store trust is only supported on Windows".to_string(),
    ))
}


