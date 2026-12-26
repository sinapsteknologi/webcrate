# WebCrate

Portable, drop-in web development environment for Windows built in Rust.

## Workspace Architecture

- `crates/core` (`webcrate-core`): Reusable library with zero CLI coupling (ready for a future Tauri GUI):
  - Portable directory layout (`layout.rs`) with Windows `\\?\` verbatim prefix stripping
  - TOML config schema and atomic persistence (`config.rs`)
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
<root>/
  webcrate.toml
  lib/        # drop-in extracted binaries: nginx/, php/, mariadb/, mailpit/, valkey/, node/, composer/
  etc/        # dynamically rendered configs: nginx/sites/, php/, mariadb/, valkey/, ssl/certs/
  data/       # runtime state: mariadb/, valkey/, mailpit/, cache/, nginx/temp/, php/{sessions,tmp,opcache}, logs/, run/
  shims/      # conflict-free CLI shims + activate.cmd / activate.ps1
  www/        # default web root
```

## Quick Start

```powershell
# 1. Build WebCrate
cargo build --workspace

# 2. Initialize a portable workspace
.\target\debug\webcrate.exe init D:\webcrate

# 3. Extract portable binaries into D:\webcrate\lib\<tool>\<version>\
# 4. Discover and activate versions
.\target\debug\webcrate.exe --root D:\webcrate list
.\target\debug\webcrate.exe --root D:\webcrate use php 8.4
.\target\debug\webcrate.exe --root D:\webcrate use nginx 1.26
.\target\debug\webcrate.exe --root D:\webcrate use mariadb 11.4
.\target\debug\webcrate.exe --root D:\webcrate use mailpit 1.21
.\target\debug\webcrate.exe --root D:\webcrate use valkey 8.0   # optional (Valkey or Garnet)

# 5. Generate conflict-free shims (respects existing system composer/npm/npx/pnpm)
.\target\debug\webcrate.exe --root D:\webcrate shims sync
.\target\debug\webcrate.exe --root D:\webcrate env --shell powershell | Invoke-Expression
# Or in CMD: call D:\webcrate\shims\activate.cmd
# Verify which binaries resolve (including `laravel new`):
.\target\debug\webcrate.exe --root D:\webcrate env --check

# 6. Add sites (with optional local HTTPS)
.\target\debug\webcrate.exe --root D:\webcrate site add myapp.test --preset laravel --docroot www/myapp --tls
.\target\debug\webcrate.exe --root D:\webcrate site add blog.test --preset wordpress --docroot www/blog --tls
.\target\debug\webcrate.exe --root D:\webcrate site add api.test --preset proxy --upstream http://127.0.0.1:8080 --tls

# 7. Trust local HTTPS CA & sync hosts file (Admin terminal for hosts sync)
.\target\debug\webcrate.exe --root D:\webcrate tls trust
.\target\debug\webcrate.exe --root D:\webcrate hosts sync

# 8. Diagnostics & start/stop services
.\target\debug\webcrate.exe --root D:\webcrate doctor
.\target\debug\webcrate.exe --root D:\webcrate up
.\target\debug\webcrate.exe --root D:\webcrate status
.\target\debug\webcrate.exe --root D:\webcrate down
```
