#!/usr/bin/env python3
"""Stage AAPT string resources for notifications that run without Rust (Python 3.11+)."""
import re
import sys
import tomllib
from pathlib import Path
from xml.etree import ElementTree as ET

PLACEHOLDER = re.compile(r'\{([^{}]+)\}')
FORMAT_ARGS = {'count': '%1$d', 'error': '%1$s'}
ROOT = Path(__file__).resolve().parents[2]
PLATFORM = ROOT / 'lib/platform'


LIVE = 'live_activity.android.'
DEDICATED = PLATFORM / 'src/android/locales/messages.toml'


def catalog(path):
    """A locale file's strings by language tag, then flattened key: each `[key]` table has a
    `tag = "text"` line per language."""
    with path.open('rb') as file:
        tables = tomllib.load(file)
    out = {}

    def walk(table, key):
        for name, value in table.items():
            if isinstance(value, dict):
                walk(value, key + (name,))
            else:
                out.setdefault(name, {})['.'.join(key)] = value

    walk(tables, ())
    return out


def strings(tag, platform, phone, dedicated):
    live = {key.removeprefix(LIVE): value for key, value in platform[tag].items() if key.startswith(LIVE)}
    notices = phone[tag]
    shared = {
        **{f'live_{key}': value for key, value in live.items()},
        'push_needs_you': notices['phone.notices.needs_you'],
        'push_turn_finished': notices['phone.notices.turn_finished'],
    }
    if overlap := shared.keys() & dedicated[tag].keys():
        raise ValueError(f'{DEDICATED} {tag}: duplicating shared notification keys {sorted(overlap)}')
    return shared | dedicated[tag]


def generate(out):
    catalogs = catalog(PLATFORM / 'locales/messages.toml'), catalog(ROOT / 'app/aiden/locales/phone.toml'), catalog(DEDICATED)
    defaults = strings('en', *catalogs)
    for tag in sorted(catalogs[2]):
        path = f'{DEDICATED} {tag}'
        if not re.fullmatch(r'[a-z]{2,3}(?:-[A-Z][a-z]{3})?(?:-[A-Z]{2}|-[0-9]{3})?', tag):
            raise ValueError(f'{path}: expected a BCP 47 language tag')
        translated = strings(tag, *catalogs)
        if translated.keys() != defaults.keys():
            raise ValueError(f'{path}: notification keys differ from English')
        resources = ET.Element('resources')
        for key, value in sorted(translated.items()):
            # Android's string parser runs after XML parsing. Quote the whole value
            # to preserve whitespace and escape its backslash and double quote.
            args = PLACEHOLDER.findall(value)
            if not value.strip() or sorted(args) != sorted(PLACEHOLDER.findall(defaults[key])):
                raise ValueError(f'{path}: missing text or different placeholders in {key}')
            value = (value.replace('\\', '\\\\').replace('"', '\\"')
                     .replace('\n', '\\n').replace('\t', '\\t'))
            if args:
                value = PLACEHOLDER.sub(lambda match: FORMAT_ARGS[match[1]], value.replace('%', '%%'))
            ET.SubElement(resources, 'string', name=key).text = f'"{value}"'
        ET.indent(resources, space='    ')
        qualifier = 'values' if tag == 'en' else 'values-b+' + tag.replace('-', '+')
        directory = out / qualifier
        directory.mkdir(parents=True, exist_ok=True)
        ET.ElementTree(resources).write(directory / 'aiden_notifications.xml', encoding='utf-8', xml_declaration=True)


if __name__ == '__main__':
    generate(Path(sys.argv[1]))
