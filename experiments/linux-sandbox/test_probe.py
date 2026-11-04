import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import probe


class ProbeTests(unittest.TestCase):
    def test_mountinfo_parsing(self):
        self.assertEqual(probe.cgroup2_mounts(
            '1 0 0:1 / /sys/fs/cgroup rw - cgroup2 cgroup rw\n'
            '2 0 0:2 / /tmp rw - tmpfs tmpfs rw\n'
            '3 0 0:3 / /space\\040here rw - cgroup2 cgroup rw\n'
            'malformed\n'), ['/sys/fs/cgroup', '/space here'])

    @patch('probe.platform.system', return_value='Linux')
    def test_missing_proc_fails_closed(self, _system):
        with tempfile.TemporaryDirectory() as directory:
            report = probe.inspect(Path(directory))
        self.assertEqual(report['strict_status'], 'sandbox_unavailable')
        self.assertIn('mountinfo_unreadable:FileNotFoundError', report['blockers'])

    @patch('probe.platform.system', return_value='Linux')
    def test_no_cgroup_mount_is_distinct_from_unknown(self, _system):
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            (proc / 'mountinfo').write_text('1 0 0:1 / / rw - tmpfs tmpfs rw\n')
            (proc / 'status').write_text('NoNewPrivs:\t1\nSeccomp:\t2\n')
            report = probe.inspect(proc)
        self.assertEqual(report['cgroup2_mounts'], [])
        self.assertIn('no_visible_cgroup2_mount_or_delegation', report['blockers'])
        self.assertNotIn('mountinfo_unreadable:FileNotFoundError', report['blockers'])

    @patch('probe.platform.system', return_value='Linux')
    def test_visible_cgroup_is_not_authorization(self, _system):
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            (proc / 'mountinfo').write_text('1 0 0:1 / /cg rw - cgroup2 cgroup rw\n')
            (proc / 'status').write_text('NoNewPrivs:\t1\nSeccomp:\t2\n')
            report = probe.inspect(proc)
        self.assertEqual(report['strict_status'], 'sandbox_unavailable')
        self.assertIn('per_job_cgroup_delegation_and_limits_unverified', report['blockers'])

    def test_bounded_reads(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'large'
            path.write_bytes(b'x' * (probe.MAX_PROC_BYTES + 1))
            with self.assertRaises(ValueError):
                probe.read_bounded(path)

    @patch('probe.platform.system', return_value='Darwin')
    def test_non_linux_unavailable(self, _system):
        self.assertEqual(probe.inspect()['blockers'], ['unsupported_platform'])


if __name__ == '__main__':
    unittest.main()
