import os
import tempfile
import time
import unittest

from ai_six.tools.shell.bash import Bash
from ai_six.tools.base.output import MAX_OUTPUT_BYTES


class TestBash(unittest.TestCase):
    """Mirrors rs/src/tools/bash.rs tests so both implementations behave the same."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.bash = Bash(cwd=self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def test_reports_stdout_stderr_and_exit_code(self):
        out = self.bash.run(command='echo hi; echo oops >&2; exit 3')
        self.assertEqual(out, 'hi\n[stderr]\noops\n[exit code: 3]')

    def test_runs_in_the_working_directory(self):
        open(os.path.join(self.tmp.name, 'marker.txt'), 'w').close()
        self.assertEqual(self.bash.run(command='ls'), 'marker.txt\n[exit code: 0]')

    def test_kills_commands_that_time_out(self):
        start = time.monotonic()
        out = self.bash.run(command='echo start; sleep 30', timeout_seconds=1)
        self.assertLess(time.monotonic() - start, 5)
        self.assertEqual(out, 'start\n[timed out after 1s; process group killed]')

    def test_does_not_hang_on_background_processes_holding_pipes(self):
        start = time.monotonic()
        out = self.bash.run(command='sleep 30 & echo started')
        self.assertLess(time.monotonic() - start, 5)
        self.assertEqual(out, 'started\n[exit code: 0]')

    def test_truncates_large_output(self):
        out = self.bash.run(command="head -c 100000 /dev/zero | tr '\\0' a")
        self.assertIn('bytes truncated', out)
        self.assertLess(len(out), MAX_OUTPUT_BYTES + 200)

    def test_accepts_timeout_as_string(self):
        self.assertEqual(self.bash.run(command='true', timeout_seconds='5'), '[exit code: 0]')


if __name__ == '__main__':
    unittest.main()
