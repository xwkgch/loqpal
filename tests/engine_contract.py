"""Exercise installed handlers with synthetic engine state. No listener, model or real secret."""
import importlib
import io
import os
from pathlib import Path
import tempfile
import subprocess
import json
import sys
from types import SimpleNamespace
from unittest.mock import Mock

adapter, metrics_path, *cli = sys.argv[1:]
alias = 'loqpal-fixture'
tokens = 262144
key = 'local-test-only'
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "adapters"))
import loqpal_auth
from serve import server

work = tempfile.TemporaryDirectory()
path = Path(work.name) / "loqpal" / "apikey"
path.parent.mkdir(mode=0o700)
defaults = Path(__file__).resolve().parents[1] / "defaults/settings.toml"
path.with_name("settings.toml").write_text(defaults.read_text().replace("0.0.0.0", "127.0.0.1").replace("allow_lan = true", "allow_lan = false"))


def change(value):
    if cli and "\n" not in value:
        args = [cli[0], "set", "api-key", "--json"]
        result = subprocess.run(args if value else args + ["--clear"], input=value.encode(),
                                env=dict(os.environ, HOME=work.name, XDG_CONFIG_HOME=work.name),
                                capture_output=True, check=True)
        assert json.loads(result.stdout) == {"ok": True, "apiKeyRequired": bool(value)}
        return
    tmp = path.with_suffix(".new")
    tmp.write_text(value)
    tmp.chmod(0o600)
    tmp.replace(path)

change(key)
os.environ.update(LOQPAL_KEY_FILE=str(path), LOQPAL_LOCAL_ONLY="1")
loqpal_auth.install(server, adapter)
live = dict(state='generating', slots={'active': 1}, running=1, queued=2, waiting=0,
            tok_s=12.5, prefill_tok_s_mean=31.5)
metrics = dict(engine=dict(model=alias, max_context=tokens), live=live)
svc = SimpleNamespace(model=alias, engine=SimpleNamespace(max_context=tokens),
                      loaded=lambda: True, loading=False,
                      started_at=1, metrics=lambda: metrics)
prom = importlib.import_module('serve.prometheus')

if adapter == 'basalt-v1':
    from serve.handler import make_handler, Router, Service
    svc.vision = None
    svc.dialect = SimpleNamespace(supported_efforts=lambda: [])
    svc.load_progress = lambda: None
    svc.reasoning_entry = lambda: {"supported_efforts": [], "default_effort": None}
    svc.kv_formats = None
    svc.card = None
    router = Mock(spec=Router)
    router.registering = False
    router.shared = server.Shared(None)
    router.shown.return_value = svc
    router.swap_status.return_value = {}
    router.extra_fields.return_value = {}
    router.peaks = prom.Peaks()
    router.services = [svc]
    router.models.return_value = [Service.model_entry(svc)]
    router.metrics.return_value = metrics
    router.prom_snapshot.return_value = prom.PromStats().snapshot()
    handler = make_handler(router)
elif adapter == 'strata-v1':
    from serve.server import make_handler
    state = vars(svc)
    svc = object.__new__(server.Service)
    vars(svc).update(state)
    svc.api_key = ""
    svc.telemetry_key = ""
    svc.host_names = {"127.0.0.1"}
    svc.allowed_hosts = []
    svc.latencies = prom.Latencies()
    svc.reported_ctx = lambda: tokens
    svc.family = 'fixture'
    svc.images = None
    svc.has_vision = lambda: False
    svc.output_cap = lambda: 8192
    svc.aliases = []
    handler = make_handler(svc)
else:
    raise ValueError(adapter)


def get(route, auth=key, rotate=None):
    request = handler.__new__(handler)
    auth_header = f"Authorization: Bearer {auth}\r\n" if auth else ""
    wire = f"GET {route} HTTP/1.0\r\nHost: 127.0.0.1\r\n{auth_header}\r\n"
    # The installed basalt wraps rfile in a deadline reader whose parse_request
    # finally touches rfile.raw.deadline; __new__ skips the real setup().
    class Body(io.BytesIO):
        deadline = None

    class Rfile:
        def __init__(self, body):
            self.raw = body
            self._body = body

        def __getattr__(self, name):
            return getattr(self._body, name)

    request.rfile = Rfile(Body(wire.encode()))
    request.client_address = ("127.0.0.1", 8000)
    request.connection = Mock()
    request.wfile = io.BytesIO()
    result = []
    request._json = lambda code, obj, *args, **kwargs: result.append((code, obj))
    request.send_response = lambda code, *args: result.append((code, None))
    request.send_header = lambda *_: None
    request.end_headers = lambda: None
    def respond():
        if rotate is not None:
            change(rotate)
        handler.do_GET(request)
    request.do_GET = respond
    request.handle_one_request()
    (code, payload), = result
    return code, payload if payload is not None else request.wfile.getvalue().decode()


for route in ['/v1/models', metrics_path]:
    assert get(route, False)[0] == 401
status, health = get('/health', False)
assert status == 200
status, models = get('/v1/models')
assert status == 200
status, report = get(metrics_path)
assert status == 200 and isinstance(report, str)
# Rotate after parsing the request. The in-flight handler keeps the previous key.
assert get("/v1/models", key, "NoNe")[0] == 200
for route in ["/v1/models", metrics_path]:
    assert get(route, key)[0] == 401
    assert get(route, "NoNe")[0] == 200
    assert get(route, False)[0] == 401
change("")
assert get("/health", False)[1]["api_key"] is False
assert get("/v1/models", False)[0] == 200
os.environ["LOQPAL_LOCAL_ONLY"] = "0"
assert get("/v1/models", False)[0] == 503
change("invalid\nvalue")
assert get("/v1/models", False)[0] == 503
path.unlink()
assert get("/v1/models", False)[0] == 503
change("key")
assert get("/v1/models", "key")[0] == 200
assert get("/v1/models", False)[0] == 401
work.cleanup()
print(json.dumps(dict(health=health, models=models, report=report)))
