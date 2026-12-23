#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The plugin's own version, id and name, read from its source (no duplicated constant).

Reads [package] version from PLUGIN_VERSION_FILE and the DESCRIPTOR fields (id, name, version)
from PLUGIN_SOURCE_FILE, verifying both versions agree.
"""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from release_conf import REPO, conf


def descriptor():
    c = conf()
    toml = open(os.path.join(REPO, c['PLUGIN_VERSION_FILE']), encoding='utf-8').read()
    source = open(os.path.join(REPO, c['PLUGIN_SOURCE_FILE']), encoding='utf-8').read()
    package = re.search(r'^\[package\]\s*$(.*?)(?=^\[|\Z)', toml, re.M | re.S)
    crate_ver = package and re.search(r'^version = "([^"]*)"', package.group(1), re.M)
    desc_block = re.search(r'const DESCRIPTOR: Descriptor = Descriptor \{(.*?)\};', source, re.S)
    if not crate_ver or not desc_block:
        sys.exit(f"version.py: no version or DESCRIPTOR in {c['PLUGIN_VERSION_FILE']} and {c['PLUGIN_SOURCE_FILE']}")
    body = desc_block.group(1)
    fields = {}
    for key in ('id', 'name', 'version'):
        m = re.search(rf'\b{key}:\s*c"([^"]*)"', body)
        if not m:
            sys.exit(f"version.py: DESCRIPTOR missing {key} in {c['PLUGIN_SOURCE_FILE']}")
        fields[key] = m.group(1)
    if fields['version'] != crate_ver.group(1):
        sys.exit(f"version.py: DESCRIPTOR version {fields['version']!r} != Cargo.toml {crate_ver.group(1)!r}")
    return fields


if __name__ == '__main__':
    print(descriptor()['version'])
