"""Parse loqpal's real argv using the installed server parsers, stopping before startup."""
import argparse
import os
import sys
from pathlib import Path
from unittest.mock import patch

from serve import server

credential, adapter, program, alias, size, *args = sys.argv[1:]
key = Path(credential).read_text().strip()
assert "--api-key" not in args and not any(arg.startswith("--api-key=") for arg in args)
assert not key or key not in args
assert args[:2] == ["-I", "-B"] and args[3] == adapter
sys.path.insert(0, str(Path(args[2]).parent))
import loqpal_auth
os.environ.update(LOQPAL_KEY_FILE=credential, LOQPAL_LOCAL_ONLY="0" if key else "1")
loqpal_auth.install(server, adapter)
args = args[4:]
if adapter == "basalt-v1":
    assert args[0] == "--engine-bin" and args[2] == "--model"
    settings = server.model_settings(server.build_parser(), args)
    assert not server.model_file_problems(settings)
    (parsed, _, file_flags, engine_flags), = settings
    server.check_settings(parsed, file_flags, engine_flags)
    assert parsed.alias == alias
    assert not parsed.api_key and not parsed.api_key_file
    assert server.Shared(None).api_key == key
    assert engine_flags[engine_flags.index("--max-context") + 1] == size
elif adapter == "strata-v1":
    assert args[:2] == ["--engine", "strata"]

    class Parsed(Exception):
        pass

    parse = argparse.ArgumentParser.parse_args

    def parse_only(parser, argv):
        raise Parsed(parse(parser, argv))

    with patch.object(argparse.ArgumentParser, "parse_args", parse_only), \
            patch.object(server, "Server", side_effect=AssertionError("unexpected listener")):
        try:
            server._main(args)
        except Parsed as result:
            parsed, = result.args
        else:
            raise AssertionError("parser was not called")
    assert parsed.engine == "strata"
    cfg = server.parse_config_text(Path(parsed.config).read_text(), parsed.config)
    assert cfg["model_name"] == alias and "api_key" not in cfg
    service = object.__new__(server.Service)
    service.api_key = server.api_key_of(cfg.get("api_key", ""))
    keys = service.api_key
    assert server.key_list(keys) == ([key] if key else [])
    if key:
        assert server.key_matches(key, keys) and not server.key_matches("", keys)
    assert cfg["host"] == parsed.host and cfg["port"] == parsed.port
    assert cfg["args"].count("--max-context") == 1
    assert cfg["args"][cfg["args"].index("--max-context") + 1] == size
else:
    raise ValueError(adapter)

assert parsed.fit_max_tokens
assert parsed.host == ("0.0.0.0" if key else "127.0.0.1") and parsed.port == 8571
