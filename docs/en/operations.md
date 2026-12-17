# Configuration and operations

[Home](../../README.en.md) · [中文](../zh-CN/operations.md) · [CLI](cli.md) · [Architecture](architecture.md)

## Files and directories

The paths below follow XDG environment overrides. Run the service as the user who owns the configuration, state and installation.

| Default path | Contents |
|---|---|
| `~/.config/loqpal/settings.toml` | Model and engine roots, listeners, probes, translation and animation source |
| `~/.config/loqpal/registry.json` | Frameworks, models, supported contexts and defaults |
| `~/.config/loqpal/initial.json` | First controller start only. Use `loqpal use` for everyday changes |
| `~/.config/loqpal/apikey` | Initial key file, mode 0600. Relative key paths resolve inside the configuration directory |
| `~/.local/state/loqpal/` | Controller-owned selection, operation history and last successful plan |
| `$XDG_RUNTIME_DIR/loqpal/` | Active plan, locks, per-run files and readiness records |
| `~/.local/share/loqpal/` | Installation records, rollback copies and frame bundles |

### Add a model

1. Set `MODELS_DIR` and `PROJECT_DIR` under `[paths]` in `settings.toml`. Paths accept absolute paths, `~/` and explicitly defined variables such as `${MODELS_DIR}/model.basalt`.
2. Use the [Basalt example](../../defaults/registry.example.json) or [dual-engine example](../../defaults/registry.dual.json). Check `executable` and `cwd` under `frameworks`. Basalt needs its engine binary and a working directory with the `serve` package. Strata needs its virtual environment's Python and a working directory containing `serve.server`.
3. Give each entry under `models` a unique ID. Provide `pack` and `alias` for Basalt or `config` for Strata. The model's `contexts` reference top-level context IDs. Choose a supported `defaultContext`. If you change IDs, also check `defaultModel` and the initial selection.
4. Run `loqpal validate` and `loqpal doctor --json`. If the controller is running, use `loqpal reload`, then `loqpal apply` when ready. Switch to a valid replacement before removing the selected model.

## Networking and translation

For translation, use `--with-translation` at installation and initialization. With an existing configuration, set `enabled = true` under `[translation]`, install the service dependency, reload and apply. The proxy is native Rust built into the binary and connects to the selected inference port over loopback; no separate Python environment is required.

| Route | Purpose |
|---|---|
| Inference `/health`, `/v1/models` | Health and model discovery. With a key configured, model discovery requires Bearer authentication |
| Translation `POST /translate` or `POST /` | JSON body with `source_lang`, `target_lang`, `text_list` and optional `placeholders` |
| Translation `/v1` | Model discovery and chat. Thinking is off by default. Explicit template parameters are preserved |
| Translation `/pdf2zh/v1` | PDF client base path with thinking forced off. Streaming is supported |

The proxy supplies the server's key. For remote inference with local translation, run `loqpal set mt-remote off --apply`. Keep the authenticated upstream proxy off untrusted networks.

## Desktop and autostart

Run `systemctl --user enable --now loqpal-backend.service` to start the controller at login. Start a model on demand with `loqpal on`.

| Frontend | Installation and use |
|---|---|
| Plasma 6 | Run `./install.sh --with-plasma` and add the Loqpal desktop widget |
| Quickshell | Run `./install.sh --with-quickshell`, then `quickshell -c loqpal` |
| DMS | Run `./install.sh --with-dms` and enable the plugin in the host |

Animations require transparent WebM files you have permission to use and FFmpeg with VP9 alpha support. Set `source` under `[assets]`, defaulting to `~/Videos/loqpal`. See [acts.json](../../defaults/acts.json) for filenames and crop bounds. Place complete `acts.json` and `seasons.json` files in the configuration directory to override the built-in definitions, then rebuild. Service controls work without frames.

```bash
loqpal acts build --phase p1
loqpal acts check
```

## Troubleshooting

| Symptom or code | Action |
|---|---|
| Remote page unreachable | Compare the saved settings with `active` in `loqpal set --json`. Inspect listeners with `ss -ltn`. Check the host's `/health` locally and remotely before checking network rules |
| `BACKEND_UNAVAILABLE` | Check your session bus and `systemctl --user status loqpal-backend.service` |
| Widget shows the backend as not running after a reboot | The controller is not enabled for autostart. Run `systemctl --user enable --now loqpal-backend.service`; the model itself remains on-demand |
| `AUTH_CONFIG_INVALID`, `LAN_AUTH_REQUIRED` | Check the key path and permissions. Set a nonempty key with `loqpal set api-key` |
| `TARGET_NOT_EMPTY` | Existing configuration differs. Inspect and edit it directly. Initialization preserves it |
| `PENDING_SELECTION`, `RELOAD_REQUIRED` | Compare `selected` and `running`. Resolve pending model changes. Reload manual edits first |
| `BUSY`, `ACTIVITY_UNKNOWN` | Let requests finish and check the model's metrics before retrying |
| `PORT_CONFLICT`, `PROXY_PORT_CONFLICT` | Identify the listener and port. Select a free port using `loqpal set` |
| `PROXY_NOT_LINKED` | Install the unit dependency with `./install.sh --with-translation` |
| `START_LIMIT` | Inference allows three starts in 30 minutes. Inspect logs, wait for the limit to clear and apply changes together |

## Updates and removal

Update while idle. Wait for inference to stop successfully before replacing files and restarting the controller. The installer retains optional components. Run the final command only if you want inference running.

```bash
loqpal off
./install.sh
systemctl --user restart loqpal-backend.service
loqpal on
```

Run `./install.sh --rollback` to restore the previous installation files. Configuration is kept separately.

Stop the model and disable the controller before removal. Uninstallation preserves models, configuration and user data.

```bash
loqpal off
systemctl --user disable --now loqpal-backend.service
./uninstall.sh
```
