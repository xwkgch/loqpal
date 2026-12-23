"""Minimal loopback-only protocol fixture for the Rust launcher integration test."""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

args = sys.argv[1:]
def flag(name):
    return args[args.index(name) + 1]

if "--config" in args:
    config = json.loads(Path(flag("--config")).read_text())
    assert "api_key" not in config
    alias = config["model_name"]
    tokens = int(config["args"][config["args"].index("--max-context") + 1])
    service = "strata"
else:
    assert "--engine-bin" in args and "--model" in args
    alias = flag("--alias")
    tokens = int(flag("--max-context"))
    service = "basalt"
assert "LLM_API_KEY" not in os.environ and "--api-key" not in args
assert flag("--host") == "127.0.0.1"
loading_marker = Path(os.environ["TEST_ROOT"], "loading-" + os.environ["INVOCATION_ID"])

class Shared:
    pass


class Service:
    pass


# The released model: basalt signals it through the /v1/models asleep flag (its /health
# stays loaded because the engine process lives on), strata through /health loaded=false.
asleep = False


class Handler(BaseHTTPRequestHandler):
    def _json(self, code, result):
        body = json.dumps(result).encode()
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _key(self):
        key = self.holder.api_key
        return key[0] if isinstance(key, list) else key

    def do_GET(self):
        key = self._key()
        if self.path == "/health":
            loading = loading_marker.exists()
            # Faithful split: a checkpointed basalt still reports loaded, an unloaded
            # strata engine does not.
            loaded = not loading and (service == "basalt" or not asleep)
            result = dict(status="ok", api_key=bool(key), service=service, model=alias, loaded=loaded,
                          max_context=tokens, loading=loading)
        elif self.headers.get("Authorization") != ("Bearer " + key if key else None):
            return self.send_error(401)
        elif self.path == "/v1/models":
            row = {"id": alias}
            if service == "basalt":
                row["asleep"] = asleep
            else:
                row["status"] = {"value": "unloaded" if asleep else "loaded"}
            result = {"data": [row]}
        elif self.path == "/metrics?format=prometheus":
            labels = '{model_name="' + alias + '"}'
            busy = int(Path(os.environ["TEST_ROOT"], "busy").exists())
            names = (["basalt_requests_running", "basalt_requests_waiting", "basalt_decode_tokens_per_second"]
                     if service == "basalt" else
                     ["vllm:num_requests_running", "vllm:num_requests_waiting", "strata:live_tok_s"])
            result = "".join(f"{k}{labels} {v}\n" for k,v in zip(names,[busy,0,9.5]))
        else:
            return self.send_error(404)
        body = (result if isinstance(result,str) else json.dumps(result)).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        global asleep
        key = self._key()
        if self.headers.get("Authorization") != ("Bearer " + key if key else None):
            return self.send_error(401)
        # Both engines refuse control without a JSON content type (CSRF guard).
        if not self.headers.get("Content-Type", "").startswith("application/json"):
            return self._json(415, {"error": {"message": "send application/json"}})
        length = int(self.headers.get("Content-Length", "0"))
        try:
            req = json.loads(self.rfile.read(length) or b"{}")
        except ValueError:
            return self._json(400, {"error": {"message": "send a JSON object"}})
        if not isinstance(req, dict):
            return self._json(400, {"error": {"message": "send a JSON object"}})
        path = self.path.split("?")[0]
        routes = (["/sleep", "/wake", "/v1/unload", "/v1/load"] if service == "basalt"
                  else ["/unload", "/load"])
        if path not in routes:
            return self.send_error(404)
        if path in ("/v1/unload", "/v1/load") and req.get("model") not in (None, alias):
            return self._json(404, {"error": {"message": "model not found"}})
        busy = int(Path(os.environ["TEST_ROOT"], "busy").exists())
        releasing = path in ("/sleep", "/unload", "/v1/unload")
        if busy and releasing:
            return self._json(409, {"status": "busy"})
        # Refusal triggers for the control error mapping: a driver without checkpoint
        # support, and the pre-checkpoint RAM floor.
        if releasing and Path(os.environ["TEST_ROOT"], "reject-501").exists():
            return self._json(501, {"status": "unsupported"})
        if releasing and Path(os.environ["TEST_ROOT"], "reject-503").exists():
            return self._json(503, {"status": "no ram", "reason": "8192 MiB floor"})
        if releasing:
            asleep = True
            status = "asleep" if path == "/sleep" else "unloaded"
        else:
            asleep = False
            status = "awake" if path == "/wake" else "loaded"
        return self._json(200, {"status": status})

    def log_message(self, *_args):
        pass


def make_handler(target):
    Handler.holder = target.shared if service == "basalt" else target
    return Handler


def main():
    if service == "basalt":
        from types import SimpleNamespace
        from serve import handler
        factory = handler.make_handler
        target = SimpleNamespace(shared=Shared())
    else:
        factory = make_handler
        target = Service()
    ThreadingHTTPServer(("127.0.0.1", int(flag("--port"))), factory(target)).serve_forever()
