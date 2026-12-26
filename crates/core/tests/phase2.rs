use std::fs;
use std::path::Path;

use tempfile::TempDir;
use webcrate_core::config::SitePreset;
use webcrate_core::doctor::{run_doctor, CheckStatus};
use webcrate_core::hosts::{check_hosts, sync_hosts, HostsSyncResult, BLOCK_END, BLOCK_START};
use webcrate_core::layout::WorkspaceLayout;
use webcrate_core::scanner::{scan_tool, select_version, ToolKind};
use webcrate_core::shims::{build_env_plan, sync_shims, ShellKind, ShimStatus};
use webcrate_core::sites::{AddSiteParams, SiteManager};
use webcrate_core::templates;
use webcrate_core::tls;

fn touch(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, b"mock").unwrap();
}

#[test]
fn valkey_and_garnet_detection_and_config_render() {
    let dir = TempDir::new().unwrap();
    let (layout, mut cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();
    assert!(!cfg.services.valkey.enabled);

    let vk = layout.lib_tool_dir("valkey").join("valkey-8.0.1-win64");
    touch(&vk.join("valkey-server.exe"));
    touch(&vk.join("valkey-cli.exe"));

    let gn = layout.lib_tool_dir("valkey").join("garnet-1.0.45-win64");
    touch(&gn.join("GarnetServer.exe"));

    let bins = scan_tool(&layout, &cfg, ToolKind::Valkey).unwrap();
    assert_eq!(bins.len(), 2);
    let vk_bin = bins.iter().find(|b| b.id.contains("valkey")).unwrap();
    let gn_bin = bins.iter().find(|b| b.id.contains("garnet")).unwrap();
    assert_eq!(vk_bin.variant.as_deref(), Some("Valkey"));
    assert!(vk_bin.aux_binaries.contains_key("cli"));
    assert_eq!(gn_bin.variant.as_deref(), Some("Garnet"));

    // Selecting Valkey auto-enables services.valkey.enabled
    select_version(&layout, &mut cfg, ToolKind::Valkey, "8.0").unwrap();
    assert!(cfg.services.valkey.enabled);

    let reloaded = layout.load_config().unwrap();
    assert!(reloaded.services.valkey.enabled);

    templates::render_all(&layout, &reloaded).unwrap();
    let conf = fs::read_to_string(layout.etc_valkey_dir().join("valkey.conf")).unwrap();
    assert!(conf.contains("bind 127.0.0.1"));
    assert!(conf.contains("port 6379"));
    assert!(!conf.contains(r"\\?\"));
}

#[test]
fn shims_respect_existing_system_composer_and_npm_and_export_env() {
    let dir = TempDir::new().unwrap();
    let (layout, mut cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    // Mock drop-in tools inside lib/
    let php_dir = layout.lib_tool_dir("php").join("php-8.4.7-nts");
    touch(&php_dir.join("php.exe"));
    touch(&php_dir.join("php-cgi.exe"));
    let comp_dir = layout.lib_tool_dir("composer").join("composer-2.8");
    touch(&comp_dir.join("composer.phar"));
    let node_dir = layout.lib_tool_dir("node").join("node-22.12.0");
    touch(&node_dir.join("node.exe"));
    touch(&node_dir.join("npm.cmd"));
    touch(&node_dir.join("npx.cmd"));
    touch(&node_dir.join("corepack.cmd"));

    select_version(&layout, &mut cfg, ToolKind::Php, "8.4").unwrap();
    select_version(&layout, &mut cfg, ToolKind::Composer, "2.8").unwrap();
    select_version(&layout, &mut cfg, ToolKind::Node, "22.12").unwrap();

    // Synthetic system PATH already has composer.bat and npm.cmd (but no php or node).
    let sys_dir = TempDir::new().unwrap();
    touch(&sys_dir.path().join("composer.bat"));
    touch(&sys_dir.path().join("npm.cmd"));
    let synthetic_path = sys_dir.path().to_string_lossy().to_string();

    let report = sync_shims(&layout, &cfg, false, &synthetic_path).unwrap();

    // php and node should be generated
    assert!(layout.shims_dir().join("php.cmd").is_file());
    assert!(layout.shims_dir().join("node.cmd").is_file());
    assert!(layout.shims_dir().join("npx.cmd").is_file());
    assert!(layout.shims_dir().join("pnpm.cmd").is_file());

    // composer and npm MUST be skipped because they already exist on system PATH
    let composer_entry = report.entries.iter().find(|e| e.name == "composer").unwrap();
    assert!(matches!(
        composer_entry.status,
        ShimStatus::SkippedSystemExists { .. }
    ));
    assert!(!layout.shims_dir().join("composer.cmd").exists());

    let npm_entry = report.entries.iter().find(|e| e.name == "npm").unwrap();
    assert!(matches!(
        npm_entry.status,
        ShimStatus::SkippedSystemExists { .. }
    ));
    assert!(!layout.shims_dir().join("npm.cmd").exists());

    // env plan must NOT clobber COMPOSER_HOME or NPM_CONFIG_CACHE when system binaries are respected
    let plan = build_env_plan(&layout, &cfg, &synthetic_path, false);
    assert!(!plan.env_vars.iter().any(|(k, _)| k == "COMPOSER_HOME"));
    assert!(!plan.env_vars.iter().any(|(k, _)| k == "NPM_CONFIG_CACHE"));
    assert!(plan.env_vars.iter().any(|(k, _)| k == "PNPM_HOME"));
    assert!(plan.render_shell_script(ShellKind::Cmd).contains("set \"PATH="));
    assert!(plan
        .render_shell_script(ShellKind::PowerShell)
        .contains("$env:PATH ="));
    assert!(plan
        .render_shell_script(ShellKind::Bash)
        .contains("export PATH="));

    assert!(report.activate_cmd.is_file());
    assert!(report.activate_ps1.is_file());

    // When webcrate.exe is deployed in the workspace root, shims sync writes shims/webcrate.cmd
    touch(&layout.root().join("webcrate.exe"));
    let report_wc = sync_shims(&layout, &cfg, false, &synthetic_path).unwrap();
    let wc_shim = layout.shims_dir().join("webcrate.cmd");
    assert!(wc_shim.is_file());
    let wc_body = fs::read_to_string(&wc_shim).unwrap();
    assert!(wc_body.contains("WEBCRATE_ROOT="));
    assert!(wc_body.contains("webcrate.exe"));
    assert!(report_wc.entries.iter().any(|e| e.name == "webcrate"));

    // With force=true, composer & npm shims are generated and override system PATH
    let forced = sync_shims(&layout, &cfg, true, &synthetic_path).unwrap();
    let forced_composer = forced.entries.iter().find(|e| e.name == "composer").unwrap();
    assert!(matches!(
        forced_composer.status,
        ShimStatus::Generated {
            shadowed_system: Some(_),
            ..
        }
    ));
    assert!(layout.shims_dir().join("composer.cmd").is_file());
    let forced_plan = build_env_plan(&layout, &cfg, &synthetic_path, false);
    assert!(forced_plan
        .env_vars
        .iter()
        .any(|(k, _)| k == "COMPOSER_HOME"));
    assert!(forced_plan
        .env_vars
        .iter()
        .any(|(k, _)| k == "NPM_CONFIG_CACHE"));
}

#[test]
fn tls_ca_site_cert_and_nginx_ssl_rendering() {
    let dir = TempDir::new().unwrap();
    let (layout, mut cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    let ca = tls::ensure_ca(&layout, &cfg).unwrap();
    assert!(ca.created);
    assert!(ca.cert_path.is_file());
    assert!(ca.key_path.is_file());

    // Second call is idempotent
    let ca2 = tls::ensure_ca(&layout, &cfg).unwrap();
    assert!(!ca2.created);

    SiteManager::add_site(
        &layout,
        &mut cfg,
        AddSiteParams {
            domain: "secure.test".to_string(),
            preset: SitePreset::Laravel,
            name: None,
            root: Some("www/secure".to_string()),
            upstream: None,
            php_version: None,
            tls: Some(true),
        },
    )
    .unwrap();

    let cert = tls::issue_site_cert(&layout, &cfg, "secure.test").unwrap();
    assert!(cert.cert_path.is_file());
    assert!(cert.key_path.is_file());
    let pem = fs::read_to_string(&cert.cert_path).unwrap();
    assert!(pem.contains("BEGIN CERTIFICATE"));

    templates::render_nginx_sites(&layout, &cfg).unwrap();
    let conf =
        fs::read_to_string(layout.etc_nginx_sites_dir().join("secure-test.conf")).unwrap();
    assert!(conf.contains("listen 443 ssl;"));
    assert!(conf.contains("http2 on;"));
    assert!(conf.contains("ssl_certificate"));
    assert!(conf.contains("secure.test.crt"));
    assert!(!conf.contains(r"\\?\"));

    // Enable auto_https_redirect and confirm 301 redirect block is emitted
    cfg.tls.auto_https_redirect = true;
    templates::render_nginx_sites(&layout, &cfg).unwrap();
    let conf_redir =
        fs::read_to_string(layout.etc_nginx_sites_dir().join("secure-test.conf")).unwrap();
    assert!(conf_redir.contains("return 301 https://$host$request_uri;"));
}

#[test]
fn hosts_sync_preserves_user_lines_and_is_idempotent() {
    let dir = TempDir::new().unwrap();
    let hosts_file = dir.path().join("hosts");
    fs::write(
        &hosts_file,
        "# user comment\r\n127.0.0.1 localhost\r\n10.0.0.5 internal.corp\r\n",
    )
    .unwrap();

    let domains = vec!["app.test".to_string(), "api.test".to_string()];
    let before = check_hosts(&hosts_file, &domains).unwrap();
    assert_eq!(before.missing.len(), 2);

    let res = sync_hosts(&hosts_file, &domains).unwrap();
    assert!(matches!(
        res,
        HostsSyncResult::Updated {
            added: 2,
            removed: 0,
            total: 2
        }
    ));

    let content = fs::read_to_string(&hosts_file).unwrap();
    assert!(content.contains("# user comment"));
    assert!(content.contains("10.0.0.5 internal.corp"));
    assert!(content.contains(BLOCK_START));
    assert!(content.contains("127.0.0.1 app.test"));
    assert!(content.contains("127.0.0.1 api.test"));
    assert!(content.contains(BLOCK_END));

    // Second sync is Unchanged
    let res2 = sync_hosts(&hosts_file, &domains).unwrap();
    assert!(matches!(res2, HostsSyncResult::Unchanged { total: 2 }));

    // Removing a domain cleanly updates only managed block
    let res3 = sync_hosts(&hosts_file, &["app.test".to_string()]).unwrap();
    assert!(matches!(
        res3,
        HostsSyncResult::Updated {
            added: 0,
            removed: 1,
            total: 1
        }
    ));
    let content3 = fs::read_to_string(&hosts_file).unwrap();
    assert!(content3.contains("10.0.0.5 internal.corp"));
    assert!(!content3.contains("api.test"));
}

#[test]
fn doctor_runs_and_autofixes_directories_and_ca() {
    let dir = TempDir::new().unwrap();
    let (layout, cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    // Remove a cache dir to verify --fix restores it
    fs::remove_dir_all(layout.data_npm_cache_dir()).unwrap();

    let report = run_doctor(&layout, &cfg, false, "").unwrap();
    let dirs_check = report
        .checks
        .iter()
        .find(|c| c.id == "workspace_dirs")
        .unwrap();
    assert_eq!(dirs_check.status, CheckStatus::Warn);

    let fixed_report = run_doctor(&layout, &cfg, true, "").unwrap();
    let dirs_fixed = fixed_report
        .checks
        .iter()
        .find(|c| c.id == "workspace_dirs")
        .unwrap();
    assert!(dirs_fixed.fixed);
    assert!(layout.data_npm_cache_dir().is_dir());
    assert!(layout.ca_cert_file().is_file());
}
