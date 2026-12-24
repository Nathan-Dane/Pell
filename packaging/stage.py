"""Stage an existing Pell desktop executable for local Open With checks."""

import argparse
from pathlib import Path
import plistlib
import shutil
import sys


def macos(root):
    contents = root / "Pell.app/Contents"
    executable = contents / "MacOS/Pell"
    info = {
        "CFBundleIdentifier": "io.github.nathan-dane.PellLocal",
        "CFBundleName": "Pell",
        "CFBundleExecutable": executable.name,
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": "1",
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
    return executable, contents / "Info.plist", plistlib.dumps(info)


def windows(root):
    executable = root / "PellLocal.exe"
    # The Shell interprets percent placeholders in the command template.
    # This restriction applies only to the executable, never the chosen files.
    if any(c in str(executable) for c in '%"\r\n'):
        raise ValueError("use a Windows staging path without %, quotes or line breaks")
    key = r"HKEY_CURRENT_USER\Software\Classes\Applications\PellLocal.exe"
    path = str(executable).replace("\\", "\\\\")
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
    return executable, root / "OpenWith.reg.txt", data


def linux(root):
    executable = root / "bin/pell-local"
    entry = root / "share/applications/io.github.nathan_dane.PellLocal.desktop"
    path = str(executable)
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
    return executable, entry, desktop.encode("utf-8")


def stage(binary, destination, layout):
    if not binary.is_file():
        raise ValueError("expected a desktop executable file")
    root = destination.resolve()
    executable, metadata, data = layout(root)
    destination.mkdir(mode=0o700)
    for path in (executable, metadata):
        path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(binary, executable)
    executable.chmod(0o755)
    metadata.write_bytes(data)
    return executable, metadata


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("destination", type=Path, help="new directory on this host")
    args = parser.parse_args()
    try:
        for output in stage(args.binary, args.destination, {
            "darwin": macos, "win32": windows, "linux": linux,
        }[sys.platform]):
            print(output)
    except (OSError, ValueError) as error:
        parser.error(str(error))
