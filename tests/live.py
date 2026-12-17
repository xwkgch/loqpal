#!/usr/bin/env python3
"""Real inference and translation rehearsal on a Loqpal host. Read-only without --run."""
import argparse
import http.client
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import tomllib

BIN = Path.home() / ".local/bin/loqpal"
TARGET = {"framework": "basalt", "model": "qwen4-35b-basalt", "context": "1M"}
STRATA = {"framework": "strata", "model": "qwen38-flash-udq4k", "context": "512K"}
STEPS = [
    (("on",), TARGET),
    (("use", "fw", "strata"), STRATA),
    (("use", "ctx", "256K"), {**STRATA, "context": "256K"}),
]
TOKENS = {"1M": 1048576, "512K": 524288, "256K": 262144}
BACKEND = "loqpal-backend.service"
LIMIT = 1024 * 1024


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def cli(*args, timeout=20):
    try:
        result = subprocess.run([BIN, *args, "--json"], capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise Failure(f"loqpal {args[0]} timeout, check current state before retrying") from None
    value = json.loads(result.stdout)
    require(result.returncode == 0 and value.get("ok") is not False,
            f"{args[0]} failed: {value.get('code', 'UNKNOWN')}")
    return value


def systemctl(action, unit):
    # Only the Loqpal controller is operated directly. The CLI owns inference.
    require(unit == BACKEND, "unexpected service")
    print(action, unit, flush=True)
    subprocess.run(["systemctl", "--user", action, unit], check=True, timeout=110)


def stopped(report, name):
    unit = report.get(name)
    require(unit, f"{name} unavailable: check user units and session bus")
    return (unit["activeState"] in ("inactive", "failed") and not unit["mainPid"]
            and unit["job"] in ("", "0"))


def released(report):
    for name in ("serverUnit", "proxy"):
        require(stopped(report, name), f"{name} not stopped")
    for name in ("portOwner", "proxyPortOwner"):
        require(report[name] == "none", f"{name}={report[name]}")


def preflight(switch=False):
    require(BIN.is_file(), "install loqpal with --with-translation first")
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "loqpal"
    settings = tomllib.loads((config / "settings.toml").read_text())
    server, proxy = settings["server"], settings["translation"]
    require(proxy["enabled"], "this test requires translation")
    print(f'Inference {server["host"]}:{server["port"]}, translation {proxy["host"]}:{proxy["port"]}',
          flush=True)
    require(cli("status", "--offline")["selected"] == TARGET, "expected Basalt qwen4-35b-basalt 1M")
    version = cli("validate")["catalogVersion"]
    report = cli("doctor")
    require(report["config"] and report["runtime"] and report["slots"]
            and all(s["error"] is None for s in report["slots"]), "doctor failed")
    if switch:
        slots = {(s["selection"]["model"], s["selection"]["context"]) for s in report["slots"]}
        contexts = {ctx for model, ctx in slots if model == STRATA["model"]}
        require(contexts == {"256K", "512K"}, "expected only Strata 256K and 512K")
        print("Switch test needs 3 server starts. Unit limit: 3 in 30 minutes.", flush=True)
    released(report)
    require(stopped(report, "backend"), "Loqpal controller already running")
    require(report["serverUnit"]["activeState"] == "inactive", "check previous server failure")
    require(report.get("proxyLinked") is True, "missing translation dependency")
    print(f"PASS preflight, Basalt 1M, ports {server['port']} and {proxy['port']} free", flush=True)
    return version, server["port"], proxy["port"]


def request(port, path, body=None, *, expect=200, stream=False):
    # Probe without secrets. The managed proxy supplies the real upstream credential.
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=150)
    try:
        conn.request("POST" if body else "GET", path, json.dumps(body) if body else None,
                     {"Content-Type": "application/json"})
        response = conn.getresponse()
        require(response.status == expect, f"{path} HTTP {response.status}, expected {expect}")
        if expect != 200:
            return
        raw = response.read(LIMIT + 1)
        require(len(raw) <= LIMIT, "response too large")
        if stream:
            require(response.headers.get_content_type() == "text/event-stream", "expected SSE")
            events = [line[5:].strip() for line in raw.splitlines() if line.startswith(b"data:")]
            require(events and events[-1] == b"[DONE]", "incomplete SSE")
            content = False
            for event in events[:-1]:
                chunk = json.loads(event)
                require("error" not in chunk, "upstream stream error")
                for choice in chunk.get("choices", []):
                    if (choice.get("delta", {}).get("content") or "").strip():
                        content = True
            return content
        return json.loads(raw)
    except (OSError, http.client.HTTPException, ValueError) as error:
        raise Failure(f"{port}{path} {type(error).__name__}") from None
    finally:
        conn.close()


def check_http(engine, proxy, alias, key_required=True):
    if key_required is False:
        direct = request(engine, "/v1/models")
        require(any(item["id"] == alias for item in direct["data"]), "engine model mismatch")
        print("PASS loopback engine accepts anonymous access as configured", flush=True)
    else:
        request(engine, "/v1/models", expect=401)
        print("PASS engine rejects anonymous access", flush=True)
    models = request(proxy, "/v1/models")
    require(any(item["id"] == alias for item in models["data"]), "proxy model mismatch")
    print("PASS proxy lists expected model", flush=True)
    chat = {"messages": [{"role": "user", "content": "Reply only with OK."}],
            "max_tokens": 32, "temperature": 0, "stream": False}
    answer = request(proxy, "/v1/chat/completions", chat)
    require(answer["choices"][0]["message"]["content"].strip(), "empty completion")
    print("PASS non-streaming inference", flush=True)
    require(request(proxy, "/pdf2zh/v1/chat/completions", {**chat, "stream": True}, stream=True),
            "empty PDF stream")
    print("PASS PDF streaming inference", flush=True)
    result = request(proxy, "/translate", {"source_lang": "en", "target_lang": "zh",
                                          "text_list": ["Good morning."]})
    texts = result["translations"]
    require(len(texts) == 1 and any("\u4e00" <= c <= "\u9fff" for c in texts[0]["text"]),
            "expected one Chinese translation")
    print("PASS translation", flush=True)


def own_status(operation):
    state = cli("status")
    require((state["lastOperation"] or {}).get("operationId") == operation,
            "another operation took over, leaving it alone")
    return state


def wait_ready(operation, target):
    start = time.monotonic()
    next_update = 0
    while time.monotonic() - start < 830:
        state = own_status(operation)
        result = state["lastOperation"]
        elapsed = int(time.monotonic() - start)
        if elapsed >= next_update:
            print(f"{elapsed}s {state['phase']} {state['unit']['subState']} "
                  f"result={state['unit']['result']} degraded={state['degraded']}", flush=True)
            next_update = elapsed + 20
        if result["status"] != "accepted":
            label = f"{target['framework'].capitalize()} {target['context']}"
            require(result["status"] == "applied",
                    f"{label} failed: {result.get('code')}, systemd={state['unit']['result']}")
            running = state["running"]
            require(state["phase"] == "ready" and state["owner"] == "managed"
                    and state["selected"] == target and running
                    and all(running[k] == v for k, v in target.items())
                    and running["maxContext"] == TOKENS[target["context"]] and not state["pendingApply"],
                    "wrong model or context")
            print(f"PASS {label} ready in {elapsed}s", flush=True)
            return state
        time.sleep(2)
    raise Failure("startup timed out")


def wait_proxy(state):
    for _ in range(30):
        report = cli("doctor")
        require(report["portOwner"] == "managed"
                and report["serverUnit"]["invocation"] == state["unit"]["invocation"],
                "controller or engine changed")
        require(report["proxyPortOwner"] in ("managed", "none"), "unverified proxy listener")
        if report["proxyPortOwner"] == "managed" and report["proxy"]["activeState"] == "active":
            return report["proxy"]["invocation"]
        time.sleep(1)
    raise Failure(f"proxy not ready: {report['proxy']['subState']} {report['proxy']['result']}")


def stop_own_server(operation, invocation):
    for _ in range(12):
        state = own_status(operation)
        if invocation:
            require(state["unit"]["invocation"] == invocation, "engine invocation changed")
        if state["busy"] is True:
            time.sleep(2)
            continue
        try:
            return cli("off", "--expected-revision", str(state["revision"]), timeout=210)
        except Failure as error:
            if str(error) != "off failed: STALE_REVISION":
                raise
            # The server may have changed phase during cancellation. Check ownership again.
    raise Failure("engine still busy or changing state, leaving it alone")


def idle_state(operation, invocation):
    for _ in range(15):
        state = own_status(operation)
        require(state["phase"] == "ready" and state["owner"] == "managed"
                and state["unit"]["invocation"] == invocation, "engine changed during requests")
        if state["busy"] is False:
            return state
        time.sleep(1)
    raise Failure("cannot confirm idle engine, refusing to switch")


def reject_unsupported(operation, state):
    try:
        cli("use", "ctx", "128K", "--expected-revision", str(state["revision"]))
    except Failure as error:
        if str(error) != "use failed: INCOMPATIBLE_CONTEXT":
            raise
    else:
        raise Failure("unexpectedly accepted unsupported context")
    current = own_status(operation)
    require(current["revision"] == state["revision"] and current["selected"] == state["selected"]
            and current["unit"]["invocation"] == state["unit"]["invocation"]
            and current["phase"] == "ready", "invalid context changed active engine")
    print("PASS 128K rejected, selection and server invocation unchanged", flush=True)


def restore_selection(stop):
    state = own_status(stop["operationId"])
    require(state["phase"] in ("stopped", "failed") and state["owner"] == "none"
            and not state["operation"], "cannot confirm shutdown before restoring selection")
    if state["selected"] != TARGET:
        cli("use", "model", TARGET["model"], "--next", "--expected-revision", str(state["revision"]))
        require(cli("status", "--offline")["selected"] == TARGET, "original selection not restored")
        print("PASS restored Basalt 1M selection without starting it", flush=True)


def exercise(version, engine, proxy, switch=False):
    state = cli("status")
    require(state["phase"] == "stopped" and state["owner"] == "none"
            and state["selected"] == TARGET and state["catalogVersion"] == version
            and not state["operation"] and state["port"] == engine,
            "unexpected initial controller state")
    before = cli("doctor")
    released(before)
    operation = invocation = proxy_id = None
    try:
        for command, target in (STEPS if switch else STEPS[:1]):
            print("Testing", *command, flush=True)
            result = cli(*command, "--no-wait", "--expected-revision", str(state["revision"]))
            require(result["status"] == "accepted", "start or switch not accepted")
            operation = result["operationId"]
            previous, invocation = invocation, None
            ready = wait_ready(operation, target)
            invocation = ready["unit"]["invocation"]
            require(invocation and invocation != previous, "expected a new server invocation")
            current_proxy = wait_proxy(ready)
            require(current_proxy and current_proxy != proxy_id, "expected a new proxy invocation")
            proxy_id = current_proxy
            check_http(engine, proxy, ready["running"]["alias"], ready["running"].get("apiKeyRequired", True))
            if switch:
                state = idle_state(operation, invocation)
            else:
                final = own_status(operation)
                require(final["phase"] == "ready" and final["unit"]["invocation"] == invocation,
                        "engine changed during requests")
        if switch:
            reject_unsupported(operation, state)
    finally:
        if operation:
            print("Checking ownership before stopping the test model", flush=True)
            stop = stop_own_server(operation, invocation)
            if switch:
                restore_selection(stop)


def rehearse(version, engine, proxy, switch=False):
    backend_id = None
    try:
        systemctl("start", BACKEND)
        backend_id = cli("doctor")["backend"]["invocation"]
        require(backend_id, "missing controller invocation")
        exercise(version, engine, proxy, switch)
    finally:
        try:
            report = cli("doctor")
            released(report)
            if backend_id:
                require(report["backend"]["invocation"] == backend_id
                        and not cli("status")["operation"], "Loqpal controller changed or busy")
                systemctl("stop", BACKEND)
                report = cli("doctor")
                released(report)
            require(stopped(report, "backend"), "Loqpal controller still running")
            print("PASS inference and translation stopped, controller state restored", flush=True)
        except BaseException:
            print("CHECK cleanup incomplete. Inspect loqpal doctor --json.", file=sys.stderr)
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true", help="load the selected 1M model and test requests")
    parser.add_argument("--switch", action="store_true",
                        help="include Strata 512K and 256K, then restore the original selection")
    args = parser.parse_args()
    current = preflight(args.switch)
    if args.run:
        rehearse(*current, args.switch)
        print("PASS live switch rehearsal" if args.switch else "PASS live rehearsal")


if __name__ == "__main__":
    def interrupt(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, interrupt)
    signal.signal(signal.SIGHUP, interrupt)
    try:
        main()
    except Failure as error:
        sys.exit(f"FAIL {error}")
    except KeyboardInterrupt:
        sys.exit("Interrupted")
    except (OSError, subprocess.SubprocessError, http.client.HTTPException, ValueError,
            IndexError, KeyError, TypeError, AttributeError) as error:
        # Never print the response body, environment or raw command output.
        sys.exit(f"FAIL {type(error).__name__}")
