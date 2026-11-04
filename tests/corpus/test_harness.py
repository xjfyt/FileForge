"""Test the regression checker itself, including negative controls."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import corpus


class HarnessTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cases = corpus.fixture_cases()

    def test_unique_ids_and_reproducible_bytes(self):
        again = corpus.fixture_cases()
        self.assertEqual(len({c['id'] for c in self.cases}), len(self.cases))
        self.assertEqual(corpus.manifest(self.cases), corpus.manifest(again))
        self.assertEqual([c['bytes'] for c in self.cases], [c['bytes'] for c in again])

    def test_generation_never_overwrites(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            corpus.generate(root, self.cases)
            first = corpus.snapshot(root)
            with self.assertRaises(ValueError):
                corpus.generate(root, self.cases)
            self.assertEqual(corpus.snapshot(root), first)
            loaded = json.loads((root / 'manifest.json').read_text(encoding='utf-8'))
            self.assertEqual(loaded, corpus.manifest(self.cases))

    def test_correct_report_and_negative_controls(self):
        case = next(c for c in self.cases if c['id'] == 'csv_empty')
        good = {'outputs': [], 'exit_code': 0, 'table': {'rows': [], 'row_count': 0}}
        def output(report, code=0, stderr=b''):
            return subprocess.CompletedProcess([], code, json.dumps(report).encode(), stderr)
        corpus.validate(case, output(good))
        for bad in [output(good, 1), output(good, stderr=b'noise'), output({'outputs': []}), output({**good, 'exit_code': False}), output({**good, 'table': {'rows': [['wrong']], 'row_count': 1}})]:
            with self.assertRaises((ValueError, KeyError)):
                corpus.validate(case, bad)
        with self.assertRaises(ValueError):
            corpus.validate(case, subprocess.CompletedProcess([], 0, b'{} trailing', b''))

    def test_partial_errors_are_rejected(self):
        case = next(c for c in self.cases if c['id'] == 'csv_nul')
        report = {'outputs': [], 'exit_code': 2, 'table': {'rows': [['partial']]}}
        with self.assertRaises(ValueError):
            corpus.validate(case, subprocess.CompletedProcess([], 2, json.dumps(report).encode(), b''))

    def test_mutation_fails_even_with_invalid_output(self):
        from unittest.mock import patch
        case = next(c for c in self.cases if c['id'] == 'csv_empty')
        def mutating_process(*args, **kwargs):
            (kwargs['cwd'] / 'unexpected-output').write_bytes(b'not allowed')
            return subprocess.CompletedProcess([], 0, b'not JSON', b'')
        with patch('corpus.subprocess.run', side_effect=mutating_process), patch('corpus.platform.platform', return_value='test-platform'):
            report = corpus.run(Path(__file__), [case], 1)
        self.assertEqual(report['passed'], 0)
        self.assertIn('output file created', report['cases'][0]['error'])

    def test_timeout_is_a_failure(self):
        # Inject TimeoutExpired to exercise the bounded-process failure path.
        from unittest.mock import patch
        with patch('corpus.subprocess.run', side_effect=subprocess.TimeoutExpired('fake', 0.01)), patch('corpus.platform.platform', return_value='test-platform'):
            report = corpus.run(Path(__file__), self.cases[:1], 0.01)
        self.assertEqual(report['passed'], 0)
        self.assertIn('timed out', report['cases'][0]['error'])


if __name__ == '__main__':
    unittest.main()
