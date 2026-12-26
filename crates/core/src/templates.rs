use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{SiteConfig, SitePreset, WebCrateConfig};
use crate::error::Result;
use crate::layout::{to_slash_path, WorkspaceLayout};
use crate::scanner::{resolve_active, ToolKind};

#[derive(Debug, Clone, Default, Serialize)]
pub struct RenderReport {
    pub rendered_files: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// Renders all WebCrate managed configuration files using dynamic paths resolved
/// from the current workspace root and active binary selections.
pub fn render_all(layout: &WorkspaceLayout, config: &WebCrateConfig) -> Result<RenderReport> {
    layout.ensure_directories()?;
    let mut report = RenderReport::default();

    render_nginx_all(layout, config, &mut report)?;
    render_php_inis(layout, config, &mut report)?;
    render_mariadb_ini(layout, config, &mut report)?;
    render_valkey_conf(layout, config, &mut report)?;

    Ok(report)
}

pub fn render_nginx_all(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    report: &mut RenderReport,
) -> Result<()> {
    let nginx_dir = layout.etc_nginx_dir();
    fs::create_dir_all(&nginx_dir)?;
    fs::create_dir_all(layout.etc_nginx_sites_dir())?;

    // mime.types: prefer active nginx's conf/mime.types if available.
    let mime_path = nginx_dir.join("mime.types");
    let copied_mime = resolve_active(layout, config, ToolKind::Nginx)
        .ok()
        .map(|bin| bin.install_dir.join("conf").join("mime.types"))
        .filter(|p| p.is_file())
        .and_then(|src| fs::read_to_string(src).ok());

    fs::write(
        &mime_path,
        copied_mime.as_deref().unwrap_or(DEFAULT_MIME_TYPES),
    )?;
    report.rendered_files.push(mime_path);

    // fastcgi_params
    let fastcgi_params_path = nginx_dir.join("fastcgi_params");
    fs::write(&fastcgi_params_path, DEFAULT_FASTCGI_PARAMS)?;
    report.rendered_files.push(fastcgi_params_path);

    // nginx.conf
    let nginx_conf_path = nginx_dir.join("nginx.conf");
    let nginx_conf = build_nginx_conf(layout, config);
    fs::write(&nginx_conf_path, nginx_conf)?;
    report.rendered_files.push(nginx_conf_path);

    let site_files = render_nginx_sites(layout, config)?;
    report.rendered_files.extend(site_files);

    Ok(())
}

/// Renders all site virtual host configs under `etc/nginx/sites/` and removes
/// stale `.conf` files that no longer belong to `config.sites`.
pub fn render_nginx_sites(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
) -> Result<Vec<PathBuf>> {
    let sites_dir = layout.etc_nginx_sites_dir();
    fs::create_dir_all(&sites_dir)?;

    let mut active_files = HashSet::new();
    let mut written = Vec::new();

    for site in &config.sites {
        let file_name = format!("{}.conf", site.name);
        let path = sites_dir.join(&file_name);
        let content = build_site_conf(layout, config, site);
        fs::write(&path, content)?;
        active_files.insert(file_name);
        written.push(path);
    }

    // Remove stale managed site configs.
    if let Ok(entries) = fs::read_dir(&sites_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("conf") {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if !active_files.contains(name) {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
    }

    Ok(written)
}

fn build_nginx_conf(layout: &WorkspaceLayout, config: &WebCrateConfig) -> String {
    let etc_nginx = to_slash_path(&layout.etc_nginx_dir());
    let logs = to_slash_path(&layout.logs_dir());
    let run = to_slash_path(&layout.run_dir());
    let temp = to_slash_path(&layout.data_nginx_temp_dir());
    let www = to_slash_path(&layout.www_dir());
    let sites_glob = to_slash_path(&layout.etc_nginx_sites_dir().join("*.conf"));

    let nginx = &config.services.nginx;
    let php = &config.services.php;

    let mut upstream_servers = String::new();
    for i in 0..php.pool_size {
        let port = php.fastcgi_base_port + i as u16;
        upstream_servers.push_str(&format!(
            "        server {}:{} max_fails=2 fail_timeout=5s;\n",
            php.fastcgi_host, port
        ));
    }

    format!(
        r#"# Managed by WebCrate - do not edit directly (re-generated on config render)
worker_processes {worker_processes};
pid "{run}/nginx.pid";
error_log "{logs}/nginx-error.log" warn;

events {{
    worker_connections {worker_connections};
}}

http {{
    include       "{etc_nginx}/mime.types";
    default_type  application/octet-stream;

    access_log "{logs}/nginx-access.log";

    sendfile on;
    tcp_nopush on;
    tcp_nodelay on;
    keepalive_timeout 65;
    server_tokens off;
    types_hash_max_size 2048;
    client_max_body_size {upload_max};

    client_body_temp_path "{temp}/client_body";
    proxy_temp_path       "{temp}/proxy";
    fastcgi_temp_path     "{temp}/fastcgi";
    uwsgi_temp_path       "{temp}/uwsgi";
    scgi_temp_path        "{temp}/scgi";

    map $http_upgrade $connection_upgrade {{
        default upgrade;
        ''      close;
    }}

    upstream php_pool {{
        least_conn;
{upstream_servers}    }}

    server {{
        listen {http_port} default_server;
        server_name localhost _;

        root "{www}";
        index index.php index.html index.htm;

        charset utf-8;

        location / {{
            try_files $uri $uri/ /index.php?$query_string;
        }}

        location ~ \.php$ {{
            try_files $uri =404;
            fastcgi_pass php_pool;
            fastcgi_index index.php;
            include "{etc_nginx}/fastcgi_params";
            fastcgi_param SCRIPT_FILENAME $realpath_root$fastcgi_script_name;
            fastcgi_param DOCUMENT_ROOT $realpath_root;
            fastcgi_read_timeout {exec_timeout}s;
        }}

        location ~ /\.(?!well-known).* {{
            deny all;
        }}
    }}

    include "{sites_glob}";
}}
"#,
        worker_processes = nginx.worker_processes,
        worker_connections = nginx.worker_connections,
        upload_max = php.upload_max_filesize,
        http_port = nginx.http_port,
        exec_timeout = php.max_execution_time,
    )
}

fn build_site_conf(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    site: &SiteConfig,
) -> String {
    let http_port = config.services.nginx.http_port;
    let https_port = config.services.nginx.https_port;
    let etc_nginx = to_slash_path(&layout.etc_nginx_dir());
    let logs = to_slash_path(&layout.logs_dir());
    let exec_timeout = config.services.php.max_execution_time;
    let upload_max = &config.services.php.upload_max_filesize;

    let cert_file = layout.site_cert_file(&site.domain);
    let key_file = layout.site_key_file(&site.domain);
    let tls_enabled =
        site.tls.unwrap_or(config.tls.enabled) && cert_file.is_file() && key_file.is_file();
    let auto_redirect = tls_enabled && config.tls.auto_https_redirect;

    let listen_block = if tls_enabled && !auto_redirect {
        format!(
            "    listen {http_port};\n    listen {https_port} ssl;\n    http2 on;\n    server_name {domain};\n\n    ssl_certificate     \"{cert}\";\n    ssl_certificate_key \"{key}\";\n    ssl_protocols       TLSv1.2 TLSv1.3;",
            domain = site.domain,
            cert = to_slash_path(&cert_file),
            key = to_slash_path(&key_file),
        )
    } else if tls_enabled {
        format!(
            "    listen {https_port} ssl;\n    http2 on;\n    server_name {domain};\n\n    ssl_certificate     \"{cert}\";\n    ssl_certificate_key \"{key}\";\n    ssl_protocols       TLSv1.2 TLSv1.3;",
            domain = site.domain,
            cert = to_slash_path(&cert_file),
            key = to_slash_path(&key_file),
        )
    } else {
        format!(
            "    listen {http_port};\n    server_name {domain};",
            domain = site.domain
        )
    };

    let redirect_prefix = if auto_redirect {
        format!(
            "server {{\n    listen {http_port};\n    server_name {domain};\n    return 301 https://$host$request_uri;\n}}\n\n",
            domain = site.domain
        )
    } else {
        String::new()
    };

    let body = match site.preset {
        SitePreset::Laravel => {
            let raw_root = site.root.as_deref().unwrap_or("www");
            let base_path = layout.resolve_site_root(raw_root);
            let doc_root = if base_path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("public"))
            {
                base_path
            } else {
                base_path.join("public")
            };
            let doc_root_slash = to_slash_path(&doc_root);
            format!(
                r#"# WebCrate site: {name} (preset: laravel)
{redirect_prefix}server {{
{listen_block}

    root "{doc_root_slash}";
    index index.php index.html;

    charset utf-8;
    client_max_body_size {upload_max};

    access_log "{logs}/site-{name}-access.log";
    error_log  "{logs}/site-{name}-error.log";

    add_header X-Frame-Options "SAMEORIGIN";
    add_header X-Content-Type-Options "nosniff";

    location / {{
        try_files $uri $uri/ /index.php?$query_string;
    }}

    location = /favicon.ico {{ access_log off; log_not_found off; }}
    location = /robots.txt  {{ access_log off; log_not_found off; }}

    error_page 404 /index.php;

    location ~ \.php$ {{
        try_files $uri =404;
        fastcgi_pass php_pool;
        fastcgi_index index.php;
        include "{etc_nginx}/fastcgi_params";
        fastcgi_param SCRIPT_FILENAME $realpath_root$fastcgi_script_name;
        fastcgi_param DOCUMENT_ROOT $realpath_root;
        fastcgi_read_timeout {exec_timeout}s;
        fastcgi_buffers 16 16k;
        fastcgi_buffer_size 32k;
    }}

    location ~ /\.(?!well-known).* {{
        deny all;
    }}
}}
"#,
                name = site.name,
            )
        }
        SitePreset::WordPress => {
            let raw_root = site.root.as_deref().unwrap_or("www");
            let doc_root = to_slash_path(&layout.resolve_site_root(raw_root));
            format!(
                r#"# WebCrate site: {name} (preset: wordpress)
{redirect_prefix}server {{
{listen_block}

    root "{doc_root}";
    index index.php index.html index.htm;

    charset utf-8;
    client_max_body_size {upload_max};

    access_log "{logs}/site-{name}-access.log";
    error_log  "{logs}/site-{name}-error.log";

    location / {{
        try_files $uri $uri/ /index.php?$args;
    }}

    location = /favicon.ico {{ access_log off; log_not_found off; }}
    location = /robots.txt  {{ access_log off; log_not_found off; allow all; }}

    # Security: deny access to wp-config.php and PHP execution inside uploads.
    location ~* /wp-config\.php$ {{
        deny all;
    }}
    location ~* /(?:uploads|files)/.*\.php$ {{
        deny all;
    }}

    location ~* \.(js|css|png|jpg|jpeg|gif|ico|svg|webp|woff|woff2|ttf|eot)$ {{
        expires max;
        log_not_found off;
    }}

    location ~ \.php$ {{
        try_files $uri =404;
        fastcgi_pass php_pool;
        fastcgi_index index.php;
        include "{etc_nginx}/fastcgi_params";
        fastcgi_param SCRIPT_FILENAME $realpath_root$fastcgi_script_name;
        fastcgi_param DOCUMENT_ROOT $realpath_root;
        fastcgi_read_timeout {exec_timeout}s;
        fastcgi_buffers 16 16k;
        fastcgi_buffer_size 32k;
    }}

    location ~ /\.(?!well-known).* {{
        deny all;
    }}
}}
"#,
                name = site.name,
            )
        }
        SitePreset::Proxy => {
            let upstream = site.upstream.as_deref().unwrap_or("http://127.0.0.1:8080");
            format!(
                r#"# WebCrate site: {name} (preset: proxy)
{redirect_prefix}server {{
{listen_block}

    client_max_body_size {upload_max};

    access_log "{logs}/site-{name}-access.log";
    error_log  "{logs}/site-{name}-error.log";

    location / {{
        proxy_pass {upstream};
        proxy_http_version 1.1;

        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;

        proxy_buffering off;
        proxy_read_timeout {exec_timeout}s;
        proxy_connect_timeout 30s;
    }}
}}
"#,
                name = site.name,
            )
        }
    };
    body
}

pub fn render_php_inis(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    report: &mut RenderReport,
) -> Result<()> {
    let php_etc = layout.etc_php_dir();
    fs::create_dir_all(&php_etc)?;

    let (ext_dir, available_exts, has_opcache) = match resolve_active(layout, config, ToolKind::Php)
    {
        Ok(bin) => {
            let dir = bin.install_dir.join("ext");
            let mut exts = Vec::new();
            for ext in &config.services.php.extensions {
                let dll = dir.join(format!("php_{}.dll", ext));
                if dll.is_file() {
                    exts.push(ext.clone());
                } else {
                    report.warnings.push(format!(
                        "PHP extension '{ext}' skipped (missing {})",
                        to_slash_path(&dll)
                    ));
                }
            }
            let opcache = dir.join("php_opcache.dll").is_file();
            (Some(dir), exts, opcache)
        }
        Err(_) => {
            report.warnings.push(
                "No active PHP binary selected; rendered php.ini without extension_dir."
                    .to_string(),
            );
            (None, Vec::new(), false)
        }
    };

    let ca_bundle = layout.etc_ssl_dir().join("cacert.pem");
    let ca_path = ca_bundle.is_file().then(|| to_slash_path(&ca_bundle));

    let web_ini = build_php_ini(
        layout,
        config,
        ext_dir.as_deref(),
        &available_exts,
        has_opcache,
        ca_path.as_deref(),
        false,
    );
    let web_path = php_etc.join("php.ini");
    fs::write(&web_path, web_ini)?;
    report.rendered_files.push(web_path);

    let cli_ini = build_php_ini(
        layout,
        config,
        ext_dir.as_deref(),
        &available_exts,
        has_opcache,
        ca_path.as_deref(),
        true,
    );
    let cli_path = php_etc.join("php-cli.ini");
    fs::write(&cli_path, cli_ini)?;
    report.rendered_files.push(cli_path);

    Ok(())
}

fn build_php_ini(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    ext_dir: Option<&Path>,
    extensions: &[String],
    has_opcache: bool,
    ca_bundle: Option<&str>,
    is_cli: bool,
) -> String {
    let php = &config.services.php;
    let mailpit = &config.services.mailpit;

    let session_dir = to_slash_path(&layout.data_php_sessions_dir());
    let tmp_dir = to_slash_path(&layout.data_php_tmp_dir());
    let opcache_dir = to_slash_path(&layout.data_php_opcache_dir());
    let error_log = to_slash_path(&layout.logs_dir().join(if is_cli {
        "php-cli-error.log"
    } else {
        "php-error.log"
    }));

    let (memory_limit, max_exec, display_errors, opcache_block) = if is_cli {
        (
            "-1".to_string(),
            0,
            "On",
            if has_opcache {
                format!(
                    "zend_extension=opcache\nopcache.enable=1\nopcache.enable_cli=0\nopcache.file_cache=\"{opcache_dir}\"\n"
                )
            } else {
                "; php_opcache.dll not found\n".to_string()
            },
        )
    } else {
        (
            php.memory_limit.clone(),
            php.max_execution_time,
            "Off",
            if has_opcache {
                format!(
                    "zend_extension=opcache\n\
opcache.enable=1\n\
opcache.enable_cli=0\n\
opcache.memory_consumption=128\n\
opcache.interned_strings_buffer=16\n\
opcache.max_accelerated_files=20000\n\
opcache.validate_timestamps=1\n\
opcache.revalidate_freq=0\n\
opcache.file_cache=\"{opcache_dir}\"\n"
                )
            } else {
                "; php_opcache.dll not found\n".to_string()
            },
        )
    };

    let ext_section = match ext_dir {
        Some(dir) => {
            let mut s = format!("extension_dir = \"{}\"\n", to_slash_path(dir));
            for ext in extensions {
                s.push_str(&format!("extension={ext}\n"));
            }
            s
        }
        None => "; extension_dir will be populated once a PHP version is activated\n".to_string(),
    };

    let ca_section = match ca_bundle {
        Some(ca) => format!(
            "[curl]\ncurl.cainfo = \"{ca}\"\n\n[openssl]\nopenssl.cafile = \"{ca}\"\n"
        ),
        None => "[curl]\n; Place cacert.pem in etc/ssl/cacert.pem to enable automatic CA trust\n\n[openssl]\n; openssl.cafile =\n".to_string(),
    };

    let title = if is_cli { "CLI" } else { "CGI / Web" };

    format!(
        r#"; Managed by WebCrate ({title}) - do not edit directly
[PHP]
engine = On
short_open_tag = Off
precision = 14
expose_php = Off

max_execution_time = {max_exec}
max_input_time = 60
memory_limit = {memory_limit}

error_reporting = E_ALL
display_errors = {display_errors}
display_startup_errors = {display_errors}
log_errors = On
error_log = "{error_log}"

post_max_size = {post_max}
upload_max_filesize = {upload_max}
max_file_uploads = 20
file_uploads = On

sys_temp_dir = "{tmp_dir}"
upload_tmp_dir = "{tmp_dir}"

; Windows filesystem performance tuning
realpath_cache_size = 4096K
realpath_cache_ttl = 600

; CGI tuning for Nginx FastCGI pool
cgi.fix_pathinfo = 0
cgi.force_redirect = 0

default_charset = "UTF-8"
enable_dl = Off
allow_url_fopen = On
allow_url_include = Off

{ext_section}
[Date]
date.timezone = "{timezone}"

[Session]
session.save_handler = files
session.save_path = "{session_dir}"
session.use_strict_mode = 0
session.use_cookies = 1
session.use_only_cookies = 1
session.gc_probability = 1
session.gc_divisor = 1000
session.gc_maxlifetime = 1440

[mail function]
SMTP = {smtp_host}
smtp_port = {smtp_port}
sendmail_from = dev@webcrate.local

[opcache]
{opcache_block}
{ca_section}"#,
        post_max = php.post_max_size,
        upload_max = php.upload_max_filesize,
        timezone = php.timezone,
        smtp_host = mailpit.host,
        smtp_port = mailpit.smtp_port,
    )
}

pub fn render_mariadb_ini(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    report: &mut RenderReport,
) -> Result<()> {
    let mariadb_etc = layout.etc_mariadb_dir();
    fs::create_dir_all(&mariadb_etc)?;

    let mariadb = &config.services.mariadb;
    let datadir = to_slash_path(&layout.data_mariadb_dir());
    let log_error = to_slash_path(&layout.logs_dir().join("mariadb-error.log"));
    let pid_file = to_slash_path(&layout.run_dir().join("mariadb.pid"));

    let basedir_line = match resolve_active(layout, config, ToolKind::MariaDb) {
        Ok(bin) => format!("basedir = \"{}\"", to_slash_path(&bin.install_dir)),
        Err(_) => {
            report.warnings.push(
                "No active MariaDB binary selected; rendered my.ini without basedir.".to_string(),
            );
            "# basedir will be populated once a MariaDB version is activated".to_string()
        }
    };

    let content = format!(
        r#"# Managed by WebCrate - do not edit directly
[mysqld]
{basedir_line}
datadir = "{datadir}"
port = {port}
bind-address = {host}
pid-file = "{pid_file}"
log-error = "{log_error}"

character-set-server = utf8mb4
collation-server = utf8mb4_unicode_ci

skip-name-resolve
default-storage-engine = InnoDB
innodb_buffer_pool_size = {buffer_pool}
innodb_flush_log_at_trx_commit = 2
innodb_file_per_table = 1
max_allowed_packet = 64M

[client]
port = {port}
host = {host}
default-character-set = utf8mb4
"#,
        port = mariadb.port,
        host = mariadb.host,
        buffer_pool = mariadb.innodb_buffer_pool_size,
    );

    let path = mariadb_etc.join("my.ini");
    fs::write(&path, content)?;
    report.rendered_files.push(path);

    Ok(())
}

pub fn render_valkey_conf(
    layout: &WorkspaceLayout,
    config: &WebCrateConfig,
    report: &mut RenderReport,
) -> Result<()> {
    let valkey_etc = layout.etc_valkey_dir();
    fs::create_dir_all(&valkey_etc)?;
    let cfg = &config.services.valkey;
    let data_dir = to_slash_path(&layout.data_valkey_dir());
    let log_file = to_slash_path(&layout.logs_dir().join("valkey.log"));
    let appendonly = if cfg.appendonly { "yes" } else { "no" };

    let content = format!(
        r#"# Managed by WebCrate - do not edit directly
bind {host}
port {port}
protected-mode yes
dir "{data_dir}"
logfile "{log_file}"
maxmemory {maxmemory}
maxmemory-policy noeviction
appendonly {appendonly}
save ""
"#,
        host = cfg.host,
        port = cfg.port,
        maxmemory = cfg.maxmemory,
    );

    let path = valkey_etc.join("valkey.conf");
    fs::write(&path, content)?;
    report.rendered_files.push(path);
    Ok(())
}

const DEFAULT_FASTCGI_PARAMS: &str = r#"fastcgi_param  QUERY_STRING       $query_string;
fastcgi_param  REQUEST_METHOD     $request_method;
fastcgi_param  CONTENT_TYPE       $content_type;
fastcgi_param  CONTENT_LENGTH     $content_length;

fastcgi_param  SCRIPT_NAME        $fastcgi_script_name;
fastcgi_param  REQUEST_URI        $request_uri;
fastcgi_param  DOCUMENT_URI       $document_uri;
fastcgi_param  DOCUMENT_ROOT      $document_root;
fastcgi_param  SERVER_PROTOCOL    $server_protocol;
fastcgi_param  REQUEST_SCHEME     $scheme;
fastcgi_param  HTTPS              $https if_not_empty;

fastcgi_param  GATEWAY_INTERFACE  CGI/1.1;
fastcgi_param  SERVER_SOFTWARE    nginx/$nginx_version;

fastcgi_param  REMOTE_ADDR        $remote_addr;
fastcgi_param  REMOTE_PORT        $remote_port;
fastcgi_param  SERVER_ADDR        $server_addr;
fastcgi_param  SERVER_PORT        $server_port;
fastcgi_param  SERVER_NAME        $server_name;

fastcgi_param  REDIRECT_STATUS    200;
"#;

const DEFAULT_MIME_TYPES: &str = r#"types {
    text/html                                        html htm shtml;
    text/css                                         css;
    text/xml                                         xml;
    image/gif                                        gif;
    image/jpeg                                       jpeg jpg;
    application/javascript                           js mjs;
    application/json                                 json;
    image/png                                        png;
    image/svg+xml                                    svg svgz;
    image/webp                                       webp;
    image/x-icon                                     ico;
    font/woff                                        woff;
    font/woff2                                       woff2;
    font/ttf                                         ttf;
    application/font-woff                            woff;
    application/vnd.ms-fontobject                    eot;
    application/octet-stream                         bin exe dll;
    application/pdf                                  pdf;
    application/zip                                  zip;
    text/plain                                       txt;
    audio/mpeg                                       mp3;
    video/mp4                                        mp4;
    video/webm                                       webm;
}
"#;
