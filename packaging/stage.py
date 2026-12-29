"""Stage an existing Pell desktop executable as a versioned local package."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tarfile
import time
import zipfile

ROOT = Path(__file__).resolve().parent.parent
NOTICES = ("LICENSE", "LICENSES/AGPL-3.0-only.txt", "LICENSES/CC-BY-SA-4.0.txt")
# GPUI compiles its Metal shaders for this version. It is not a tested claim.
MACOS_FLOOR = "12.0"


# Each layout takes the final app directory and returns the executable's
# relative path, further files for the archive, and a file to keep beside it.
# Only the last may contain the absolute path, which is wrong after a move.
def macos(app, version):
    executable = "Pell.app/Contents/MacOS/Pell"
    info = {
        "CFBundleIdentifier": "io.github.nathan-dane.PellLocal",
        "CFBundleName": "Pell",
        "CFBundleExecutable": "Pell",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": MACOS_FLOOR,
        "CFBundleDocumentTypes": [{
            "CFBundleTypeName": "Text files",
            "CFBundleTypeRole": "Editor",
            "LSHandlerRank": "Alternate",
            "LSItemContentTypes": [
                "public.plain-text",
                "public.comma-separated-values-text",
                "public.tab-separated-values-text",
            ],
        }],
    }
    return executable, {"Pell.app/Contents/Info.plist": plistlib.dumps(info)}, {}


def windows(app, version):
    executable = "PellLocal.exe"
    path = str(app / executable)
    # The Shell interprets percent placeholders in the command template.
    # This restriction applies only to the executable, never the chosen files.
    if any(c in path for c in '%"\r\n'):
        raise ValueError("use a Windows staging path without %, quotes or line breaks")
    key = r"HKEY_CURRENT_USER\Software\Classes\Applications\PellLocal.exe"
    path = path.replace("\\", "\\\\")
    registry = rf'''Windows Registry Editor Version 5.00

[{key}]
"FriendlyAppName"="Pell"

[{key}\SupportedTypes]
".txt"=""
".csv"=""
".tsv"=""

[{key}\shell\open]
"MultiSelectModel"="Document"

[{key}\shell\open\command]
@="\"{path}\" \"%1\""

'''
    data = b"\xff\xfe" + registry.replace("\n", "\r\n").encode("utf-16-le")
    return executable, {}, {"OpenWith.reg.txt": data}


def linux(app, version):
    executable = "bin/pell-local"
    path = str(app / executable)
    if any(c in path for c in "=\r\n\t"):
        raise ValueError("use a Linux staging path without =, tabs or line breaks")
    # Quote Exec first, then escape backslashes for the desktop string layer.
    quoted = "".join("\\" + c if c in '\\"$`' else c for c in path)
    escaped = quoted.replace("\\", "\\\\").replace("%", "%%")
    desktop = f'''[Desktop Entry]
Type=Application
Name=Pell
Exec="{escaped}" %F
MimeType=text/plain;text/csv;text/tab-separated-values;
'''
    entry = "share/applications/io.github.nathan_dane.PellLocal.desktop"
    return executable, {}, {entry: desktop.encode("utf-8")}


LAYOUTS = {"macos": macos, "windows": windows, "linux": linux}
HOSTS = {"darwin": "macos", "win32": "windows", "linux": "linux"}


def target(data):
    """Read the system and architecture from the executable's own header."""
    def number(offset, size):
        return int.from_bytes(data[offset:offset + size], "little")

    if data[:4] == b"\xcf\xfa\xed\xfe":
        found = "macos", {0x0100000C: "arm64", 0x01000007: "x64"}.get(number(4, 4))
    elif data[:6] == b"\x7fELF\x02\x01":
        found = "linux", {183: "arm64", 62: "x64"}.get(number(18, 2))
    elif data[:2] == b"MZ" and data[number(60, 4):][:4] == b"PE\0\0":
        found = "windows", {0xAA64: "arm64", 0x8664: "x64"}.get(number(number(60, 4) + 4, 2))
    else:
        found = None, None
    if None in found:
        raise ValueError("expected a 64-bit desktop executable for one architecture")
    return found


def desktop_version():
    """Ask Cargo, so the workspace manifest stays the only place to change it."""
    result = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "metadata", "--format-version", "1",
         "--no-deps"],
        cwd=ROOT, stdout=subprocess.PIPE, check=True)
    version, = [p["version"] for p in json.loads(result.stdout)["packages"]
                if p["name"] == "pell-desktop"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("expected a plain three-part version")
    return version


def pack(archive, files, executable):
    """Write only names, bytes and modes. Omit the builder's account details."""
    now = time.time()
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as output:
            for name, data in files.items():
                entry = zipfile.ZipInfo(name, time.localtime(now)[:6])
                entry.compress_type = zipfile.ZIP_DEFLATED
                entry.external_attr = (0o100755 if name == executable else 0o100644) << 16
                output.writestr(entry, data)
    else:
        with tarfile.open(archive, "x:gz") as output:
            for name, data in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                entry.mode = 0o755 if name == executable else 0o644
                entry.mtime = int(now)
                output.addfile(entry, io.BytesIO(data))


def unpack(archive):
    """Read a closed archive back without extracting it."""
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as source:
            return {name: source.read(name) for name in source.namelist()}
    with tarfile.open(archive) as source:
        return {entry.name: source.extractfile(entry).read() for entry in source}


def stage(binary, destination, system, arch, version):
    """Leave `ready` in a new destination only after every file is checked."""
    data = binary.read_bytes()
    ready = destination.resolve() / "ready"
    name = f"Pell-{version}-{system}-{arch}"
    executable, bundled, beside = LAYOUTS[system](ready / name, version)
    executable = f"{name}/{executable}"
    files = {executable: data}
    files.update((f"{name}/{path}", content) for path, content in bundled.items())
    files.update((f"{name}/{path}", (ROOT / path).read_bytes()) for path in NOTICES)

    destination.mkdir(mode=0o700)
    work = ready.with_name("incomplete")
    work.mkdir()
    for path, content in {**files, **beside}.items():
        output = work / path
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_bytes(content)
        output.chmod(0o755 if path == executable else 0o644)
    archive = work / (name + (".tar.gz" if system == "linux" else ".zip"))
    pack(archive, files, executable)
    packed = unpack(archive)
    if packed != files:
        raise ValueError("the archive does not match the staged files")
    sums = {archive.name: archive.read_bytes(), executable: packed[executable]}
    (work / "SHA256SUMS").write_bytes("".join(
        f"{hashlib.sha256(content).hexdigest()}  {path}\n"
        for path, content in sums.items()).encode())
    work.rename(ready)
    return [ready / path for path in (executable, *beside, archive.name, "SHA256SUMS")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("destination", type=Path, help="new directory on this host")
    args = parser.parse_args()
    try:
        system, arch = target(args.binary.read_bytes())
        if system != HOSTS.get(sys.platform):
            raise ValueError("stage the executable on the system it was built for")
        for output in stage(args.binary, args.destination, system, arch, desktop_version()):
            print(output)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
