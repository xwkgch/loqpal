# CLI reference

[Home](../../README.en.md) · [中文](../zh-CN/cli.md) · [Configuration and troubleshooting](operations.md) · [Architecture](architecture.md)

Running `loqpal` without arguments displays status. Use `loqpal --help` for the command list or a subcommand such as `loqpal set --help` for its options. The model names below come from the dual-engine example.

## Initialization and diagnostics

| Command | Behavior |
|---|---|
| `loqpal init` | Create a Basalt example, initial selection and private random key in an empty configuration directory. Repeating with the same configuration preserves the key |
| `loqpal init --dry-run` | Preview without writing files. Combine with other initialization options |
| `loqpal init --with-strata` | Use the dual-engine template with three models and four supported model/context combinations |
| `loqpal init --with-translation` | Enable translation. Also pass `--with-translation` to the installer |
| `loqpal init --local-only` | Set both addresses to `127.0.0.1` |
| `loqpal validate` | Check configuration structure, initial selection and animation definitions |
| `loqpal doctor --json` | Inspect units, port ownership, dependencies and per-selection errors. Check `slots[].error` as well as the exit code |
| `loqpal list`, `loqpal model list` | List frameworks, models and contexts. Fall back to the local configuration when the controller is unavailable |
| `loqpal model scan ~/Models` | List JSON, Basalt and GGUF candidates directly under the directory. Registration is manual |

## Services and model selection

| Command | Behavior |
|---|---|
| `loqpal status` | Inspect the selected and running model, metrics and diagnostics |
| `loqpal status --offline` | Read the selection on disk. Runtime status is unknown |
| `loqpal on` | Start the selected model. A ready instance keeps running; a sleeping one is woken |
| `loqpal off` | Cancel any pending switch and stop the managed service. This may interrupt requests |
| `loqpal sleep` | Sleep: offload VRAM state into memory, restored in seconds, service stays alive. Basalt uses a driver checkpoint that keeps the process, sessions and expert placement, holding the card until an explicit `wake`; Strata has no such capability and maps to `unload` (hibernate) |
| `loqpal wake` | Wakes a sleeping model and restores VRAM. Basalt restores from the in-memory checkpoint, or reloads when the engine process was unloaded; Strata reloads |
| `loqpal unload` | Hibernate: end the engine process, releasing VRAM and memory entirely, service stays alive. Basalt uses `/v1/unload`; Strata matches `sleep` |
| `loqpal load` | Reloads the model. Basalt uses `/v1/load`; Strata matches `wake` |
| `loqpal restart` | Restart a running managed instance |
| `loqpal reload` | Validate and accept manual edits to settings and the model catalog while keeping the current instance |
| `loqpal apply` | Apply the accepted configuration and selection to the running instance |
| `loqpal restore` | Start the last successful plan if the configuration and inputs still match |
| `loqpal log` | Show the last 60 inference log entries and follow new ones. Exit with Ctrl+C |
| `loqpal serve --no-tray` | Run the controller in the foreground. Omit `--no-tray` for a tray icon. Only one controller can run per session |

When the model is released, the status phase is `asleep`. Terminology: sleep means offloading VRAM state into memory (the Basalt driver checkpoint, restored in seconds); hibernate means releasing VRAM and memory entirely (ending the engine process; restoring needs a reload). The widget shows a hibernate button left of power (the Breeze snowflake-ZZZ glyph): left click runs `unload` to hibernate; the right-click `sleep` item is sleep (Breeze moon-ZZZ; greyed out on Strata, which has no sleep and whose sleep command maps to `unload`). The status line distinguishes the two — "asleep, VRAM moved into memory" vs "hibernate, VRAM and memory released"; a click first reads sleeping, hibernating or waking, and only the finished operation shows the stable state; left click runs `wake` once released. Neither interrupts in-flight requests (engines refuse); use `loqpal off` to stop the service outright.

`loqpal use` resolves an ID, label or unique substring. Specify `fw`, `model` or `ctx` to resolve ambiguity. When stopped, the service only saves the selection. While running, it attempts to switch immediately unless you pass `--next`. Choose the commands you need from this example.

```bash
loqpal use fw strata --next
loqpal use ctx 256K --next
loqpal apply
loqpal use model qwen4-35b-basalt
```

Switching frameworks uses the target framework's default model when available. The current context is retained if supported. Explicitly choosing an unsupported context returns `INCOMPATIBLE_CONTEXT` and preserves the selection.

## Listeners and API keys

| Command | Behavior |
|---|---|
| `loqpal set` | Show saved addresses, ports, proxy enablement and key status. Different running addresses appear separately |
| `loqpal set remote on` | Listen on all IPv4 interfaces for both services. Use `off` for local access |
| `loqpal set server-remote on` | Change only inference access. Accepts `on` or `off` |
| `loqpal set mt-remote off` | Change only translation access. Accepts `on` or `off` and preserves proxy enablement |
| `loqpal set port 8571` | Save the inference port. The proxy follows the new upstream port |
| `loqpal set mt-port 30002` | Save the translation port. Enabled services need distinct ports in the range 1–65535 |
| `loqpal set --apply` | Reload and apply listener changes as needed. You can also append `--apply` to the final listener command |
| `loqpal set api-key` | Enter a key at a hidden prompt or supply one line on standard input. Also spelled `loqpal set apikey` |
| `loqpal set api-key --clear` | Allow anonymous requests only after every enabled service is using loopback |

**Saving and applying are separate steps.** Changes are saved and reloaded when the controller is online. Running processes retain their addresses until you apply changes or restart them. Offline writes return `saved_offline`. Run `loqpal set --apply` once reconnected. A stopped model stays stopped. Multiple changes usually require just one restart.

For example, allow remote inference, keep translation local and apply both port settings together.

```bash
loqpal set server-remote on
loqpal set mt-remote off
loqpal set port 8571
loqpal set mt-port 30002 --apply
loqpal set --json
```

The JSON fields `server` and `translation` hold the saved values. The verified ready plan appears under `active`, or `null` if it cannot be confirmed. `apiKeyConfigured` reports key status. After changing ports, update clients and network rules.

Keys are read at the start of each request. Authenticated streams continue across rotation. Use one line of printable ASCII without spaces or commas. Keep the key out of command arguments. Cancelling or sending empty input preserves the existing key. Remote listeners require a nonempty key. **The translation proxy supplies the upstream key. Restrict access to trusted clients.**

## Automation and desktop assets

| Command | Behavior |
|---|---|
| `loqpal watch --jsonl` | Emit one snapshot per line. Resubscribe after a disconnect |
| `loqpal op <id>` | Query an operation by ID |
| `loqpal scene` | Read the current animation catalog published by the controller |
| `loqpal acts build --phase p1` | Build frames from the configured WebM directory. Supported phases are `base`, `p1`, `p2`, `p3` and `all`. Add `--include-optional` for optional actions |
| `loqpal acts check` | Verify the current frame bundle |
| `loqpal acts rollback` | Restore the previous usable frame bundle |

`--json` produces machine-readable output. `--no-wait` returns an acceptance status and `operationId`. Poll for the final result after `accepted`. For a single service request, use the snapshot's `revision` as `--expected-revision` and assign a `--request-id`. Retries must keep the same ID, revision and arguments. The multi-step `set` command manages its own IDs.

Active requests or missing activity metrics block operations that require a restart. `--interrupt` explicitly allows interruption. Exit codes are 0 for success or requested acceptance, 2 for invalid input, 3 for a conflict, 4 for an unavailable controller, 5 for other execution errors and 6 for a timeout or unknown result.
