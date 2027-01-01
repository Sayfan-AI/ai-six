import os
import signal
import subprocess
import threading
import time

from ai_six.object_model import Tool, Parameter
from ai_six.tools.base.output import MAX_OUTPUT_BYTES, truncate_middle, to_int

DEFAULT_TIMEOUT_SECS = 120
MAX_TIMEOUT_SECS = 600
# How long to keep reading after bash exits, in case a background process holds the pipes
PIPE_GRACE_SECS = 0.5


def _read_into(stream, chunks: list[bytes]) -> None:
    for chunk in iter(lambda: stream.read1(8192), b''):
        chunks.append(chunk)


class Bash(Tool):
    """Run shell commands with `bash -c`. Covers what the single-command wrappers (git, kubectl, ...) do."""

    def __init__(self, cwd: str | None = None):
        self.cwd = cwd or os.getcwd()
        super().__init__(
            name='bash',
            description=(
                f"Run a shell command with `bash -c` in {self.cwd} and return its stdout, stderr and exit code. "
                "Each call starts a fresh shell in that directory, so chain dependent steps with && "
                f"(for example `cd sub && make`). Output over {MAX_OUTPUT_BYTES} bytes per stream is "
                f"truncated in the middle. Commands are killed after timeout_seconds (default "
                f"{DEFAULT_TIMEOUT_SECS}, max {MAX_TIMEOUT_SECS}). Start background processes with "
                "their output redirected, for example `server > server.log 2>&1 &`."
            ),
            parameters=[
                Parameter(name='command', type='string', description='The bash command to run'),
                Parameter(name='timeout_seconds', type='integer',
                          description=f'Seconds before the command is killed (default {DEFAULT_TIMEOUT_SECS}, max {MAX_TIMEOUT_SECS})'),
            ],
            required={'command'},
        )

    def run(self, command: str, timeout_seconds=None, **kwargs) -> str:
        timeout = to_int(timeout_seconds, 'timeout_seconds')
        timeout = DEFAULT_TIMEOUT_SECS if timeout is None else max(1, min(timeout, MAX_TIMEOUT_SECS))
        proc = subprocess.Popen(['bash', '-c', command], cwd=self.cwd, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        stdout: list[bytes] = []
        stderr: list[bytes] = []
        readers = [threading.Thread(target=_read_into, args=(proc.stdout, stdout), daemon=True),
                   threading.Thread(target=_read_into, args=(proc.stderr, stderr), daemon=True)]
        for reader in readers:
            reader.start()
        try:
            proc.wait(timeout=timeout)
            timed_out = False
        except subprocess.TimeoutExpired:
            # bash leads its own process group, so this also kills anything it started
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
            timed_out = True
        deadline = time.monotonic() + PIPE_GRACE_SECS
        for reader in readers:
            reader.join(timeout=max(0.0, deadline - time.monotonic()))

        result = truncate_middle(b''.join(stdout))
        err = b''.join(stderr)
        if err:
            if result and not result.endswith('\n'):
                result += '\n'
            result += '[stderr]\n' + truncate_middle(err)
        if result and not result.endswith('\n'):
            result += '\n'
        if timed_out:
            result += f'[timed out after {timeout}s; process group killed]'
        elif proc.returncode < 0:
            result += f'[killed by signal {-proc.returncode}]'
        else:
            result += f'[exit code: {proc.returncode}]'
        return result
