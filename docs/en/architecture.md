# Architecture and verification

[Home](../../README.en.md) · [中文](../zh-CN/architecture.md) · [CLI](cli.md) · [Operations](operations.md)

## Components

Each user session has one controller. Desktop clients can close at any time. The systemd user manager owns process lifetimes, and HTTP clients connect directly to the engine or the translation proxy.

```text
Quickshell / DMS ── CLI ──┐
Plasma ───────────────────┴─ session D-Bus ── loqpal-backend.service (tray)
                                                          │
                                                    systemd --user
                                                          │
HTTP ── 8571 ── loqpal-server.service (Basalt / Strata) ──┤
                       ↑ loopback                         │
HTTP ─ 30002 ── loqpal-mt.service (optional) ─────────────┘
```

The diagram shows default ports. See [Operations](operations.md) for network access and proxy permissions.

| Source | Responsibilities |
|---|---|
| `crates/core` | Configuration constraints, model selection, engine arguments, metrics parsing and lifecycle transitions |
| `crates/loqpal/src/main.rs`, `settings.rs`, `storage.rs` | CLI, configuration, file locks and atomic writes |
| `bus.rs`, `control.rs` | Session bus, tray, serialized requests, operation history and snapshots |
| `runtime.rs`, `systemd/` | Run plans, unit and port ownership, launch, readiness and cleanup |
| `adapters/` | Python authentication code bundled into the binary; the translation proxy is native Rust. Each request reads the key once. Existing streams keep their authorization |
| `defaults/`, `assets.rs`, `qml/`, `frontends/` | Templates, frame packages, shared animations and desktop host integration |

## State and control

The session bus name is `io.github.gch.loqpal`, the object path is `/io/github/gch/loqpal` and the interface is `io.github.gch.loqpal.Control2`. Plasma and the CLI exchange JSON strings over D-Bus. Quickshell and DMS subscribe through `loqpal watch --jsonl`.

1. Clients read `GetSnapshot`, subscribe to `Changed` and order updates by `seq` within each `epoch`. They call `GetCatalog` or `GetScene` when the corresponding version changes.
2. `Submit` carries a `requestId` and an `expectedRevision`. The controller serializes requests, rejects stale writes and returns recorded results on identical retries. Query `GetOperation` to distinguish acceptance from completion or failure.
3. `selected` is the persisted target. `running` describes the identified instance. After manual edits, use `loqpal reload` to accept the files. Listener changes through `loqpal set` trigger a reload attempt. Use `loqpal apply` to update a running instance.
4. Before a switch, the controller checks files, credentials, port ownership and active requests. It asks systemd to stop the service, waits for the previous control group to empty, then starts the new plan. It verifies the plan, unit invocation and readiness probes against the target model. An explicit `loqpal off` can cancel a pending start.
5. On recovery, the controller compares the recorded operation stage with unit state to avoid starting twice. Reconnecting clients fetch a fresh snapshot and query uncertain outcomes by ID.

## Verification and packaging

Run these checks at the source root with the build toolchain, Bash, jq and Python 3.11 or newer. They use isolated directories and require no GPU.

```bash
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p loqpal
./tests/cli.sh
./tests/install.sh
python3 -B tests/check_resources.py
python3 -B tests/live_contract.py
python3 -B tests/check_docs.py
```

Process integration requires `dbus-run-session` and permission to bind local sockets. It uses a private bus, a simulated service manager and HTTP engine fixtures.

```bash
cargo build --locked -p loqpal --features fixture-manager
./tests/integration.sh
```

| Optional check | Requirements and effects |
|---|---|

| `cargo test --workspace --locked -- --include-ignored` | Also import the local sample engines' Python modules with synthetic model state |
| `./tests/desktop.sh --render` | Requires Plasma 6, Qt 6 development tools and configured media. Writes offscreen previews to `target/desktop-preview/` |
| `./tests/host.sh` | Read-only inspection of installed configuration, selection, ports and units |
| `python3 tests/live.py` | Read-only preflight. Requires the dual preset, translation enabled, Basalt 1M selected and all three units stopped |
| `python3 tests/live.py --run --switch` | Uses the GPU to start Basalt 1M, Strata 512K and 256K in sequence. Reserve three starts and verify the units are stopped and the selection restored afterwards |

Run `./package.sh` to build the installer. In `dist/`, run `sha256sum -c *.sha256` to verify the archive. The release installs without Cargo. The source tree contains the test scripts.

Use `./tests/package.sh` to check packaging, checksums, installation, updates and removal in an isolated directory.
