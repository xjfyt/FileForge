#!/usr/bin/env python3
"""Developer-only smoke validation; no Python is needed to use FileForge itself."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', required=True, type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    checks = 0
    with tempfile.TemporaryDirectory(prefix='fileforge-skill-') as temporary:
        root = Path(temporary).resolve()

        def run(arguments, expected=0, as_json=True):
            nonlocal checks
            command = [str(binary), '--root', str(root)]
            if as_json:
                command.append('--json')
            result = subprocess.run(command + arguments, capture_output=True, timeout=30)
            check(result.returncode == expected,
                  f'{arguments!r}: expected exit {expected}, got {result.returncode}; '
                  f'stderr={result.stderr!r}; stdout={result.stdout[:2000]!r}')
            checks += 1
            return json.loads(result.stdout) if as_json else result

        run(['capabilities'])
        run(['formats'])
        for dialect, delimiter in [('csv', ','), ('tsv', '\t')]:
            source = f'table.{dialect}'
            source_bytes = f'name{delimiter}value\n雪{delimiter}001\n<&{delimiter}42\n'.encode()
            (root / source).write_bytes(source_bytes)
            inspected = run(['inspect', source, '--sha256'])
            check(inspected['input']['sha256'] == hashlib.sha256(source_bytes).hexdigest(),
                  'Inspection digest is not exact input bytes')
            run(['extract', source, '--format', dialect])
            run(['plan', source, '--format', dialect, '--to', 'html'])
            convert = ['convert', source, '--format', dialect, '--to', 'html']
            report = run(convert)
            content = report['html'].encode('utf-8')
            digest = hashlib.sha256(content).hexdigest()
            check(report['output_sha256'] == digest, 'Wrong artifact digest')
            check(b'&lt;&amp;' in content and '雪'.encode() in content,
                  'Escaping or Unicode preservation failed')
            raw = run(convert, as_json=False)
            check(raw.stdout == content, 'JSON/raw artifact bytes differ')
            check(digest.encode() in raw.stderr, 'No raw stderr digest confirmation')
            artifact = f'{dialect}.html'
            (root / artifact).write_bytes(content)
            verify = ['verify', source, '--format', dialect, '--to', 'html',
                      '--against', artifact]
            matched = run(verify)
            check(matched['verification']['matches'] is True, 'Equal bytes mismatch')
            check(matched['verification']['scope'] == 'exact_generated_bytes',
                  'Unexpected verification scope')
            check((root / artifact).read_bytes() == content, 'Verify changed artifact')
            different = content + b'changed'
            (root / artifact).write_bytes(different)
            mismatch = run(verify, expected=6)
            check(mismatch['verification']['matches'] is False, 'Mismatch not detected')
            check((root / artifact).read_bytes() == different, 'Verify changed mismatch')
            check((root / source).read_bytes() == source_bytes, 'Source was modified')
            run(['verify', source, '--format', dialect, '--to', 'html',
                 '--against', source], expected=4)
        run(['plan', 'table.csv', '--to', 'pdf'], expected=3)
        run(['inspect', '../outside'], expected=4)
        run(['--max-bytes', '1', 'extract', 'table.csv', '--format', 'csv'], expected=4)
        (root / 'malformed.csv').write_bytes(b'"unterminated')
        failed = run(['convert', 'malformed.csv', '--format', 'csv', '--to', 'html'],
                     expected=2, as_json=False)
        check(failed.stdout == b'', 'Failed raw conversion leaked partial content')
        check(bool(failed.stderr), 'Failed raw conversion omitted diagnostics')
        check({p.name for p in root.iterdir()} ==
              {'table.csv', 'table.tsv', 'csv.html', 'tsv.html', 'malformed.csv'},
              'CLI unexpectedly created files')
    print(f'PASS: {checks} CLI checks; temporary fixtures removed; publication not tested')


if __name__ == '__main__':
    main()
