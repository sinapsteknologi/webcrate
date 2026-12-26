# WebCrate

Portable, drop-in web development environment for Windows built in Rust.

## Workspace Architecture

- `crates/core` (`webcrate-core`): Reusable library with zero CLI coupling (ready for a future Tauri GUI):
  - Portable directory layout (`layout.rs`) with Windows `\\?\` verbatim prefix stripping
  - TOML config schema and atomic persistence (`config.rs`)
  - Official library catalog & live LTS-first URL resolver (`catalog.rs`)
  - Streaming downloader & Zip-Slip-safe extractor (`downloader.rs`)
  - Drop-in binary scanner & version switcher (`scanner.rs`)
  - Dynamic config template renderer (`templates.rs`) for `nginx.conf`, site vhosts (HTTP + HTTPS), `php.ini`, `php-cli.ini`, `my.ini`, and `valkey.conf`
  - Site preset manager (`sites.rs`) for `laravel`, `wordpress`, and `proxy`
  - Windows Job Object process isolation (`process/`)
  - Service controllers (`services/`) for Nginx, PHP-CGI pool, MariaDB (auto-init & safe shutdown), Mailpit, and Valkey/Garnet
  - Loopback JSON-line background supervisor daemon & IPC client (`daemon/`)
  - Conflict-free CLI shims & shell PATH exporter (`shims.rs`)
  - Pure-Rust local Root CA & per-site TLS certificates (`tls.rs`)
  - Idempotent Windows hosts file manager (`hosts.rs`)
  - System diagnostics & safe auto-fixer (`doctor.rs`)
- `crates/cli` (`webcrate`): Thin `clap` CLI wrapper around `webcrate-core`.

## Portable Workspace Layout

```text
<working-dir>/
  webcrate.exe    # deployed binary (repo source can stay separate)
  webcrate.toml   # ports, [defaults] channel/pins, active versions, sites
  lib/            # drop-in binaries: nginx/, php/, mariadb/, mailpit/, valkey/, node/, composer/
  etc/            # dynamically rendered configs: nginx/sites/, php/, mariadb/, valkey/, ssl/certs/
  data/           # runtime state: mariadb/, valkey/, mailpit/, cache/, nginx/temp/, php/{sessions,tmp,opcache}, logs/, run/
  shims/          # conflict-free CLI shims + webcrate.cmd + activate.cmd / activate.ps1
  www/            # default web root
```

## Quick Start

### 1. Deploy to a portable working directory (one time from this repo)

```powershell
# Builds release webcrate.exe, deploys to D:\webcrate, runs init & shims sync
powershell -ExecutionPolicy Bypass -File .\setup.ps1 -Path D:\webcrate -AddToUserPath
```

*(Optional flags: `-DebugBuild` for faster compile during development. Alternative global install: `cargo install --path crates/cli`.)*

### 2. Work entirely from `D:\webcrate`

Open a new terminal (if you used `-AddToUserPath`) or run `.\shims\activate.ps1` / `call .\shims\activate.cmd`:

```powershell
cd D:\webcrate

# See official download links
webcrate catalog

# Download, extract, and activate latest LTS stack automatically
webcrate install --stack
# Optional extras: --with-valkey --with-node --with-composer
# Override channel (--channel latest) or pin versions in webcrate.toml [defaults]
webcrate install php 8.4
webcrate install --dry-run --stack

# Sync conflict-free CLI shims (respects existing system composer/npm/npx/pnpm)
webcrate shims sync
webcrate env --check

# Add sites (with optional local HTTPS)
webcrate site add myapp.test --preset laravel --docroot www/myapp --tls
webcrate site add blog.test --preset wordpress --docroot www/blog --tls
webcrate site add api.test --preset proxy --upstream http://127.0.0.1:8080 --tls

# Trust local HTTPS CA & sync hosts file (Admin terminal for hosts sync)
webcrate tls trust
webcrate hosts sync

# Diagnostics & lifecycle commands (aliases: up/down)
webcrate doctor
webcrate start
webcrate status
webcrate restart
webcrate stop
```

## Configuration (`webcrate.toml`)

- **`[defaults]`**: set `channel = "lts"` (default) or `"latest"`, and optionally pin versions (`php = "8.4"`, `mariadb = "11.4"`, `node = "22"`).
- **`[services.*]`**: configure ports for Nginx (`http_port`, `https_port`), PHP-CGI pool (`fastcgi_base_port`, `pool_size`), MariaDB (`port`), Mailpit (`smtp_port`, `ui_port`), and Valkey/Garnet (`port`).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
