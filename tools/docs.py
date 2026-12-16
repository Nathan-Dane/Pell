"""Check tracked Markdown links and standalone SVG structure using Python 3."""
import re
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlsplit

tracked = subprocess.check_output(["git", "ls-files", "-z"]).decode().split("\0")
paths = {Path(p).resolve() for p in tracked if p}
for path in paths:
    if "fixtures" in path.parts:
        continue
    if path.suffix == ".md":
        for href in re.findall(r"\]\(([^)]+)\)", path.read_text(encoding="utf-8")):
            url = urlsplit(href)
            if not url.scheme and url.path and (path.parent / url.path).resolve() not in paths:
                raise SystemExit(f"{path}: missing link target {href}")
    if path.suffix == ".svg":
        if ET.parse(path).getroot().tag != "{http://www.w3.org/2000/svg}svg":
            raise SystemExit(f"{path}: expected an SVG root")
