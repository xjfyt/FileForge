"""Compare the six offline full-host Cargo graphs with the source notice inventory."""
import argparse
import json
import subprocess
import sys
import tomllib

import package_licenses as licenses


def inputs():
    lock = tomllib.loads((licenses.ROOT / 'Cargo.lock').read_text(encoding='utf-8'))
    inventory = json.loads((licenses.ROOT / 'licenses/cargo-inventory.json').read_bytes())
    return lock['package'], inventory['packages']


def target_keys(target):
    metadata = json.loads(licenses.run(
        'cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
        '--filter-platform', target, *licenses.feature_args('full')))
    external = {node['id'] for node in metadata['resolve']['nodes']} - set(metadata['workspace_members'])
    packages = [p for p in metadata['packages'] if p['id'] in external]
    if not external or {p['id'] for p in packages} != external:
        raise ValueError(f'{target}: missing resolved packages')
    return set(licenses.keyed(packages))


def identity(key):
    name, version, source = key
    return dict(name=name, version=version, source=source)


def compare(locked, inventory):
    lock = licenses.keyed(locked)
    records = licenses.keyed(inventory)
    listed = {key for key, record in records.items()
              if any(record.get(field) for field in ('files', 'inline_notices', 'upstream_notices'))}
    selected = set()
    gaps = {}
    counts = {}
    for target in sorted(licenses.TARGETS):
        keys = target_keys(target)
        if keys - lock.keys() or any(not source for _, _, source in keys):
            raise ValueError(f'{target}: external package without a locked source')
        selected.update(keys)
        missing = keys - listed
        counts[target] = dict(selected=len(keys), missing=len(missing))
        for key in missing:
            gaps.setdefault(key, []).append(target)
    return dict(distribution_approval=False, targets=counts, selected=len(selected),
                missing=[dict(identity(key), targets=gaps[key]) for key in sorted(gaps)],
                unused=[identity(key) for key in sorted(records.keys() - selected)])


def main():
    try:
        report = compare(*inputs())
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        print(f'Inventory comparison incomplete: {error}', file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2))
    return 1 if report['missing'] else 0


if __name__ == '__main__':
    argparse.ArgumentParser(description=__doc__).parse_args()
    sys.exit(main())
