#!/usr/bin/env python3
"""Convert Jürg Müller's ElsterTable.inc; preserve source order and duplicates."""
import json
import re
import sys
from pathlib import Path

source = Path(sys.argv[1]).read_text(encoding='latin1')
body = source.split('static const ElsterIndex ElsterTable[]', 1)[1].split('};', 1)[0]
pattern = re.compile(r'^\s*\{\s*"([^"]*)"\s*,\s*(0x[0-9a-fA-F]+)\s*,\s*(\w+)\s*\}')
rows = []
for line in body.splitlines():
    match = pattern.match(line)
    if match:
        name, index, kind = match.groups()
        rows.append((name, int(index, 16), 'et_default' if kind == '0' else kind))
    elif line.strip().startswith('{') and '"' in line:
        raise ValueError(f'Unparsed row: {line}')
if not rows:
    raise ValueError('Empty table')
with Path(sys.argv[2]).open('w', encoding='utf8') as out:
    out.write('# Derived from ElsterTable.inc by Jürg Müller (can_progs, 2020 archive).\n# LGPL-3.0; provisional mappings, verify on actual equipment.\n')
    for name, index, kind in rows:
        out.write(f'\n[[parameter]]\nindex = 0x{index:04x}\nname = {json.dumps(name, ensure_ascii=False)}\nkind = "{kind}"\n')
print(f'{len(rows)} entries')
