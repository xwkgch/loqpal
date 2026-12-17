"""Run the installed engine with its native authentication and one key snapshot per request."""
from contextvars import ContextVar
import os
import stat
import sys


def read_key():
    """Match runtime::secret. A missing or unsafe file must never enable anonymous access."""
    path = os.environ["LOQPAL_KEY_FILE"]
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        meta = os.fstat(fd)
        if (not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.geteuid()
                or meta.st_mode & 0o077 or meta.st_size > 4096):
            raise ValueError("AUTH_CONFIG_INVALID")
        data = os.read(fd, 4097)
        if len(data) != meta.st_size or os.fstat(fd).st_mtime_ns != meta.st_mtime_ns:
            raise ValueError("INPUT_CHANGED")
    finally:
        os.close(fd)
    data = data.removesuffix(b"\n").rstrip(b"\r")
    if any(b < 33 or b > 126 or b == 44 for b in data):
        raise ValueError("AUTH_CONFIG_INVALID")
    if not data and os.environ.get("LOQPAL_LOCAL_ONLY") != "1":
        raise ValueError("LAN_AUTH_REQUIRED")
    return data.decode("ascii")


def install(server, adapter):
    # Only the new engine process sees these subclasses. Keep the original request
    # methods, key comparison, Host checks and lifecycle in the native HTTP server.
    if adapter == "basalt-v1":
        from serve import handler as factory
        name = "Shared"
    elif adapter == "strata-v1":
        factory = server
        name = "Service"
    else:
        raise ValueError("UNKNOWN_ADAPTER")
    original = factory.make_handler
    request_key = ContextVar("request_key", default=None)

    def current():
        key = read_key()
        # The single-element list form lets Strata accept the literal key "none".
        return [key] if adapter == "strata-v1" and key.lower() == "none" else key

    class RotatingKey(getattr(server, name)):
        @property
        def api_key(self):
            key = request_key.get()
            return current() if key is None else key

        @api_key.setter
        def api_key(self, value):
            # The native constructor and startup path both initialize this field.
            # loqpal supplies only a file reference, never an additional inline key.
            if value:
                raise ValueError("CONFLICTING_AUTH")

    def make_handler(target):
        holder = target.shared if adapter == "basalt-v1" else target
        if not isinstance(holder, RotatingKey):
            raise RuntimeError("UNSUPPORTED_AUTH_ADAPTER")

        class Handler(original(target)):
            def parse_request(self):
                # Pin the key before the engine checks Host, Origin or credentials.
                try:
                    key = current()
                except (OSError, ValueError):
                    self.requestline = ""
                    self.request_version = "HTTP/1.0"
                    self.command = None
                    self.close_connection = True
                    self.send_error(503, "Credential unavailable")
                    return False
                request_key.set(key)
                return super().parse_request()

            def handle_one_request(self):
                token = request_key.set(None)
                try:
                    return super().handle_one_request()
                finally:
                    request_key.reset(token)

        return Handler

    setattr(server, name, RotatingKey)
    factory.make_handler = make_handler


def main():
    adapter = sys.argv.pop(1)
    sys.path.insert(0, os.getcwd())
    from serve import server
    sys.argv[0] = server.__file__
    install(server, adapter)
    code = server.main()
    if adapter == "basalt-v1":
        # Match the installed serve.server entry point's shutdown grace period.
        import threading
        exiter = threading.Timer(10.0, os._exit, [code if isinstance(code, int) else 1])
        exiter.daemon = True
        exiter.start()
    return code


if __name__ == "__main__":
    sys.exit(main())
