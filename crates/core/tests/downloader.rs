use std::fs::{self, File};
use std::io::Write;

use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use webcrate_core::catalog::{
    official_catalog, parse_github_release_json, parse_mariadb_files_json,
    parse_mariadb_releases_json, parse_nginx_html, parse_node_index_json,
    parse_php_releases_json, ArchiveKind, CatalogTarget, ResolvedArtifact,
};
use webcrate_core::config::{InstallDefaultsConfig, ReleaseChannel};
use webcrate_core::downloader::{build_http_client, extract_zip_safe, install_artifact};
use webcrate_core::layout::WorkspaceLayout;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[test]
fn catalog_entries_cover_all_targets_with_official_urls() {
    let entries = official_catalog();
    assert_eq!(entries.len(), 8);
    for e in entries {
        assert!(e.official_page.starts_with("https://"), "bad url for {}", e.id);
        assert!(!e.install_cmd.is_empty());
    }
}

#[test]
fn defaults_config_handles_empty_pins() {
    let mut d = InstallDefaultsConfig::default();
    assert_eq!(d.channel, ReleaseChannel::Lts);
    assert_eq!(d.get("php"), None);
    d.php = Some("   ".into());
    assert_eq!(d.get("php"), None);
    d.php = Some("8.4".into());
    assert_eq!(d.get("php"), Some("8.4"));
}

#[test]
fn parsers_resolve_vendor_fixtures() {
    // Nginx (lts -> Stable 2nd entry, latest -> Mainline 1st entry)
    let nginx_html = r#"
        <a href="/download/nginx-1.31.11.zip">nginx/Windows-1.31.11</a>
        <a href="/download/nginx-1.30.9.zip">nginx/Windows-1.30.9</a>
    "#;
    let ng = parse_nginx_html(nginx_html, None, ReleaseChannel::Lts).unwrap();
    assert_eq!(ng.version, "1.30.9");
    assert_eq!(ng.download_url, "https://nginx.org/download/nginx-1.30.9.zip");
    let ng_latest = parse_nginx_html(nginx_html, None, ReleaseChannel::Latest).unwrap();
    assert_eq!(ng_latest.version, "1.31.11");
    let ng_main = parse_nginx_html(nginx_html, Some("1.31"), ReleaseChannel::Lts).unwrap();
    assert_eq!(ng_main.version, "1.31.11");

    // PHP releases.json (lts skips brand-new .0/.1/.2 branch in favor of mature branch)
    let php_json = json!({
        "8.3": {
            "version": "8.3.20",
            "nts-vs16-x64": { "zip": { "path": "php-8.3.20-nts-Win32-vs16-x64.zip" } }
        },
        "8.5": {
            "version": "8.5.14",
            "nts-vs17-x64": { "zip": { "path": "php-8.5.14-nts-Win32-vs17-x64.zip" } }
        },
        "8.6": {
            "version": "8.6.1",
            "ts-vs18-x64": { "zip": { "path": "php-8.6.1-Win32-vs18-x64.zip" } },
            "nts-vs18-x64": { "zip": { "path": "php-8.6.1-nts-Win32-vs18-x64.zip" } }
        }
    });
    let php_lts = parse_php_releases_json(&php_json, None, ReleaseChannel::Lts).unwrap();
    assert_eq!(php_lts.version, "8.5.14");
    assert!(php_lts.download_url.contains("nts-Win32-vs17-x64.zip"));
    let php_latest = parse_php_releases_json(&php_json, None, ReleaseChannel::Latest).unwrap();
    assert_eq!(php_latest.version, "8.6.1");
    let php83 = parse_php_releases_json(&php_json, Some("8.3"), ReleaseChannel::Lts).unwrap();
    assert_eq!(php83.version, "8.3.20");

    // MariaDB REST API (lts picks Long Term Support 12.3, NOT Rolling 13.1)
    let maria_majors = json!({
        "major_releases": [
            { "release_id": "13.3", "release_status": "Preview", "release_support_type": "" },
            { "release_id": "13.1", "release_status": "Stable", "release_support_type": "Rolling" },
            { "release_id": "12.3", "release_status": "Stable", "release_support_type": "Long Term Support" },
            { "release_id": "11.4", "release_status": "Stable", "release_support_type": "Long Term Support" }
        ]
    });
    let series_lts = parse_mariadb_releases_json(&maria_majors, None, ReleaseChannel::Lts).unwrap();
    assert_eq!(series_lts, "12.3");
    let series_latest =
        parse_mariadb_releases_json(&maria_majors, None, ReleaseChannel::Latest).unwrap();
    assert_eq!(series_latest, "13.1");
    let maria_files = json!({
        "releases": {
            "11.4.4": {
                "files": [
                    {
                        "file_name": "mariadb-11.4.4-winx64-debugsymbols.zip",
                        "file_download_url": "https://example.invalid/debug.zip"
                    },
                    {
                        "file_name": "mariadb-11.4.4-winx64.zip",
                        "file_download_url": "https://example.invalid/mariadb-11.4.4-winx64.zip"
                    }
                ]
            }
        }
    });
    let maria = parse_mariadb_files_json(&maria_files, "11.4").unwrap();
    assert_eq!(maria.version, "11.4.4");
    assert_eq!(
        maria.download_url,
        "https://example.invalid/mariadb-11.4.4-winx64.zip"
    );

    // GitHub release (Mailpit)
    let gh_json = json!({
        "tag_name": "v1.22.0",
        "assets": [
            {
                "name": "mailpit-linux-amd64.tar.gz",
                "browser_download_url": "https://example.invalid/linux.tar.gz"
            },
            {
                "name": "mailpit-windows-amd64.zip",
                "browser_download_url": "https://example.invalid/mailpit-windows-amd64.zip"
            }
        ]
    });
    let mp = parse_github_release_json(&gh_json, CatalogTarget::Mailpit, "mailpit", |n| {
        n.contains("windows") && n.ends_with(".zip")
    })
    .unwrap();
    assert_eq!(mp.version, "1.22.0");
    assert_eq!(mp.folder_name, "mailpit-1.22.0");

    // Node index.json (lts -> first LTS, latest -> first Current)
    let node_json = json!([
        { "version": "v23.5.0", "lts": false },
        { "version": "v22.12.0", "lts": "Jod" },
        { "version": "v20.18.1", "lts": "Iron" }
    ]);
    let node_lts = parse_node_index_json(&node_json, None, ReleaseChannel::Lts).unwrap();
    assert_eq!(node_lts.version, "22.12.0");
    let node_latest = parse_node_index_json(&node_json, None, ReleaseChannel::Latest).unwrap();
    assert_eq!(node_latest.version, "23.5.0");
    let node_20 = parse_node_index_json(&node_json, Some("20"), ReleaseChannel::Lts).unwrap();
    assert_eq!(node_20.version, "20.18.1");
}

#[test]
fn zip_extract_rejects_path_traversal() {
    let dir = TempDir::new().unwrap();
    let zip_path = dir.path().join("evil.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut z = ZipWriter::new(file);
        z.start_file("../../escape.txt", SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"pwned").unwrap();
        z.finish().unwrap();
    }

    let target = dir.path().join("out");
    fs::create_dir_all(&target).unwrap();
    let err = extract_zip_safe(&zip_path, &target).unwrap_err();
    assert!(err.to_string().contains("traversal"), "got: {err}");
    assert!(!dir.path().join("escape.txt").exists());
}

#[tokio::test]
async fn local_http_install_downloads_extracts_and_activates() {
    let dir = TempDir::new().unwrap();
    let (layout, mut cfg) = WorkspaceLayout::init(dir.path(), false).unwrap();

    // Build a real zip archive containing nginx-1.26.2/nginx.exe
    let zip_bytes = {
        let mut buf = Vec::new();
        {
            let cursor = std::io::Cursor::new(&mut buf);
            let mut z = ZipWriter::new(cursor);
            z.start_file("nginx-1.26.2/nginx.exe", SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"fake-nginx-exe").unwrap();
            z.finish().unwrap();
        }
        buf
    };

    // Serve it over localhost HTTP
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = zip_bytes.clone();
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 1024];
        let _ = sock.read(&mut req).await;
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        sock.write_all(header.as_bytes()).await.unwrap();
        sock.write_all(&body).await.unwrap();
        sock.flush().await.unwrap();
    });

    let artifact = ResolvedArtifact {
        target: CatalogTarget::Nginx,
        version: "1.26.2".to_string(),
        folder_name: "nginx-1.26.2".to_string(),
        filename: "nginx-1.26.2.zip".to_string(),
        download_url: format!("http://127.0.0.1:{port}/nginx-1.26.2.zip"),
        archive_kind: ArchiveKind::Zip,
    };

    let client = build_http_client().unwrap();
    let mut saw_progress = false;
    let res = install_artifact(&client, &layout, &mut cfg, &artifact, true, |p| {
        if p.downloaded_bytes > 0 {
            saw_progress = true;
        }
    })
    .await
    .unwrap();

    srv.await.unwrap();
    assert!(saw_progress);
    assert!(res.activated);
    assert!(layout
        .lib_tool_dir("nginx")
        .join("nginx-1.26.2")
        .join("nginx-1.26.2")
        .join("nginx.exe")
        .is_file());
    let reloaded = layout.load_config().unwrap();
    assert_eq!(reloaded.active.nginx.as_deref(), Some("nginx-1.26.2"));
}
