#!/usr/bin/env python3
"""Collects the third-party licenses Google's Android libraries carry.

    uv run tools/android/third-party-licenses.py target/android/deps/*.aar \
        >tools/android/licenses/google-third-party.txt

Firebase's and Play services' AARs each hold `third_party_licenses.json`
(component name -> byte range) and `third_party_licenses.txt` (the texts) for
the open-source code compiled into them. tools/android/build.sh caches the
pinned AARs in target/android/deps after a build with push. This writes one
entry per distinct license text, naming every component that uses it, in
name order, so the same AARs always give the same file.
"""

import json
import sys
import zipfile
from pathlib import Path


def main() -> None:
    aars = sorted(Path(arg) for arg in sys.argv[1:])
    if not aars:
        sys.exit('usage: third-party-licenses.py AAR...')
    texts: dict[str, set[str]] = {}
    sources: list[str] = []
    for aar in aars:
        with zipfile.ZipFile(aar) as archive:
            names = set(archive.namelist())
            if 'third_party_licenses.json' not in names:
                continue
            sources.append(aar.name)
            index = json.loads(archive.read('third_party_licenses.json'))
            blob = archive.read('third_party_licenses.txt')
            for component, span in index.items():
                text = blob[span['start'] : span['start'] + span['length']].decode('utf-8')
                texts.setdefault(text.strip('\n'), set()).add(component)
    if not sources:
        sys.exit('no AAR holds third_party_licenses.json')
    out = [
        'Third-party licenses in Google\'s Android libraries',
        '',
        'Taken from third_party_licenses.json and third_party_licenses.txt of:',
        *(f'- {name}' for name in sources),
    ]
    for text, components in sorted(texts.items(), key=lambda entry: (sorted(entry[1]), entry[0])):
        out += ['', '-' * 79, 'Used by: ' + ', '.join(sorted(components)), '', text]
    sys.stdout.write('\n'.join(out) + '\n')


if __name__ == '__main__':
    main()
