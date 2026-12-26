use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use tracing_subscriber::EnvFilter;

use webcrate_core::catalog::{self, CatalogTarget};
use webcrate_core::daemon::{run_daemon, DaemonClient, DaemonRequest, DaemonResponse};
use webcrate_core::doctor::{self, CheckStatus};
use webcrate_core::downloader;
use webcrate_core::hosts::{self, HostsSyncResult, WINDOWS_HOSTS_PATH};
use webcrate_core::process::tail_log;
use webcrate_core::scanner::{scan_all, scan_tool, select_version, ToolKind};
use webcrate_core::services::{ServiceKind, ServiceState, ServiceStatus};
use webcrate_core::shims::{self, ShellKind, ShimStatus};
use webcrate_core::sites::{AddSiteParams, SiteManager};
use webcrate_core::templates;
use webcrate_core::tls;
use webcrate_core::{ReleaseChannel, SitePreset, WorkspaceLayout};

#[derive(Debug, Parser)]
#[command(
    name = "webcrate",
    version,
    about = "Portable drop-in web development environment for Windows"
)]
struct Cli {
    /// Explicit path to a WebCrate workspace root (overrides auto-discovery).
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Initialize a portable WebCrate workspace (lib/, etc/, data/, shims/, www/, webcrate.toml).
    Init {
        /// Directory to initialize (defaults to current directory).
        path: Option<PathBuf>,
        /// Re-initialize an existing workspace without failing.
        #[arg(long)]
        force: bool,
    },
    /// Scan lib/ and list installed drop-in binaries.
    List {
        /// Optional tool filter (nginx, php, mariadb, mailpit, valkey, node, composer).
        tool: Option<String>,
        /// Output JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Show official download links and one-line install commands for portable binaries.
    #[command(alias = "sources")]
    Catalog {
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download, extract, and activate portable binaries directly from official sources.
    #[command(alias = "download")]
    Install {
        /// Target package (nginx, php, mariadb, mailpit, valkey/garnet, node, composer, cacert).
        tool: Option<String>,
        /// Optional version or branch prefix (e.g. 8.4, 11.4, 22). Overrides webcrate.toml [defaults].
        version: Option<String>,
        /// Release channel override (lts or latest). Defaults to webcrate.toml [defaults].channel.
        #[arg(long, value_enum)]
        channel: Option<CliChannel>,
        /// Download from a custom URL instead of auto-resolving.
        #[arg(long)]
        url: Option<String>,
        /// Install the core LEMP stack (nginx, php, mariadb, mailpit, cacert).
        #[arg(long)]
        stack: bool,
        /// Include Valkey/Garnet when using --stack.
        #[arg(long)]
        with_valkey: bool,
        /// Include Node.js when using --stack.
        #[arg(long)]
        with_node: bool,
        /// Include Composer PHAR when using --stack.
        #[arg(long)]
        with_composer: bool,
        /// Extract into lib/ without changing active version in webcrate.toml.
        #[arg(long)]
        no_activate: bool,
        /// Resolve and show the download URL without downloading.
        #[arg(long)]
        dry_run: bool,
    },
    /// Switch the active version of a tool and re-render configs.
    Use {
        /// Tool name (nginx, php, mariadb, mailpit, valkey, node, composer).
        tool: String,
        /// Folder ID or version prefix (e.g. 8.4, php-8.4.7-nts-Win32-vs17-x64).
        version: String,
        /// Restart the matching running service in the daemon after switching.
        #[arg(long)]
        restart: bool,
    },
    /// Manage generated configuration templates.
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// Start the background daemon (if needed) and launch services.
    #[command(alias = "up")]
    Start {
        /// Optional subset of services to start (nginx, php-cgi, mariadb, mailpit, valkey).
        services: Vec<String>,
    },
    /// Stop running services (and shut down the daemon when stopping all).
    #[command(alias = "down")]
    Stop {
        /// Optional subset of services to stop.
        services: Vec<String>,
        /// Keep the background daemon running after stopping all services.
        #[arg(long)]
        keep_daemon: bool,
    },
    /// Restart all or selected services.
    Restart {
        /// Optional subset of services to restart.
        services: Vec<String>,
    },
    /// Show status of the background daemon and managed services.
    Status {
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print recent lines from a service log.
    Logs {
        /// Service name (nginx, php-cgi, mariadb, mailpit, valkey).
        service: String,
        /// Number of trailing lines to show.
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
    },
    /// Manage virtual host sites (laravel, wordpress, proxy).
    Site {
        #[command(subcommand)]
        command: SiteCommands,
    },
    /// Generate conflict-free CLI shims inside shims/ (respects existing composer/npm/npx/pnpm).
    Shims {
        #[command(subcommand)]
        command: ShimsCommands,
    },
    /// Export PATH & portable cache environment variables for CMD, PowerShell, or Bash.
    Env {
        /// Target shell syntax.
        #[arg(long, value_enum, default_value_t = CliShell::Powershell)]
        shell: CliShell,
        /// Write shims/activate.cmd and shims/activate.ps1 instead of only printing.
        #[arg(long)]
        write: bool,
        /// Show which php/composer/laravel/node/npm/pnpm/mariadb binaries resolve on PATH.
        #[arg(long)]
        check: bool,
        /// Export portable cache env vars even for tools using system binaries.
        #[arg(long)]
        portable_caches: bool,
    },
    /// Manage Local Root CA and HTTPS site certificates (pure Rust, no OpenSSL needed).
    Tls {
        #[command(subcommand)]
        command: TlsCommands,
    },
    /// Inspect and synchronize WebCrate managed entries in Windows hosts file.
    Hosts {
        #[command(subcommand)]
        command: HostsCommands,
    },
    /// Audit Defender exclusions, IPv4/IPv6 localhost, ports, SSL CA, hosts, and shims.
    Doctor {
        /// Apply safe automatic fixes (directories, Local CA generation, shim sync).
        #[arg(long)]
        fix: bool,
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// Internal background daemon entrypoint.
    #[command(hide = true)]
    Daemon {
        #[command(subcommand)]
        command: DaemonCommands,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommands {
    /// Re-render nginx.conf, site configs, php.ini, php-cli.ini, my.ini, and valkey.conf.
    Render,
}

#[derive(Debug, Subcommand)]
enum ShimsCommands {
    /// Sync CLI shims in shims/ and refresh activate.cmd / activate.ps1.
    Sync {
        /// Override existing system binaries (composer, npm, npx, pnpm) on PATH.
        #[arg(long)]
        force: bool,
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// List current CLI tool resolution and shim conflicts.
    List {
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliChannel {
    Lts,
    Latest,
}

impl From<CliChannel> for ReleaseChannel {
    fn from(value: CliChannel) -> Self {
        match value {
            CliChannel::Lts => ReleaseChannel::Lts,
            CliChannel::Latest => ReleaseChannel::Latest,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliShell {
    Cmd,
    Powershell,
    Bash,
}

impl From<CliShell> for ShellKind {
    fn from(value: CliShell) -> Self {
        match value {
            CliShell::Cmd => ShellKind::Cmd,
            CliShell::Powershell => ShellKind::PowerShell,
            CliShell::Bash => ShellKind::Bash,
        }
    }
}

#[derive(Debug, Subcommand)]
enum TlsCommands {
    /// Generate the local WebCrate Root CA under etc/ssl/ if missing.
    Init,
    /// Issue a signed TLS certificate for one domain or all configured sites.
    Issue {
        /// Specific domain (omit to issue for all TLS-enabled sites).
        domain: Option<String>,
    },
    /// Trust the WebCrate Root CA in the Windows Root certificate store.
    Trust {
        /// Install into Local Machine Root store (requires Administrator).
        #[arg(long)]
        machine: bool,
    },
}

#[derive(Debug, Subcommand)]
enum HostsCommands {
    /// Check which site domains are present or missing in Windows hosts file.
    Status,
    /// Update the WebCrate managed block in Windows hosts file (requires Administrator).
    Sync,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPreset {
    Laravel,
    Wordpress,
    Proxy,
}

impl From<CliPreset> for SitePreset {
    fn from(value: CliPreset) -> Self {
        match value {
            CliPreset::Laravel => SitePreset::Laravel,
            CliPreset::Wordpress => SitePreset::WordPress,
            CliPreset::Proxy => SitePreset::Proxy,
        }
    }
}

#[derive(Debug, Subcommand)]
enum SiteCommands {
    /// Add a new site virtual host and render its Nginx config.
    Add(SiteAddArgs),
    /// List configured sites.
    List {
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove a configured site by name or domain.
    Remove { name_or_domain: String },
}

#[derive(Debug, Args)]
struct SiteAddArgs {
    /// Local domain name (e.g. app.test, api.local).
    domain: String,
    /// Site template preset.
    #[arg(long, value_enum)]
    preset: CliPreset,
    /// Optional document root (relative to workspace or absolute). Used by laravel/wordpress.
    #[arg(long, alias = "site-root")]
    docroot: Option<String>,
    /// Upstream URL (required for proxy preset, e.g. http://127.0.0.1:8080).
    #[arg(long)]
    upstream: Option<String>,
    /// Optional explicit site identifier name.
    #[arg(long)]
    name: Option<String>,
    /// Issue a local HTTPS certificate and enable SSL on this site immediately.
    #[arg(long)]
    tls: bool,
}

#[derive(Debug, Subcommand)]
enum DaemonCommands {
    /// Run the WebCrate supervisor daemon.
    Run {
        /// Enable verbose foreground logging to stderr.
        #[arg(long)]
        foreground: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let is_foreground_daemon = matches!(
        cli.command,
        Commands::Daemon {
            command: DaemonCommands::Run { foreground: true }
        }
    );
    if is_foreground_daemon {
        tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
            )
            .init();
    }

    let path_env = std::env::var("PATH").unwrap_or_default();

    match cli.command {
        Commands::Init { path, force } => {
            let target = path
                .or(cli.root)
                .unwrap_or(std::env::current_dir().context("cannot determine current directory")?);
            let (layout, config) = WorkspaceLayout::init(&target, force)?;
            let report = templates::render_all(&layout, &config)?;
            println!("Initialized WebCrate workspace at {}", layout.root().display());
            println!("  Config: {}", layout.config_file().display());
            println!("  Drop-in binaries folder: {}", layout.lib_dir().display());
            println!("  Rendered {} config file(s).", report.rendered_files.len());
            if !report.warnings.is_empty() {
                for w in &report.warnings {
                    println!("  Note: {w}");
                }
            }
            println!("\nNext steps:");
            println!("  1. View official links:  webcrate catalog");
            println!("  2. Download full stack:  webcrate install --stack");
            println!("     (or extract zips manually into lib/<tool>/<version>/)");
            println!("  3. Sync CLI shims:       webcrate shims sync");
            println!("  4. Start services:       webcrate start");
        }
        Commands::Catalog { json } => {
            let entries = catalog::official_catalog();
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else {
                println!(
                    "{:<10} {:<44} {}",
                    "TOOL", "OFFICIAL DOWNLOAD PAGE", "INSTALL COMMAND"
                );
                println!("{}", "-".repeat(86));
                for e in &entries {
                    println!("{:<10} {:<44} {}", e.id, e.official_page, e.install_cmd);
                    println!("           {} -> {}", e.notes, e.target_dir);
                }
            }
        }
        Commands::Install {
            tool,
            version,
            channel,
            url,
            stack,
            with_valkey,
            with_node,
            with_composer,
            no_activate,
            dry_run,
        } => {
            use std::io::Write;

            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let mut config = layout.load_config()?;
            let client = downloader::build_http_client()?;
            let effective_channel = channel
                .map(ReleaseChannel::from)
                .unwrap_or(config.defaults.channel);

            let plan: Vec<(CatalogTarget, Option<String>)> = if stack {
                let mut list = vec![
                    (CatalogTarget::Nginx, None),
                    (CatalogTarget::Php, None),
                    (CatalogTarget::MariaDb, None),
                    (CatalogTarget::Mailpit, None),
                    (CatalogTarget::Cacert, None),
                ];
                if with_valkey {
                    list.push((CatalogTarget::Valkey, None));
                }
                if with_node {
                    list.push((CatalogTarget::Node, None));
                }
                if with_composer {
                    list.push((CatalogTarget::Composer, None));
                }
                list
            } else {
                let Some(tool_str) = tool else {
                    bail!("Specify a package name (e.g. `webcrate install php 8.4`) or pass `--stack`. Run `webcrate catalog` to see available packages.");
                };
                vec![(CatalogTarget::from_str(&tool_str)?, version)]
            };

            if url.is_some() && plan.len() > 1 {
                bail!("--url can only be used when installing a single package.");
            }

            if dry_run {
                println!(
                    "Channel: {} (configure in webcrate.toml [defaults])",
                    effective_channel
                );
            }

            for (target, ver_opt) in plan {
                let pinned_ver = ver_opt
                    .or_else(|| config.defaults.get(target.as_str()).map(String::from));
                let artifact = if let Some(custom_url) = url.as_deref() {
                    downloader::artifact_from_custom_url(
                        target,
                        custom_url,
                        pinned_ver.as_deref(),
                    )?
                } else {
                    catalog::resolve_artifact(
                        &client,
                        target,
                        pinned_ver.as_deref(),
                        effective_channel,
                    )
                    .await?
                };

                if dry_run {
                    println!(
                        "[dry-run] {:<8} {} -> {}",
                        artifact.target.as_str(),
                        artifact.version,
                        artifact.download_url
                    );
                    println!("          target folder: {}", artifact.folder_name);
                    continue;
                }

                println!(
                    "Downloading {} ({}) from {}",
                    artifact.target, artifact.version, artifact.download_url
                );
                let mut last_pct: u64 = 101;
                let res = downloader::install_artifact(
                    &client,
                    &layout,
                    &mut config,
                    &artifact,
                    !no_activate,
                    |prog| {
                        let mb = prog.downloaded_bytes as f64 / (1024.0 * 1024.0);
                        if let Some(total) = prog.total_bytes {
                            if total > 0 {
                                let pct = (prog.downloaded_bytes * 100) / total;
                                if pct != last_pct && (pct % 5 == 0 || pct == 100) {
                                    last_pct = pct;
                                    let total_mb = total as f64 / (1024.0 * 1024.0);
                                    eprint!("\r  {mb:.1} / {total_mb:.1} MB ({pct}%)   ");
                                    let _ = std::io::stderr().flush();
                                }
                            }
                        } else {
                            eprint!("\r  {mb:.1} MB downloaded...   ");
                            let _ = std::io::stderr().flush();
                        }
                    },
                )
                .await?;
                eprintln!();
                let active_note = if res.activated { " [activated]" } else { "" };
                println!(
                    "  Installed {} -> {}{active_note}",
                    res.target,
                    res.installed_path.display()
                );
            }

            if !dry_run {
                println!("\nDone. Run `webcrate shims sync` and `webcrate start` to start.");
            }
        }
        Commands::List { tool, json } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let config = layout.load_config()?;
            if let Some(tool_name) = tool {
                let kind = ToolKind::from_str(&tool_name)?;
                let bins = scan_tool(&layout, &config, kind)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&bins)?);
                } else {
                    print_tool_bins(kind, &bins);
                }
            } else {
                let all = scan_all(&layout, &config)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&all)?);
                } else {
                    for (kind, bins) in &all {
                        print_tool_bins(*kind, bins);
                    }
                }
            }
        }
        Commands::Use {
            tool,
            version,
            restart,
        } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let mut config = layout.load_config()?;
            let kind = ToolKind::from_str(&tool)?;
            let selected = select_version(&layout, &mut config, kind, &version)?;
            let report = templates::render_all(&layout, &config)?;
            println!(
                "Activated {} -> {} ({})",
                kind,
                selected.id,
                selected.executable.display()
            );
            println!("Re-rendered {} config file(s).", report.rendered_files.len());
            for w in &report.warnings {
                println!("  Warning: {w}");
            }
            if restart {
                let svc = match kind {
                    ToolKind::Nginx => Some(ServiceKind::Nginx),
                    ToolKind::Php => Some(ServiceKind::PhpCgi),
                    ToolKind::MariaDb => Some(ServiceKind::MariaDb),
                    ToolKind::Mailpit => Some(ServiceKind::Mailpit),
                    ToolKind::Valkey => Some(ServiceKind::Valkey),
                    _ => None,
                };
                if let Some(service) = svc {
                    if let Ok(client) = DaemonClient::connect(&layout) {
                        let resp = client
                            .send(DaemonRequest::Restart {
                                services: vec![service],
                            })
                            .await?;
                        print_daemon_response(resp)?;
                    }
                }
            }
        }
        Commands::Config { command } => match command {
            ConfigCommands::Render => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let report = templates::render_all(&layout, &config)?;
                println!("Rendered {} file(s):", report.rendered_files.len());
                for f in &report.rendered_files {
                    println!("  - {}", f.display());
                }
                for w in &report.warnings {
                    println!("  Warning: {w}");
                }
                if let Ok(client) = DaemonClient::connect(&layout) {
                    if matches!(
                        client.send(DaemonRequest::Ping).await,
                        Ok(DaemonResponse::Ok { .. })
                    ) {
                        let _ = client
                            .send(DaemonRequest::Reload {
                                service: ServiceKind::Nginx,
                            })
                            .await;
                    }
                }
            }
        },
        Commands::Start { services } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let parsed = parse_services(&services)?;
            let exe = std::env::current_exe().context("cannot determine webcrate executable")?;
            let client = DaemonClient::ensure_started(&layout, &exe).await?;
            let resp = client
                .send(DaemonRequest::Start { services: parsed })
                .await?;
            print_daemon_response(resp)?;
        }
        Commands::Stop {
            services,
            keep_daemon,
        } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let parsed = parse_services(&services)?;
            let stop_all = parsed.is_empty();
            match DaemonClient::connect(&layout) {
                Ok(client) => {
                    let resp = client
                        .send(DaemonRequest::Stop { services: parsed })
                        .await?;
                    print_daemon_response(resp)?;
                    if stop_all && !keep_daemon {
                        let _ = client.send(DaemonRequest::Shutdown).await;
                        println!("WebCrate daemon stopped.");
                    }
                }
                Err(_) => {
                    println!("WebCrate daemon is not running.");
                }
            }
        }
        Commands::Restart { services } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let parsed = parse_services(&services)?;
            let exe = std::env::current_exe().context("cannot determine webcrate executable")?;
            let client = DaemonClient::ensure_started(&layout, &exe).await?;
            let resp = client
                .send(DaemonRequest::Restart { services: parsed })
                .await?;
            print_daemon_response(resp)?;
        }
        Commands::Status { json } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            match DaemonClient::connect(&layout) {
                Ok(client) => match client.send(DaemonRequest::Status).await {
                    Ok(DaemonResponse::Ok {
                        data: Some(status), ..
                    }) => {
                        if json {
                            println!("{}", serde_json::to_string_pretty(&status)?);
                        } else {
                            println!("Daemon: running (PID {}, IPC port {})", status.pid, client.port());
                            println!("Root:   {}", status.root);
                            print_services_table(&status.services);
                        }
                    }
                    Ok(DaemonResponse::Error { message }) => bail!("Daemon error: {message}"),
                    Ok(_) => println!("Daemon: running (PID {})", client.pid()),
                    Err(_) => print_offline_status(&layout, json)?,
                },
                Err(_) => print_offline_status(&layout, json)?,
            }
        }
        Commands::Logs { service, lines } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let kind = ServiceKind::from_str(&service)?;
            let log_path = kind.log_path(&layout);
            let output = tail_log(&log_path, lines)?;
            if output.is_empty() {
                println!("No log output yet at {}", log_path.display());
            } else {
                println!("{output}");
            }
        }
        Commands::Site { command } => match command {
            SiteCommands::Add(args) => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let mut config = layout.load_config()?;
                let site = SiteManager::add_site(
                    &layout,
                    &mut config,
                    AddSiteParams {
                        domain: args.domain,
                        preset: args.preset.into(),
                        name: args.name,
                        root: args.docroot,
                        upstream: args.upstream,
                        php_version: None,
                        tls: args.tls.then_some(true),
                    },
                )?;
                if args.tls {
                    let cert = tls::issue_site_cert(&layout, &config, &site.domain)?;
                    templates::render_nginx_sites(&layout, &config)?;
                    println!("  Issued TLS cert: {}", cert.cert_path.display());
                }
                println!(
                    "Added site '{}' ({}) with preset '{}'.",
                    site.name, site.domain, site.preset
                );
                let conf_file = layout
                    .etc_nginx_sites_dir()
                    .join(format!("{}.conf", site.name));
                println!("  Nginx config: {}", conf_file.display());
                if let Ok(client) = DaemonClient::connect(&layout) {
                    if let Ok(DaemonResponse::Ok { .. }) = client
                        .send(DaemonRequest::Reload {
                            service: ServiceKind::Nginx,
                        })
                        .await
                    {
                        println!("  Reloaded Nginx.");
                    }
                }
            }
            SiteCommands::List { json } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let sites = SiteManager::list_sites(&config);
                if json {
                    println!("{}", serde_json::to_string_pretty(sites)?);
                } else if sites.is_empty() {
                    println!("No sites configured. Use `webcrate site add <domain> --preset <laravel|wordpress|proxy>`.");
                } else {
                    println!("{:<20} {:<25} {:<12} {}", "NAME", "DOMAIN", "PRESET", "TARGET");
                    println!("{}", "-".repeat(78));
                    for s in sites {
                        let target = s
                            .root
                            .as_deref()
                            .or(s.upstream.as_deref())
                            .unwrap_or("-");
                        println!(
                            "{:<20} {:<25} {:<12} {}",
                            s.name,
                            s.domain,
                            s.preset.as_str(),
                            target
                        );
                    }
                }
            }
            SiteCommands::Remove { name_or_domain } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let mut config = layout.load_config()?;
                let removed = SiteManager::remove_site(&layout, &mut config, &name_or_domain)?;
                println!("Removed site '{}' ({}).", removed.name, removed.domain);
                if let Ok(client) = DaemonClient::connect(&layout) {
                    let _ = client
                        .send(DaemonRequest::Reload {
                            service: ServiceKind::Nginx,
                        })
                        .await;
                }
            }
        },
        Commands::Shims { command } => match command {
            ShimsCommands::Sync { force, json } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let report = shims::sync_shims(&layout, &config, force, &path_env)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!("Synced CLI shims in {}:", layout.shims_dir().display());
                    for entry in &report.entries {
                        match &entry.status {
                            ShimStatus::Generated {
                                target,
                                shadowed_system,
                                ..
                            } => {
                                let warn = shadowed_system
                                    .as_ref()
                                    .map(|p| format!(" [overrides {}]", p.display()))
                                    .unwrap_or_default();
                                println!(
                                    "  [gen]     {:<12} -> {}{}",
                                    entry.name,
                                    target.display(),
                                    warn
                                );
                            }
                            ShimStatus::SkippedSystemExists { system_path } => {
                                println!(
                                    "  [skip]    {:<12} (using existing {})",
                                    entry.name,
                                    system_path.display()
                                );
                            }
                            ShimStatus::Inactive { system_path } => {
                                let note = system_path
                                    .as_ref()
                                    .map(|p| format!(" (system: {})", p.display()))
                                    .unwrap_or_else(|| " (no active binary)".to_string());
                                println!("  [off]     {:<12}{note}", entry.name);
                            }
                        }
                    }
                    println!("  Activate CMD:        {}", report.activate_cmd.display());
                    println!("  Activate PowerShell: {}", report.activate_ps1.display());
                }
            }
            ShimsCommands::List { json } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let resolutions = shims::check_cli_resolution(&layout, &path_env);
                if json {
                    println!("{}", serde_json::to_string_pretty(&resolutions)?);
                } else {
                    println!("{:<12} {:<10} {}", "COMMAND", "SOURCE", "RESOLVED PATH");
                    println!("{}", "-".repeat(78));
                    for r in &resolutions {
                        let path = r
                            .resolved_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "-".to_string());
                        println!("{:<12} {:<10} {}", r.command, r.source, path);
                    }
                }
            }
        },
        Commands::Env {
            shell,
            write,
            check,
            portable_caches,
        } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let config = layout.load_config()?;
            if check {
                let resolutions = shims::check_cli_resolution(&layout, &path_env);
                println!("{:<12} {:<10} {}", "COMMAND", "SOURCE", "RESOLVED PATH");
                println!("{}", "-".repeat(78));
                for r in &resolutions {
                    let path = r
                        .resolved_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "-".to_string());
                    println!("{:<12} {:<10} {}", r.command, r.source, path);
                }
                return Ok(());
            }

            let plan = shims::build_env_plan(&layout, &config, &path_env, portable_caches);
            if write {
                let shims_dir = layout.shims_dir();
                std::fs::create_dir_all(&shims_dir)?;
                let cmd_path = shims_dir.join("activate.cmd");
                let ps1_path = shims_dir.join("activate.ps1");
                std::fs::write(
                    &cmd_path,
                    format!(
                        "@echo off\r\n{}\r\n",
                        plan.render_shell_script(ShellKind::Cmd)
                            .replace('\n', "\r\n")
                    ),
                )?;
                std::fs::write(
                    &ps1_path,
                    format!("{}\n", plan.render_shell_script(ShellKind::PowerShell)),
                )?;
                println!("Wrote {} and {}", cmd_path.display(), ps1_path.display());
            } else {
                println!("{}", plan.render_shell_script(shell.into()));
            }
        }
        Commands::Tls { command } => match command {
            TlsCommands::Init => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let ca = tls::ensure_ca(&layout, &config)?;
                if ca.created {
                    println!("Created Local Root CA: {}", ca.cert_path.display());
                } else {
                    println!("Local Root CA already exists: {}", ca.cert_path.display());
                }
                println!("Run `webcrate tls trust` to add it to the Windows Root store.");
            }
            TlsCommands::Issue { domain } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                if let Some(d) = domain {
                    let cert = tls::issue_site_cert(&layout, &config, &d)?;
                    println!("Issued certificate for {}:", cert.domain);
                    println!("  Cert: {}", cert.cert_path.display());
                    println!("  Key:  {}", cert.key_path.display());
                } else {
                    let issued = tls::issue_all_sites(&layout, &config)?;
                    println!("Issued {} site certificate(s).", issued.len());
                    for cert in &issued {
                        println!("  - {} -> {}", cert.domain, cert.cert_path.display());
                    }
                }
                templates::render_nginx_sites(&layout, &config)?;
            }
            TlsCommands::Trust { machine } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let ca = tls::ensure_ca(&layout, &config)?;
                let msg = tls::trust_ca_windows(&ca.cert_path, machine)?;
                println!("{msg}");
            }
        },
        Commands::Hosts { command } => match command {
            HostsCommands::Status => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let domains: Vec<String> = config.sites.iter().map(|s| s.domain.clone()).collect();
                let st = hosts::check_hosts(Path::new(WINDOWS_HOSTS_PATH), &domains)?;
                println!("Hosts file: {}", st.hosts_path);
                if st.present.is_empty() && st.missing.is_empty() {
                    println!("  No site domains configured.");
                } else {
                    if !st.present.is_empty() {
                        println!("  Present: {}", st.present.join(", "));
                    }
                    if !st.missing.is_empty() {
                        println!("  Missing: {}", st.missing.join(", "));
                    }
                    if !st.extra_managed.is_empty() {
                        println!("  Extra (stale managed): {}", st.extra_managed.join(", "));
                    }
                }
            }
            HostsCommands::Sync => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                let config = layout.load_config()?;
                let domains: Vec<String> = config.sites.iter().map(|s| s.domain.clone()).collect();
                match hosts::sync_hosts(Path::new(WINDOWS_HOSTS_PATH), &domains)? {
                    HostsSyncResult::Updated {
                        added,
                        removed,
                        total,
                    } => println!(
                        "Updated hosts file (+{added}, -{removed}, {total} managed domain(s))."
                    ),
                    HostsSyncResult::Unchanged { total } => {
                        println!("Hosts file already up to date ({total} managed domain(s)).")
                    }
                }
            }
        },
        Commands::Doctor { fix, json } => {
            let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
            let config = layout.load_config()?;
            let report = doctor::run_doctor(&layout, &config, fix, &path_env)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for c in &report.checks {
                    let badge = match c.status {
                        CheckStatus::Ok => "[OK]  ",
                        CheckStatus::Warn => "[WARN]",
                        CheckStatus::Fail => "[FAIL]",
                    };
                    let fixed = if c.fixed { " (fixed)" } else { "" };
                    println!("{badge} {}{fixed}", c.title);
                    println!("       {}", c.detail);
                    if let Some(hint) = &c.fix_hint {
                        println!("       Hint: {hint}");
                    }
                }
            }
        }
        Commands::Daemon { command } => match command {
            DaemonCommands::Run { .. } => {
                let layout = WorkspaceLayout::discover(cli.root.as_deref())?;
                run_daemon(layout).await?;
            }
        },
    }

    Ok(())
}

fn parse_services(names: &[String]) -> Result<Vec<ServiceKind>> {
    let mut out = Vec::new();
    for name in names {
        out.push(ServiceKind::from_str(name)?);
    }
    Ok(out)
}

fn print_tool_bins(kind: ToolKind, bins: &[webcrate_core::InstalledBinary]) {
    println!("{kind}:");
    if bins.is_empty() {
        println!("  (none installed)");
        return;
    }
    for bin in bins {
        let marker = if bin.active { "*" } else { " " };
        let variant = bin
            .variant
            .as_deref()
            .map(|v| format!(" [{v}]"))
            .unwrap_or_default();
        let ver = bin
            .version
            .as_deref()
            .map(|v| format!(" (v{v})"))
            .unwrap_or_default();
        println!("  {marker} {}{}{}", bin.id, ver, variant);
    }
}

fn print_services_table(services: &[ServiceStatus]) {
    println!(
        "\n{:<10} {:<10} {:<12} {:<12} {:<8} {}",
        "SERVICE", "STATE", "PORTS", "PIDS", "WORKERS", "VERSION"
    );
    println!("{}", "-".repeat(78));
    for svc in services {
        let ports = if svc.ports.is_empty() {
            "-".to_string()
        } else {
            svc.ports
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let pids = if svc.pids.is_empty() {
            "-".to_string()
        } else {
            svc.pids
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let workers = if svc.workers_desired > 0 {
            format!("{}/{}", svc.workers_ready, svc.workers_desired)
        } else {
            "-".to_string()
        };
        let ver = svc.active_version.as_deref().unwrap_or("-");
        println!(
            "{:<10} {:<10} {:<12} {:<12} {:<8} {}",
            svc.service.as_str(),
            svc.state.to_string(),
            ports,
            pids,
            workers,
            ver
        );
        if let Some(err) = &svc.last_error {
            println!("           error: {err}");
        }
    }
}

fn print_offline_status(layout: &WorkspaceLayout, json: bool) -> Result<()> {
    let services: Vec<ServiceStatus> = ServiceKind::all_startup_order()
        .iter()
        .map(|k| ServiceStatus::stopped(*k))
        .collect();
    if json {
        let payload = serde_json::json!({
            "daemon": "stopped",
            "root": layout.root().to_string_lossy(),
            "services": services,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        println!("Daemon: stopped");
        println!("Root:   {}", layout.root().display());
        let stopped_all = services.iter().all(|s| s.state == ServiceState::Stopped);
        if stopped_all {
            print_services_table(&services);
        }
    }
    Ok(())
}

fn print_daemon_response(resp: DaemonResponse) -> Result<()> {
    match resp {
        DaemonResponse::Ok { message, data } => {
            if let Some(msg) = message {
                println!("{msg}");
            }
            if let Some(status) = data {
                print_services_table(&status.services);
            }
            Ok(())
        }
        DaemonResponse::Error { message } => bail!("{message}"),
    }
}
