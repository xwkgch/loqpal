# Loqpal

[中文](README.md) · [CLI reference](docs/en/cli.md) · [Configuration and operations](docs/en/operations.md) · [Architecture](docs/en/architecture.md)

Loqpal manages local language model servers on Linux and doubles as a desktop companion. A single Rust binary carries the CLI, service backend, native translation proxy and animation asset pipeline, and exposes one state/control contract over the session D-Bus to the CLI, tray and Plasma / DMS / Quickshell frontends.

![Desktop widget running: Basalt idle with context and GPU/memory stats](docs/images/widget-ready.png)
![After switching framework: Strata with live decode/prefill throughput](docs/images/widget-busy.png)

## Features

- **Single binary**: CLI, controller, SNI tray, native translation proxy and frame-asset pipeline in one executable; no system Python / PyQt dependency.
- **Multi-engine cascade**: a declarative registry manages frameworks (Basalt / Strata), models and contexts; `loqpal use` follows and clamps automatically, so adding a model is data-only.
- **Live observability**: GPU / VRAM / RAM, decode and prefill throughput (tok/s), health and readiness probes, pushed over D-Bus to every frontend.
- **Desktop pet widget**: bounded-memory A1-lite frame animation with state / time / season / event / random triggers; KDE Plasma, DMS and Quickshell forms share one QML core.
- **Translation proxy**: native Rust, compatible with Immersive Translate and pdf2zh; loopback is keyless, remote callers must present the service key.
- **Safe and robust**: keys never on the command line, 0600 files, key mandatory for LAN exposure, atomic writes and locks, an idempotent control protocol (requestId / expectedRevision) with crash recovery.

## Architecture

```text
Quickshell / DMS ── CLI ──┐
Plasma ───────────────────┴─ session D-Bus ── loqpal-backend.service (tray)
                                                      │ systemd --user
HTTP ── 8571 ── loqpal-server.service (Basalt/Strata) ◄┤
                       ↑ loopback                      │
HTTP ─ 30002 ── loqpal-mt.service (native proxy) ──────┘
```

One controller per user session; systemd owns process lifetimes; HTTP clients connect directly to the engine or the proxy. See [architecture](docs/en/architecture.md).

## Install and quick start

Requires Linux, systemd user services, a session D-Bus and cgroup v2. Run from the extracted package or a source checkout:

```bash
./install.sh
export PATH="$HOME/.local/bin:$PATH"
loqpal init
loqpal set api-key
systemctl --user enable --now loqpal-backend.service
loqpal on
loqpal status
```

`loqpal init` generates an independent random key; `loqpal set api-key` sets the client key. Remote access is on by default; use `--local-only` for local-only. See the [CLI reference](docs/en/cli.md).

## Development and release

```bash
cargo test --workspace --locked
./package.sh
```

The release archive and SHA-256 land in `dist/`. Supply your own models, engines, personal settings and animation assets.

## Artwork and licensing

- The program bundles no animation assets: frame packs are built locally from user-supplied transparent WebM via `loqpal acts build`.
- The character in the screenshots comes from the user's local asset library and is shown for demonstration only; confirm its licensing and attribution before any public release or redistribution.
- Loqpal is an unofficial project, unrelated to Alibaba Group.