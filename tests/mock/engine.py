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


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        key = self.holder.api_key
        if isinstance(key, list):
            key, = key
        if self.path == "/health":
            loading = loading_marker.exists()
            result = dict(status="ok", api_key=bool(key), service=service, model=alias, loaded=not loading,
                          max_context=tokens, loading=loading)
        elif self.headers.get("Authorization") != ("Bearer " + key if key else None):
            return self.send_error(401)
        elif self.path == "/v1/models":
            result = {"data": [{"id": alias}]}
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
