"""Offline tests for live.py. No systemd, network, keys, GPU or user configuration."""
import io
import json
import unittest
from copy import deepcopy
from contextlib import redirect_stdout, redirect_stderr
from unittest.mock import Mock, patch

import live


def unit(active):
    return {"activeState": "active" if active else "inactive", "job": "",
            "invocation": "abc" if active else "", "mainPid": int(active),
            "subState": "running" if active else "dead", "result": "success"}


class Rehearsal(unittest.TestCase):
    def setUp(self):
        self.actions = []
        self.report = dict.fromkeys(("backend", "serverUnit", "proxy"),
                                    unit(False))
        self.report.update(portOwner="none", proxyPortOwner="none")
        self.state = dict(phase="stopped", owner="none", selected=live.TARGET,
                          catalogVersion="version", revision=4, port=8571,
                          operation=None)
        self.enterContext(patch.object(live, "systemctl", self.systemctl))
        self.enterContext(patch.object(live, "cli", self.cli))
        self.enterContext(patch.object(live.time, "sleep"))
        self.enterContext(redirect_stdout(io.StringIO()))
        self.enterContext(redirect_stderr(io.StringIO()))
        self.http = self.enterContext(patch.object(live.http.client, "HTTPConnection"))

    def systemctl(self, action, name):
        self.actions.append((action, name))
        self.assertEqual(name, live.BACKEND)
        self.report["backend"] = unit(action == "start")

    def cli(self, command, *args, **kwargs):
        if command == "status":
            return deepcopy(self.state)
        if command == "doctor":
            return self.report
        self.assertEqual(args[-2:], ("--expected-revision", str(self.state["revision"])))
        self.actions.append((command, *args[:2]) if command == "use" else command)
        self.assertIn(command, ("on", "use", "off"))
        if command == "use":
            if args[:2] == ("ctx", "128K"):
                raise live.Failure("use failed: INCOMPATIBLE_CONTEXT")
            if args[:2] == ("model", live.TARGET["model"]):
                self.assertIn("--next", args)
                self.assertEqual(self.state["phase"], "stopped")
                self.state["selected"] = live.TARGET
                return {"status": "deferred"}
            self.state["selected"] = {("fw", "strata"): live.STRATA,
                                      ("ctx", "256K"): {**live.STRATA, "context": "256K"}}[args[:2]]
        target = self.state["selected"]
        on = command != "off"
        operation = f"op-{len(self.actions)}"
        server = {**unit(on), "invocation": f"engine-{operation}" if on else ""}
        proxy = {**unit(on), "invocation": f"proxy-{operation}" if on else ""}
        self.report.update(serverUnit=server, proxy=proxy,
                           portOwner="managed" if on else "none",
                           proxyPortOwner="managed" if on else "none")
        self.state.update(phase="ready" if on else "stopped", owner=self.report["portOwner"],
                          revision=self.state["revision"] + 2, busy=False,
                          lastOperation={"operationId": operation, "status": "applied"},
                          unit=server, pendingApply=False, degraded=[],
                          running={**target, "maxContext": live.TOKENS[target["context"]],
                                   "alias": "test"} if on else None)
        return {"operationId": operation, "status": "accepted" if on else "applied"}

    @staticmethod
    def reply(data, status=200):
        response = Mock(status=status)
        response.read.return_value = data if isinstance(data, bytes) else json.dumps(data).encode()
        response.headers.get_content_type.return_value = "text/event-stream"
        return response

    def run_live(self, switch=False):
        live.rehearse("version", 8571, 30002, switch)

    def test_success(self):
        self.http.return_value.getresponse.side_effect = [
            self.reply({}, 401), self.reply({"data": [{"id": "test"}]}),
            self.reply({"choices": [{"message": {"content": "ok"}}]}),
            self.reply(b'data: {"choices":[{"delta":{"content":"ok"}}]}\n\ndata: [DONE]\n\n'),
            self.reply({"translations": [{"text": "早上好"}]})]
        self.run_live()
        self.assertEqual(self.actions, [("start", live.BACKEND),
                                        "on", "off", ("stop", live.BACKEND)])
        for call in self.http.return_value.request.call_args_list:
            self.assertNotIn("Authorization", call.args[-1])

    def test_changed_selection_prevents_start(self):
        self.state["selected"] = live.STRATA
        with self.assertRaisesRegex(live.Failure, "unexpected initial controller state"):
            self.run_live()
        self.assertNotIn("on", self.actions)
        self.assertEqual(self.actions[-1], ("stop", live.BACKEND))

    def test_switch_checks_all_three_slots_and_restores_without_fourth_start(self):
        slots = []
        def observe(*args):
            slots.append(self.state["selected"]["context"])
        with patch.object(live, "check_http", observe):
            self.run_live(switch=True)
        self.assertEqual(slots, ["1M", "512K", "256K"])
        self.assertEqual(self.actions[1:-1], ["on", ("use", "fw", "strata"), ("use", "ctx", "256K"),
                                             ("use", "ctx", "128K"), "off",
                                             ("use", "model", live.TARGET["model"])])
        self.assertEqual(self.state["selected"], live.TARGET)

    def test_switch_failure_restores_selection_and_stops_controller(self):
        with patch.object(live, "check_http", side_effect=[None, live.Failure("bad response")]):
            with self.assertRaisesRegex(live.Failure, "bad response"):
                self.run_live(switch=True)
        self.assertEqual(self.state["selected"], live.TARGET)
        self.assertEqual(self.actions[-1], ("stop", live.BACKEND))

    def test_stale_proxy_rejected(self):
        with patch.object(live, "check_http"), patch.object(live, "wait_proxy", return_value="same"):
            with self.assertRaisesRegex(live.Failure, "new proxy invocation"):
                self.run_live(switch=True)
        self.assertEqual(self.state["selected"], live.TARGET)

    def test_no_switch_if_activity_unknown(self):
        def missing(*args):
            self.state["busy"] = None
        with patch.object(live, "check_http", missing):
            with self.assertRaisesRegex(live.Failure, "refusing to switch"):
                self.run_live(switch=True)
        self.assertNotIn(("use", "fw", "strata"), self.actions)

    def test_anonymous_access_failure_still_cleans_up(self):
        self.http.return_value.getresponse.return_value = self.reply({})
        with self.assertRaisesRegex(live.Failure, "expected 401"):
            self.run_live()
        self.assertEqual(self.actions[-2:], ["off", ("stop", live.BACKEND)])

    def test_empty_key_checks_engine_and_proxy_models(self):
        models = {"data": [{"id": "test"}]}
        self.http.return_value.getresponse.side_effect = [
            self.reply(models), self.reply(models),
            self.reply({"choices": [{"message": {"content": "ok"}}]}),
            self.reply(b'data: {"choices":[{"delta":{"content":"ok"}}]}\n\ndata: [DONE]\n\n'),
            self.reply({"translations": [{"text": "早上好"}]})]
        live.check_http(8571, 30002, "test", False)
        self.assertEqual(self.http.return_value.request.call_count, 5)

    def test_unknown_or_external_ports_are_never_free(self):
        for name in ("portOwner", "proxyPortOwner"):
            for value in ("unknown", "external", "managed"):
                with self.assertRaises(live.Failure):
                    live.released({**self.report, name: value})

    def test_superseded_operation_never_stops_new_server(self):
        def takeover(*args):
            self.state["lastOperation"]["operationId"] = "other"
        with patch.object(live, "check_http", takeover), self.assertRaises(live.Failure):
            self.run_live()
        self.assertEqual(self.actions, [("start", live.BACKEND), "on"])

    def test_incomplete_stream_is_rejected(self):
        self.http.return_value.getresponse.return_value = self.reply(b'data: {}\n\n')
        with self.assertRaisesRegex(live.Failure, "incomplete SSE"):
            live.request(30002, "/stream", stream=True)


if __name__ == "__main__":
    unittest.main()
