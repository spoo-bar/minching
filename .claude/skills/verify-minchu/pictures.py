#!/usr/bin/env python3
"""Takes the pictures out of a job log of windows-runner.yml.

Usage: pictures.py job.log folder
"""
import base64
import re
import sys
from pathlib import Path

log, folder = Path(sys.argv[1]), Path(sys.argv[2])
pictures, current = {}, None
for line in log.read_text(encoding="utf-8-sig").splitlines():
    text = re.sub(r"^\S+Z ", "", line)
    if found := re.fullmatch(r"PICTURE ([\w-]+/[\w-]+\.png)", text):
        current = pictures.setdefault(found[1], [])
    elif not re.fullmatch(r"[A-Za-z0-9+/]+=*", text):
        current = None
    elif current is not None:
        current.append(text)
for name, parts in pictures.items():
    path = folder / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(base64.b64decode("".join(parts)))
    print(path)
if not pictures:
    sys.exit("The log has no pictures")
