use std::fs;
use std::path::Path;
use std::time::Duration;

use tempfile::TempDir;
use webcrate_core::config::SitePreset;
use webcrate_core::daemon::{run_daemon, DaemonClient, DaemonRequest, DaemonResponse};
use webcrate_core::layout::{to_slash_path, WorkspaceLayout};
use webcrate_core::process::{spawn_hidden, JobObject};
use webcrate_core::scanner::{scan_all, scan_tool, select_version, ToolKind};
use webcrate_core::sites::{AddSiteParams, SiteManager};
use webcrate_core::templates;
use webcrate_core::WebCrateError;

fn touch(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, b"mock").unwrap();
}

#[test]
fn init_and_discover_workspace() {
    let dir = TempDir::new().unwrap();
    let (layout, cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    assert!(layout.config_file().is_file());
    assert!(layout.lib_tool_dir("nginx").is_dir());
    assert!(layout.lib_tool_dir("php").is_dir());
    assert!(layout.lib_tool_dir("mariadb").is_dir());
    assert!(layout.lib_tool_dir("mailpit").is_dir());
    assert!(layout.lib_tool_dir("valkey").is_dir());
    assert!(layout.lib_tool_dir("node").is_dir());
    assert!(layout.lib_tool_dir("composer").is_dir());
    assert!(layout.etc_nginx_sites_dir().is_dir());
    assert!(layout.data_php_sessions_dir().is_dir());
    assert!(layout.data_php_opcache_dir().is_dir());
    assert!(layout.shims_dir().is_dir());
    assert!(layout.www_dir().join("index.php").is_file());
    assert_eq!(cfg.services.php.pool_size, 4);

    // Re-init without force fails
    assert!(matches!(
        WorkspaceLayout::init(dir.path(), false),
        Err(WebCrateError::AlreadyInitialized(_))
    ));

    // Re-init with force succeeds
    let (layout2, _) = WorkspaceLayout::init(dir.path(), true).unwrap();
    assert_eq!(layout2.root(), layout.root());

    // Discover from nested directory
    let nested = layout.root().join("www").join("app");
    fs::create_dir_all(&nested).unwrap();
    let discovered = WorkspaceLayout::discover(Some(layout.root())).unwrap();
    assert_eq!(discovered.root(), layout.root());
}

#[test]
fn scanner_and_version_switcher_handle_variants_and_ambiguity() {
    let dir = TempDir::new().unwrap();
    let (layout, mut cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    // Two PHP versions (one NTS, one TS with wrapper subdir)
    let php84 = layout.lib_tool_dir("php").join("php-8.4.7-nts-Win32-vs17-x64");
    touch(&php84.join("php.exe"));
    touch(&php84.join("php-cgi.exe"));
    touch(&php84.join("ext/php_mbstring.dll"));
    touch(&php84.join("ext/php_opcache.dll"));

    let php83 = layout
        .lib_tool_dir("php")
        .join("php-8.3.12-Win32-vs16-x64")
        .join("nested");
    touch(&php83.join("php.exe"));
    touch(&php83.join("php-cgi.exe"));
    touch(&php83.join("php8ts.dll"));

    // MariaDB 11.x (mariadbd) and 10.x (mysqld)
    let m11 = layout.lib_tool_dir("mariadb").join("mariadb-11.4.4-winx64");
    touch(&m11.join("bin/mariadbd.exe"));
    touch(&m11.join("bin/mariadb-install-db.exe"));
    touch(&m11.join("bin/mariadb-admin.exe"));

    let m10 = layout.lib_tool_dir("mariadb").join("mariadb-10.11.8-winx64");
    touch(&m10.join("bin/mysqld.exe"));
    touch(&m10.join("bin/mysql_install_db.exe"));
    touch(&m10.join("bin/mysqladmin.exe"));

    // Nginx + Mailpit
    touch(&layout.lib_tool_dir("nginx").join("nginx-1.26.2/nginx.exe"));
    touch(&layout.lib_tool_dir("mailpit").join("mailpit-1.21.0/mailpit.exe"));

    let all = scan_all(&layout, &cfg).unwrap();
    assert_eq!(all[&ToolKind::Php].len(), 2);
    assert_eq!(all[&ToolKind::MariaDb].len(), 2);
    assert_eq!(all[&ToolKind::Nginx].len(), 1);
    assert_eq!(all[&ToolKind::Mailpit].len(), 1);

    let php_bins = scan_tool(&layout, &cfg, ToolKind::Php).unwrap();
    let bin84 = php_bins.iter().find(|b| b.id.contains("8.4.7")).unwrap();
    let bin83 = php_bins.iter().find(|b| b.id.contains("8.3.12")).unwrap();
    assert_eq!(bin84.variant.as_deref(), Some("NTS"));
    assert_eq!(bin83.variant.as_deref(), Some("TS"));
    assert!(bin83.install_dir.ends_with("nested"));

    // Ambiguous query fails cleanly
    assert!(matches!(
        select_version(&layout, &mut cfg, ToolKind::Php, "php-8."),
        Err(WebCrateError::AmbiguousVersion { .. })
    ));

    // Unique prefix selects and persists
    let chosen = select_version(&layout, &mut cfg, ToolKind::Php, "8.4").unwrap();
    assert_eq!(chosen.id, "php-8.4.7-nts-Win32-vs17-x64");
    assert!(chosen.active);

    let reloaded = layout.load_config().unwrap();
    assert_eq!(
        reloaded.active.php.as_deref(),
        Some("php-8.4.7-nts-Win32-vs17-x64")
    );

    // MariaDB 11 & 10 binary detection
    let m_bins = scan_tool(&layout, &cfg, ToolKind::MariaDb).unwrap();
    assert!(m_bins[0].aux_binaries.contains_key("install_db"));
    assert!(m_bins[0].aux_binaries.contains_key("admin"));
    assert!(m_bins[1].aux_binaries.contains_key("install_db"));
    assert!(m_bins[1].aux_binaries.contains_key("admin"));
}

#[test]
fn template_rendering_site_presets_and_relocation_portability() {
    let dir_a = TempDir::new().unwrap();
    let (layout_a, mut cfg_a) = WorkspaceLayout::init(dir_a.path(), false).unwrap();

    // Drop mock binaries
    let php_dir = layout_a.lib_tool_dir("php").join("php-8.4.7-nts");
    touch(&php_dir.join("php.exe"));
    touch(&php_dir.join("php-cgi.exe"));
    touch(&php_dir.join("ext/php_mbstring.dll"));
    touch(&php_dir.join("ext/php_pdo_mysql.dll"));
    touch(&php_dir.join("ext/php_opcache.dll"));
    // Deliberately omit php_gd.dll to verify selective extension enabling.

    let maria_dir = layout_a.lib_tool_dir("mariadb").join("mariadb-11.4.4");
    touch(&maria_dir.join("bin/mariadbd.exe"));
    touch(&maria_dir.join("bin/mariadb-install-db.exe"));
    touch(&maria_dir.join("bin/mariadb-admin.exe"));

    touch(&layout_a.lib_tool_dir("nginx").join("nginx-1.26.2/nginx.exe"));

    select_version(&layout_a, &mut cfg_a, ToolKind::Php, "8.4").unwrap();
    select_version(&layout_a, &mut cfg_a, ToolKind::MariaDb, "11.4").unwrap();
    select_version(&layout_a, &mut cfg_a, ToolKind::Nginx, "1.26").unwrap();

    // Add all 3 site presets
    SiteManager::add_site(
        &layout_a,
        &mut cfg_a,
        AddSiteParams {
            domain: "laravel.test".to_string(),
            preset: SitePreset::Laravel,
            name: None,
            root: Some("www/laravel-app".to_string()),
            upstream: None,
            php_version: None,
            tls: None,
        },
    )
    .unwrap();

    SiteManager::add_site(
        &layout_a,
        &mut cfg_a,
        AddSiteParams {
            domain: "blog.test".to_string(),
            preset: SitePreset::WordPress,
            name: None,
            root: Some("www/wp-blog".to_string()),
            upstream: None,
            php_version: None,
            tls: None,
        },
    )
    .unwrap();

    SiteManager::add_site(
        &layout_a,
        &mut cfg_a,
        AddSiteParams {
            domain: "api.test".to_string(),
            preset: SitePreset::Proxy,
            name: None,
            root: None,
            upstream: Some("http://127.0.0.1:8080".to_string()),
            php_version: None,
            tls: None,
        },
    )
    .unwrap();

    let report = templates::render_all(&layout_a, &cfg_a).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("gd")));

    let nginx_conf = fs::read_to_string(layout_a.etc_nginx_dir().join("nginx.conf")).unwrap();
    assert!(!nginx_conf.contains(r"\\?\"));
    assert!(nginx_conf.contains("127.0.0.1:9000"));
    assert!(nginx_conf.contains("127.0.0.1:9003"));
    assert!(nginx_conf.contains("upstream php_pool"));

    let laravel_conf =
        fs::read_to_string(layout_a.etc_nginx_sites_dir().join("laravel-test.conf")).unwrap();
    assert!(laravel_conf.contains("laravel-app/public"));
    assert!(laravel_conf.contains("try_files $uri $uri/ /index.php?$query_string;"));

    let wp_conf =
        fs::read_to_string(layout_a.etc_nginx_sites_dir().join("blog-test.conf")).unwrap();
    assert!(wp_conf.contains("wp-config"));
    assert!(wp_conf.contains("uploads|files"));

    let proxy_conf =
        fs::read_to_string(layout_a.etc_nginx_sites_dir().join("api-test.conf")).unwrap();
    assert!(proxy_conf.contains("proxy_pass http://127.0.0.1:8080;"));
    assert!(proxy_conf.contains("Connection $connection_upgrade;"));

    let php_ini = fs::read_to_string(layout_a.etc_php_dir().join("php.ini")).unwrap();
    assert!(php_ini.contains("extension=mbstring"));
    assert!(php_ini.contains("extension=pdo_mysql"));
    assert!(!php_ini.contains("extension=gd"));
    assert!(php_ini.contains("zend_extension=opcache"));
    assert!(php_ini.contains("cgi.fix_pathinfo = 0"));
    assert!(!php_ini.contains(r"\\?\"));

    let php_cli_ini = fs::read_to_string(layout_a.etc_php_dir().join("php-cli.ini")).unwrap();
    assert!(php_cli_ini.contains("memory_limit = -1"));
    assert!(php_cli_ini.contains("opcache.enable_cli=0"));

    let my_ini = fs::read_to_string(layout_a.etc_mariadb_dir().join("my.ini")).unwrap();
    assert!(my_ini.contains("utf8mb4"));
    assert!(my_ini.contains("skip-name-resolve"));
    assert!(!my_ini.contains(r"\\?\"));

    // Portability relocation test: copy entire workspace from dir_a to dir_b and re-render.
    let dir_b = TempDir::new().unwrap();
    copy_dir_all(layout_a.root(), dir_b.path());
    let layout_b = WorkspaceLayout::discover(Some(dir_b.path())).unwrap();
    let cfg_b = layout_b.load_config().unwrap();
    templates::render_all(&layout_b, &cfg_b).unwrap();

    let root_a_slash = to_slash_path(layout_a.root());
    let root_b_slash = to_slash_path(layout_b.root());
    for rel in [
        "etc/nginx/nginx.conf",
        "etc/nginx/sites/laravel-test.conf",
        "etc/php/php.ini",
        "etc/php/php-cli.ini",
        "etc/mariadb/my.ini",
    ] {
        let content = fs::read_to_string(layout_b.root().join(rel)).unwrap();
        assert!(
            !content.contains(&root_a_slash),
            "{rel} leaked old root path {root_a_slash}:\n{content}"
        );
        assert!(
            content.contains(&root_b_slash),
            "{rel} missing new root path {root_b_slash}"
        );
    }

    // Removing a site deletes its rendered .conf file
    SiteManager::remove_site(&layout_b, &mut cfg_b.clone(), "api.test").unwrap();
    assert!(!layout_b.etc_nginx_sites_dir().join("api-test.conf").exists());
}

#[cfg(windows)]
#[test]
fn windows_job_object_kills_child_on_drop() {
    use std::process::Command;

    let dir = TempDir::new().unwrap();
    let log_file = dir.path().join("job-test.log");
    let job = JobObject::new().unwrap();

    // ping -n 30 127.0.0.1 stays alive ~29s until terminated by the Job Object drop.
    let args = vec![
        "-n".to_string(),
        "30".to_string(),
        "127.0.0.1".to_string(),
    ];
    let proc = spawn_hidden(
        Path::new("ping.exe"),
        &args,
        None,
        &[],
        &log_file,
        &job,
    )
    .unwrap();
    let pid = proc.pid();

    // Verify alive
    let before = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    let before_out = String::from_utf8_lossy(&before.stdout);
    assert!(
        before_out.contains(&pid.to_string()),
        "expected child pid {pid} to be running, got: {before_out}"
    );

    // Drop JobObject without calling kill on Child.
    drop(job);
    std::thread::sleep(Duration::from_millis(500));

    let after = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    let after_out = String::from_utf8_lossy(&after.stdout);
    assert!(
        !after_out.contains(&pid.to_string()),
        "expected child pid {pid} to be killed on JobObject drop, got: {after_out}"
    );
    drop(proc);
}

#[tokio::test]
async fn daemon_ipc_ping_status_auth_and_shutdown() {
    let dir = TempDir::new().unwrap();
    let (layout, _cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    let daemon_layout = layout.clone();
    let handle = tokio::spawn(async move { run_daemon(daemon_layout).await });

    // Wait for daemon.json
    let mut ready = false;
    for _ in 0..50 {
        if layout.daemon_state_file().is_file() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "daemon.json was not written");

    let client = DaemonClient::connect(&layout).unwrap();

    // Ping
    let ping = client.send(DaemonRequest::Ping).await.unwrap();
    assert!(matches!(ping, DaemonResponse::Ok { .. }));

    // Status
    let status = client.send(DaemonRequest::Status).await.unwrap();
    match status {
        DaemonResponse::Ok { data: Some(s), .. } => {
            assert_eq!(s.services.len(), 5);
        }
        other => panic!("unexpected status response: {other:?}"),
    }

    // Bad token rejected
    {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", client.port()))
            .await
            .unwrap();
        let (r, mut w) = stream.into_split();
        w.write_all(b"{\"token\":\"wrong-token\",\"request\":{\"op\":\"ping\"}}\n")
            .await
            .unwrap();
        let mut line = String::new();
        BufReader::new(r).read_line(&mut line).await.unwrap();
        assert!(line.contains("unauthorized"), "expected error, got: {line}");
    }

    // Graceful shutdown removes daemon.json
    let shutdown = client.send(DaemonRequest::Shutdown).await.unwrap();
    assert!(matches!(shutdown, DaemonResponse::Ok { .. }));

    handle.await.unwrap().unwrap();
    assert!(!layout.daemon_state_file().exists());
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path);
        } else {
            fs::copy(entry.path(), dst_path).unwrap();
        }
    }
}
