"""Builds ios/Telltale/CodeTitles.json, a short English title for each trouble code.

Usage: python3 -I tools/code-titles.py <OBDex checkout> <dtc-database checkout>
Sources: github.com/foerbsnavi/OBDex (data: CC0) for the standard codes, and
github.com/Wal33D/dtc-database (MIT, see LICENSES-DATA.md) for Volkswagen's P1 codes.
"""

import json
import re
import sys
from pathlib import Path

obdex, other = map(Path, sys.argv[1:])
titles = {}
for file in sorted((obdex / "data/generic").glob("*.yaml")):
    for entry in re.split(r"^- code: ", file.read_text(), flags=re.M)[1:]:
        code = entry.split("\n", 1)[0].strip("'\" ")
        title = re.search(r"^  title:\n    en: (.+)$", entry, re.M).group(1).strip()
        if title[0] in "'\"":
            title = title[1:-1].replace("''", "'").replace('\\"', '"')
        titles[code] = title.replace('"', "")
for line in (other / "data/source-data/volkswagen_codes.txt").read_text().splitlines():
    code, _, title = line.partition(" - ")
    if re.fullmatch(r"P1[0-9A-F]{3}", code) and title:
        titles.setdefault(code, title.strip())
out = Path(__file__).parent.parent / "ios/Telltale/CodeTitles.json"
out.write_text(json.dumps(titles, indent=0, sort_keys=True, ensure_ascii=False) + "\n")
print(len(titles), "titles")
