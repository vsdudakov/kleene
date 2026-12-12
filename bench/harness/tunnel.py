"""Own an SSH forward for a benchmark, or borrow an already healthy endpoint."""

import json
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.request import urlopen


class Tunnel:
    def __init__(
        self,
        host="gx10",
        local_port=18000,
        remote_port=8000,
        model="inkling-2-mini",
        startup_timeout=30,
        log_path=None,
        give_up_after=900,
    ):
        self.host = host
        self.local_port = local_port
        self.remote_port = remote_port
        self.model = model
        self.startup_timeout = startup_timeout
        self.log_path = log_path
        self.process = None
        self.log = None
        # How long a lost tunnel may stay down before the benchmark is given up.
        self.give_up_after = give_up_after
        self.down_since = None
        self.endpoint = f"http://127.0.0.1:{local_port}/v1"

    def ready(self):
        try:
            with urlopen(self.endpoint + "/models", timeout=2) as response:
                return any(
                    item.get("id") == self.model
                    for item in json.load(response).get("data", [])
                )
        except (OSError, URLError, ValueError):
            return False

    def __enter__(self):
        if self.ready():
            print(f"Using existing model endpoint: {self.endpoint}", flush=True)
            return self
        self.log = (
            self.log_path.open("a+")
            if self.log_path
            else tempfile.TemporaryFile(mode="w+t")
        )
        try:
            self.process = subprocess.Popen(
                [
                    "ssh",
                    "-N",
                    "-T",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ControlMaster=no",
                    "-o",
                    "ControlPath=none",
                    "-o",
                    "ExitOnForwardFailure=yes",
                    "-o",
                    "ConnectTimeout=10",
                    "-o",
                    "ServerAliveInterval=15",
                    "-o",
                    "ServerAliveCountMax=3",
                    "-L",
                    f"127.0.0.1:{self.local_port}:127.0.0.1:{self.remote_port}",
                    self.host,
                ],
                stdin=subprocess.DEVNULL,
                stdout=self.log,
                stderr=self.log,
            )
            deadline = time.monotonic() + self.startup_timeout
            while time.monotonic() < deadline:
                if self.process.poll() is not None:
                    self.log.seek(0)
                    raise RuntimeError("SSH tunnel failed: " + self.log.read().strip())
                if self.ready():
                    print(
                        f"SSH tunnel ready: {self.host}:127.0.0.1:{self.remote_port} → {self.endpoint}",
                        flush=True,
                    )
                    return self
                time.sleep(0.25)
            raise RuntimeError(
                f"Model {self.model} did not become available through {self.host}"
            )
        except BaseException:
            self.close()
            raise

    def check(self):
        """Reconnect a lost tunnel of ours. The benchmark waits for the endpoint
        and starts an interrupted run again, so a failed reconnection is tried
        again on the next check and is an error only after `give_up_after`."""
        lost = self.process is not None and self.process.poll() is not None
        if lost:
            code = self.process.returncode
            # A reconnection that failed has closed its log already.
            readable = self.log is not None and not self.log.closed
            if readable:
                self.log.seek(0)
            detail = self.log.read().strip()[-300:] if readable else ""
            print(
                f"SSH tunnel exited ({code}): {detail}. Reconnecting; the interrupted run starts again.",
                flush=True,
            )
            self.close()
            self.process = None
            self.log = None
            self.down_since = time.monotonic()
        if self.down_since is None:
            return
        try:
            self.__enter__()
            self.down_since = None
        except RuntimeError as error:
            if time.monotonic() - self.down_since >= self.give_up_after:
                raise
            print(f"{error}. Trying again.", flush=True)

    def close(self):
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        if self.log is not None:
            self.log.close()

    def __exit__(self, *_):
        self.close()
