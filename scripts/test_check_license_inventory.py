"""Synthetic Cargo graphs only. No compiler, Cargo cache or policy changes."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import subprocess
import unittest
from unittest.mock import patch

import check_license_inventory as check


def package(revision):
    return dict(id=revision, name='sample', version='1.0.0',
                source='git+https://example.org/sample#' + revision * 40)


def graph(*selected):
    return json.dumps(dict(
        workspace_members=['cli'],
        packages=[dict(id='cli'), package('a'), package('b'), package('c')],
        resolve=dict(nodes=[dict(id=i) for i in ('cli', *selected)])))


class InventoryComparison(unittest.TestCase):
    def test_same_version_different_source_and_target_are_distinct(self):
        targets = sorted(check.licenses.TARGETS)
        self.assertEqual(len(targets), 6)
        graphs = [graph('a', 'b') if t in targets[:2] else graph('a') for t in targets]
        with patch.object(check.licenses, 'run', side_effect=graphs) as run:
            result = check.compare([package(r) for r in 'abc'], [
                dict(package('a'), files={'LICENSE': 'hash'}),
                dict(package('c'), inline_notices={'README': {}})])
        self.assertEqual([call.args for call in run.call_args_list], [
            ('cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
             '--filter-platform', target, *check.licenses.feature_args('full')) for target in targets])
        self.assertEqual(result['selected'], 2)
        self.assertEqual(result['missing'], [dict(
            name='sample', version='1.0.0', source=package('b')['source'], targets=targets[:2])])
        self.assertEqual(result['unused'][0]['source'], package('c')['source'])
        for target in targets:
            self.assertEqual(result['targets'][target]['missing'], int(target in targets[:2]))

    def test_empty_record_is_missing_but_supplement_counts_as_a_reference(self):
        with patch.object(check.licenses, 'run', return_value=graph('a')):
            self.assertEqual(len(check.compare([package('a')], [package('a')])['missing']), 1)
            complete = check.compare([package('a')], [
                dict(package('a'), upstream_notices=[{'path': 'fixture'}])])
        self.assertFalse(complete['missing'])
        self.assertFalse(complete['distribution_approval'])

    def test_incomplete_or_inconsistent_inputs_cannot_produce_a_clean_report(self):
        for data, records in [(graph(), []), (graph('unknown'), []), (graph('b'), []),
                              (graph('a'), [package('a'), package('a')])]:
            with self.subTest(data=data, records=records), patch.object(
                    check.licenses, 'run', return_value=data), self.assertRaises(ValueError):
                check.compare([package('a')], records)

    def test_exit_code_reports_gaps_without_granting_distribution_approval(self):
        listed = dict(package('a'), inline_notices={'README': {'lines': [1, 2]}})
        for records, expected in [([], 1), ([listed], 0)]:
            out = io.StringIO()
            with patch.object(check.licenses, 'run', return_value=graph('a')), \
                    patch.object(check, 'inputs', return_value=([package('a')], records)), \
                    redirect_stdout(out):
                self.assertEqual(check.main(), expected)
            self.assertFalse(json.loads(out.getvalue())['distribution_approval'])

    def test_incomplete_metadata_has_no_partial_json(self):
        out = io.StringIO()
        with patch.object(check.licenses, 'run', side_effect=[
                graph('a'), subprocess.CalledProcessError(1, 'cargo')]), \
                patch.object(check, 'inputs', return_value=([package('a')], [])), \
                redirect_stderr(io.StringIO()), redirect_stdout(out):
            self.assertEqual(check.main(), 2)
        self.assertEqual(out.getvalue(), '')


if __name__ == '__main__':
    unittest.main()
