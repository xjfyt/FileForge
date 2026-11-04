"""Resource-control tests use only fixed tiny synthetic child programs."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location('resource_probe', HERE / 'probe.py')
probe = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(probe)


@unittest.skipUnless(sys.platform == 'linux' and Path(probe.CHILD_PYTHON).is_file(),
                     'Requires Linux and existing /usr/bin/python3; never install automatically')
class ObservedControlsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.report = probe.observe()

    def test_strict_remains_unavailable(self):
        self.assertEqual(self.report['strict_status'], 'sandbox_unavailable')
        self.assertFalse(self.report['untrusted_documents_allowed'])
        for name in ('parser_executed', 'namespace_setup_attempted',
                     'network_probe_attempted', 'cgroup_setup_attempted'):
            self.assertFalse(self.report[name])

    def test_per_process_address_limit(self):
        item = self.report['observations']['address_space']
        self.assertEqual(item['limit_bytes'], 64 * 1024 * 1024)
        self.assertEqual(item['result'], 'MemoryError')

    def test_per_file_size_limit(self):
        item = self.report['observations']['single_file']
        self.assertEqual(item['observed_size_bytes'], 4096)
        self.assertEqual(item['error'], 'EFBIG')

    def test_host_path_negative_control_is_required(self):
        item = self.report['observations']['filesystem_negative_control']
        self.assertTrue(item['host_sentinel_readable'])
        self.assertFalse(item['filesystem_isolation'])

    def test_descriptor_and_environment_cleanup(self):
        items = self.report['observations']
        self.assertFalse(items['descriptor_cleanup']['synthetic_inheritable_pipe_leaked'])
        self.assertEqual(items['environment_keys'], ['LANG', 'PATH'])

    def test_deadline_reaps_only_claimed_leader(self):
        item = self.report['observations']['wall_deadline']
        self.assertTrue(item['leader_reaped'])
        self.assertIn('no escaped-descendant', item['scope'])

    def test_log_retention_and_observation_overshoot(self):
        item = self.report['observations']['log_budget']
        self.assertLessEqual(item['retained_bytes'], probe.LOG_LIMIT)
        self.assertGreater(item['observed_bytes_before_kill'], probe.LOG_LIMIT)
        self.assertLessEqual(item['observed_bytes_before_kill'], probe.LOG_LIMIT + probe.READ_CHUNK)
        self.assertTrue(item['leader_reaped'])

    def test_cli_diagnostic_never_returns_launch_success(self):
        result = subprocess.run([sys.executable, str(HERE / 'probe.py'),
                                 '--run-original-synthetic-only'],
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 78, result.stderr)
        self.assertFalse(json.loads(result.stdout)['untrusted_documents_allowed'])

    def test_opt_in_is_required(self):
        result = subprocess.run([sys.executable, str(HERE / 'probe.py')],
                                capture_output=True, text=True, timeout=5)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, '')


@unittest.skipUnless(sys.platform == 'linux' and Path(probe.CHILD_PYTHON).is_file(),
                     'Requires Linux and existing /usr/bin/python3')
class LogSetupFailureTests(unittest.TestCase):
    def exercise_failure(self, selector_factory):
        real_popen = subprocess.Popen
        started = []

        def record_process(*args, **kwargs):
            process = real_popen(*args, **kwargs)
            started.append(process)
            return process

        try:
            with patch.object(probe.subprocess, 'Popen', side_effect=record_process), \
                    patch.object(probe.selectors, 'DefaultSelector', side_effect=selector_factory):
                with self.assertRaisesRegex(OSError, 'synthetic selector failure'):
                    probe.observe_log_budget()
            self.assertEqual(len(started), 1)
            process = started[0]
            self.assertEqual(process.returncode, -probe.signal.SIGKILL)
            self.assertIsNotNone(process.poll())
            self.assertTrue(process.stdout.closed)
            self.assertTrue(process.stderr.closed)
        finally:
            # A regression must not leave the test's own synthetic child behind.
            for process in started:
                try:
                    probe.stop_owned_group(process)
                finally:
                    probe.close_pipes(process)

    def test_selector_initialization_failure_reaps_child_and_closes_pipes(self):
        def fail():
            raise OSError('synthetic selector failure during initialization')
        self.exercise_failure(fail)

    def test_selector_registration_failure_closes_partial_setup(self):
        selector = probe.selectors.DefaultSelector()
        real_register = selector.register
        calls = []

        def register(*args, **kwargs):
            calls.append(True)
            if len(calls) == 2:
                raise OSError('synthetic selector failure during registration')
            return real_register(*args, **kwargs)

        try:
            with patch.object(selector, 'register', side_effect=register):
                self.exercise_failure(lambda: selector)
            self.assertEqual(len(calls), 2)
            self.assertIsNone(selector.get_map())
        finally:
            selector.close()


class GuardTests(unittest.TestCase):
    def test_require_is_not_an_optimized_away_assertion(self):
        with self.assertRaisesRegex(ValueError, 'test failure'):
            probe.require(False, 'test failure')

    def test_non_linux_refuses_before_launch(self):
        with patch.object(probe.sys, 'platform', 'other'), patch.object(probe, 'child') as child:
            with self.assertRaisesRegex(ValueError, 'Linux only'):
                probe.observe()
            child.assert_not_called()

    @unittest.skipUnless(sys.platform == 'linux', 'Linux resource module observation')
    def test_failed_observation_cannot_return_a_report(self):
        failure = subprocess.CompletedProcess([], 0, 'unexpected\n', '')
        with patch.object(probe.sys, 'platform', 'linux'), patch.object(probe.Path, 'is_file', return_value=True), patch.object(probe, 'child', return_value=failure):
            with self.assertRaisesRegex(ValueError, 'not observed'):
                probe.observe()


if __name__ == '__main__':
    unittest.main()
