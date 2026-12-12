"""Failure-path contracts for the real Reverb supervisor's OS boundary."""
import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location(
    "reverb_interop", Path(__file__).with_name("reverb-interop.py"))
interop = importlib.util.module_from_spec(spec)
spec.loader.exec_module(interop)


class CleanupTests(unittest.TestCase):
    def resources(self):
        server = Mock()
        server.pid = 123
        server.poll.return_value = None
        reader = Mock()
        reader.is_alive.return_value = False
        return server, reader

    def test_terminate_failure_still_waits_and_cleans_remaining_resources(self):
        server, reader = self.resources()
        server.terminate.side_effect = OSError("terminate denied")
        errors = interop.cleanup_server(server, reader)
        self.assertEqual(errors, ["terminate: terminate denied"])
        server.wait.assert_called_once_with(timeout=10)
        reader.join.assert_called_once_with(timeout=5)
        server.stdout.close.assert_called_once_with()

    def test_wait_failure_does_not_skip_reader_or_pipe_cleanup(self):
        server, reader = self.resources()
        server.wait.side_effect = OSError("wait unavailable")
        errors = interop.cleanup_server(server, reader)
        self.assertEqual(errors, ["wait: wait unavailable"])
        reader.join.assert_called_once_with(timeout=5)
        server.stdout.close.assert_called_once_with()

    def test_kill_failure_still_waits_and_aggregates_later_failures(self):
        server, reader = self.resources()
        server.wait.side_effect = [subprocess.TimeoutExpired("reverb", 10),
                                   OSError("wait unavailable")]
        server.kill.side_effect = OSError("kill denied")
        reader.join.side_effect = RuntimeError("join unavailable")
        server.stdout.close.side_effect = OSError("close denied")
        errors = interop.cleanup_server(server, reader)
        self.assertEqual(errors, ["kill: kill denied", "wait: wait unavailable",
                                  "reader join: join unavailable", "stdout close: close denied"])
        self.assertEqual(server.wait.call_count, 2)
        server.kill.assert_called_once_with()
        server.stdout.close.assert_called_once_with()

    def test_live_reader_is_reported_and_pipe_still_closes(self):
        server, reader = self.resources()
        reader.is_alive.return_value = True
        self.assertEqual(interop.cleanup_server(server, reader),
                         ["server output reader did not terminate"])
        server.stdout.close.assert_called_once_with()

    def test_successful_cleanup_has_no_errors(self):
        server, reader = self.resources()
        self.assertEqual(interop.cleanup_server(server, reader), [])
        server.kill.assert_not_called()

    def test_main_wait_failure_preserves_error_and_attempts_later_cleanup(self):
        server, reader = self.resources()
        server.wait.side_effect = OSError("wait unavailable")
        artifact = '{"reason":"compiler-artifact","target":{"name":"reverb_fixture"},"executable":"fixture"}'
        with patch.object(interop, "checked", side_effect=[artifact, ValueError("original test failure")]), \
                patch.object(interop.subprocess, "Popen", return_value=server), \
                patch.object(interop.threading, "Thread", return_value=reader), \
                patch.object(interop.queue, "Queue") as pending, \
                patch.object(interop.tempfile, "TemporaryDirectory") as directory:
            pending.return_value.get.return_value = "ws://127.0.0.1:12345"
            directory.return_value.__enter__.return_value = "owned-fixture"
            with self.assertRaises(RuntimeError) as raised:
                interop.main()
        self.assertEqual(str(raised.exception), "wait: wait unavailable")
        self.assertIsInstance(raised.exception.__context__, ValueError)
        self.assertEqual(str(raised.exception.__context__), "original test failure")
        reader.join.assert_called_once_with(timeout=5)
        server.stdout.close.assert_called_once_with()


if __name__ == "__main__":
    unittest.main()
