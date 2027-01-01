"""Stage an existing Pell desktop executable as a versioned package."""

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import plistlib
import re
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
import zlib

ROOT = Path(__file__).resolve().parent.parent
NOTICES = ("LICENSE", "LICENSES/AGPL-3.0-only.txt", "LICENSES/CC-BY-SA-4.0.txt")
# GPUI compiles its Metal shaders for this version. It is not a tested claim.
MACOS_FLOOR = "12.0"
MAX_REVIEWED_NOTICES = 16 * 1024 * 1024
LOCAL_ID = "io.github.nathan-dane.PellLocal"
PUBLIC_ID = "io.github.nathan-dane.Pell"
SEAL = "Contents/_CodeSignature/CodeResources"


# Each layout takes the final app directory and returns the executable's
# relative path, further files for the archive, and a file to keep beside it.
# Only the last may contain the absolute path, which is wrong after a move.
def macos(app, version, identifier=LOCAL_ID):
    executable = "Pell.app/Contents/MacOS/Pell"
    info = {
        "CFBundleIdentifier": identifier,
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


HOSTS = {"darwin": "macos", "win32": "windows", "linux": "linux"}


def target(data, *, installer=False):
    """Read the system and architecture from the executable's own header.

    An ELF header does not name Linux. Staging on the build host covers that.
    """
    def number(offset, size):
        return int.from_bytes(data[offset:offset + size], "little")

    system = arch = None
    if len(data) >= 32 and data[:4] == b"\xcf\xfa\xed\xfe":
        if number(12, 4) == 2:  # MH_EXECUTE
            system, arch = "macos", {0x0100000C: "arm64", 0x01000007: "x64"}.get(number(4, 4))
    elif len(data) >= 64 and data[:7] == b"\x7fELF\x02\x01\x01":
        # ET_EXEC, or ET_DYN for a PIE. A shared library has no entry point.
        if number(16, 2) in (2, 3) and number(24, 8):
            system, arch = "linux", {183: "arm64", 62: "x64"}.get(number(18, 2))
            if installer:
                check_elf_entry(data, number)
    elif len(data) >= 64 and data[:2] == b"MZ":
        pe = number(60, 4)
        optional = number(pe + 20, 2)
        if (data[pe:pe + 4] == b"PE\0\0"
                and optional >= 112  # PE32+ fields before the data directories
                and len(data) >= pe + 24 + optional
                and number(pe + 22, 2) & 0x2002 == 2  # EXECUTABLE_IMAGE, not DLL
                and number(pe + 24, 2) == 0x20B):  # PE32+
            system, arch = "windows", {0xAA64: "arm64", 0x8664: "x64"}.get(number(pe + 4, 2))
            if installer:
                check_gui_entry(data, number, pe, optional)
    if arch is None:
        raise ValueError("expected a 64-bit desktop executable for one architecture")
    return system, arch


def check_preview_macos(data):
    """Match the arm64 build target to the platform and floor in Info.plist."""
    if target(data) != ("macos", "arm64"):
        raise ValueError("expected an Apple silicon executable")
    count, size = struct.unpack_from("<II", data, 16)
    offset = 32
    end = offset + size
    if end > len(data) or count > size // 8:
        raise ValueError("invalid Mach-O load command table")

    minimum = None
    for _ in range(count):
        if end - offset < 8:
            raise ValueError("truncated Mach-O load command")
        command, length = struct.unpack_from("<II", data, offset)
        if length < 8 or length % 8 or length > end - offset:
            raise ValueError("invalid Mach-O load command size")
        if command in (0x24, 0x25, 0x2F, 0x30):  # Legacy LC_VERSION_MIN_*
            raise ValueError("expected modern Apple silicon deployment metadata")
        if command == 0x32:  # LC_BUILD_VERSION
            if minimum is not None or length < 24:
                raise ValueError("duplicate or truncated Mach-O build version")
            platform, minimum, _, tools = struct.unpack_from("<4I", data, offset + 8)
            if platform != 1 or length != 24 + 8 * tools:
                raise ValueError("expected a single macOS build version")
        offset += length
    if offset != end or minimum is None or minimum < (11 << 16):
        raise ValueError("missing or inconsistent Mach-O deployment metadata")
    major, minor = map(int, MACOS_FLOOR.split("."))
    if minimum > (major << 16 | minor << 8):
        raise ValueError(f"executable requires newer than macOS {MACOS_FLOOR}")


def check_elf_entry(data, number):
    entry = number(24, 8)
    # Require a complete ELF64 program table and a file-backed
    # entry point in an executable PT_LOAD segment.
    table, count = number(32, 8), number(56, 2)
    if (data[7] not in (0, 3) or number(20, 4) != 1
            or number(52, 2) != 64 or number(54, 2) != 56
            or table < 64 or table + count * 56 > len(data)):
        raise ValueError("invalid Linux ELF header")
    found = False
    for pos in range(table, table + count * 56, 56):
        if number(pos, 4) != 1:
            continue
        size = number(pos + 32, 8)
        if size > number(pos + 40, 8) or number(pos + 8, 8) + size > len(data):
            raise ValueError("invalid ELF load segment")
        if number(pos + 4, 4) & 1 and 0 <= entry - number(pos + 16, 8) < size:
            found = True
    if not found:
        raise ValueError("missing executable ELF entry point")


def check_gui_entry(data, number, pe, optional):
    header = pe + 24
    table, count = header + optional, number(pe + 6, 2)
    entry = number(header + 16, 4)
    if (pe < 64 or number(header + 68, 2) != 2  # WINDOWS_GUI
            or not entry or 112 + number(header + 108, 4) * 8 > optional
            or count > 96 or table + count * 40 > len(data)):
        raise ValueError("expected a Windows GUI executable")
    found = False
    for pos in range(table, table + count * 40, 40):
        size = number(pos + 16, 4)
        offset = number(pos + 20, 4)
        if size and (offset < table + count * 40 or offset + size > len(data)):
            raise ValueError("invalid PE section")
        # Exclude both file alignment padding and virtual zero-fill.
        virtual_size = number(pos + 8, 4)
        if (number(pos + 36, 4) & 0x20000000
                and 0 <= entry - number(pos + 12, 4) < min(size, virtual_size)):
            found = True
    if not found:
        raise ValueError("missing executable PE entry point")


def desktop_version():
    """Ask Cargo, so the workspace manifest stays the only place to change it."""
    result = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "metadata", "--format-version", "1",
         "--locked", "--no-deps"],
        cwd=ROOT, stdout=subprocess.PIPE, check=True)
    version, = [p["version"] for p in json.loads(result.stdout)["packages"]
                if p["name"] == "pell-desktop"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("expected a plain three-part version")
    return version


def file_mode(path, executable):
    return 0o755 if path == executable else 0o644


def pack(archive, files, executable):
    """Write only names, bytes and modes. Omit the builder's account details."""
    now = time.time()
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as output:
            for name, data in files.items():
                entry = zipfile.ZipInfo(name, time.localtime(now)[:6])
                entry.compress_type = zipfile.ZIP_DEFLATED
                entry.external_attr = (stat.S_IFREG | file_mode(name, executable)) << 16
                output.writestr(entry, data)
    else:
        with tarfile.open(archive, "x:gz") as output:
            for name, data in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                entry.mode = file_mode(name, executable)
                entry.mtime = int(now)
                output.addfile(entry, io.BytesIO(data))


def unpack(archive, data):
    """List every name, mode and content in a closed archive, to its end."""
    try:
        if archive.suffix == ".zip":
            with zipfile.ZipFile(io.BytesIO(data)) as source:
                if any(not stat.S_ISREG(entry.external_attr >> 16)
                       or entry.orig_filename != entry.filename for entry in source.infolist()):
                    raise ValueError("expected regular files in the zip")
                return [(entry.filename, stat.S_IMODE(entry.external_attr >> 16), source.read(entry))
                        for entry in source.infolist()]
        # tarfile stops before the gzip trailer. Decompress all of it first.
        content = io.BytesIO(gzip.decompress(data))
        with tarfile.open(fileobj=content, mode="r:") as source:
            return [(entry.name, entry.mode, source.extractfile(entry).read())
                    for entry in source]
    except (EOFError, tarfile.TarError, zipfile.BadZipFile, zlib.error) as error:
        raise ValueError(f"could not read the archive back: {error}") from error


def write_files(root, entries):
    for path, mode, content in entries:
        output = root / path
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_bytes(content)
        output.chmod(mode)


def check_tree(root, files, executable):
    """Check the exact package tree. Capture only the two outputs of codesign."""
    expected = {root / path for path in files}
    directories = {root / parent for path in files for parent in Path(path).parents}
    pending = [root]
    while pending:
        for path in pending.pop().iterdir():
            metadata = path.lstat()
            mode = metadata.st_mode
            if path in directories and stat.S_ISDIR(mode):
                pending.append(path)
                continue
            if path not in expected or not stat.S_ISREG(mode) or metadata.st_nlink != 1:
                raise ValueError(f"unexpected package entry: {path}")
            expected.remove(path)
            name = path.relative_to(root).as_posix()
            wanted = file_mode(name, executable)
            if os.name != "nt" and stat.S_IMODE(mode) != wanted:
                raise ValueError(f"wrong package permissions: {path}")
            data = path.read_bytes()
            if files[name] is None and data:
                files[name] = data
            elif data != files[name]:
                raise ValueError(f"wrong package contents: {path}")
    if expected:
        raise ValueError(f"missing package file: {expected.pop()}")


def sign(app):
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-",
                    "--preserve-metadata=entitlements", app], check=True)
    # codesign creates this file under the caller's umask.
    seal = app / SEAL
    metadata = seal.lstat()
    if not stat.S_ISREG(metadata.st_mode) or metadata.st_nlink != 1:
        raise ValueError("expected a regular seal file")
    seal.chmod(0o644)


def verify(app):
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", app], check=True)


def seal_details(app):
    return subprocess.run(["/usr/bin/codesign", "--display", "--verbose=2", app],
                          stderr=subprocess.PIPE, check=True).stderr.splitlines()


def check_identity(app, identifier):
    with (app / "Contents/Info.plist").open("rb") as source:
        info = plistlib.load(source)
    if not isinstance(info, dict) or info.get("CFBundleIdentifier") != identifier:
        raise ValueError(f"expected bundle identifier {identifier}")
    details = seal_details(app)
    identifiers = [line for line in details if line.startswith(b"Identifier=")]
    if identifiers != [f"Identifier={identifier}".encode()] or b"Signature=adhoc" not in details:
        raise ValueError(f"expected ad hoc seal for {identifier}")


def read_reviewed_notices(data, inputs):
    """Match both snapshots to the caller's independent review record."""
    path, notice_sha256, build_sha256 = inputs
    if hashlib.sha256(data).hexdigest() != build_sha256:
        raise ValueError("reviewed executable checksum mismatch")

    def open_notice(filename, flags):
        # On macOS refuse a swapped symlink or FIFO at open time too.
        return os.open(filename, flags | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))

    try:
        if not stat.S_ISREG(Path(path).lstat().st_mode):
            raise ValueError("expected a regular notice file")
        with open(path, "rb", opener=open_notice) as stream:
            if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
                raise ValueError("expected a regular notice file")
            content = stream.read(MAX_REVIEWED_NOTICES + 1)
    except OSError:
        raise ValueError("cannot read reviewed notices") from None
    if len(content) > MAX_REVIEWED_NOTICES or hashlib.sha256(content).hexdigest() != notice_sha256:
        raise ValueError("reviewed notices exceed 16 MiB or checksum differs")
    try:
        text = content.decode("utf-8-sig")
    except UnicodeDecodeError:
        raise ValueError("expected UTF-8 notices") from None
    if not text.strip() or "\0" in text:
        raise ValueError("expected nonblank notice text")
    return content


def stage(data, destination, system, arch, version, *, public=False, reviewed_notices=None):
    """Leave `ready` in a new destination only after every file is checked."""
    installer = public and system != "macos"
    if public and (system, arch) not in (
            ("macos", "arm64"), ("windows", "x64"), ("linux", "x64")):
        raise ValueError("--public requires macOS arm64, Windows x64 or Linux x64")
    ready = destination.resolve() / "ready"
    prefix = "Pell-Preview-" if public else "Pell-"
    name = f"{prefix}{version}-{system}-{arch}"
    if installer:
        if target(data, installer=True) != (system, arch) or HOSTS.get(sys.platform) != system:
            raise ValueError("installer input must match the target and staging system")
        name = f"Pell-InstallerInput-{version}-{system}-{arch}"
        executable = "Pell.exe" if system == "windows" else "usr/bin/pell"
        bundled, beside = {}, {}
    elif system == "macos":
        if public:
            check_preview_macos(data)
        identifier = PUBLIC_ID if public else LOCAL_ID
        executable, bundled, beside = macos(ready / name, version, identifier)
    else:
        layout = {"windows": windows, "linux": linux}[system]
        executable, bundled, beside = layout(ready / name, version)
    executable = f"{name}/{executable}"
    files = {executable: data}
    files.update((f"{name}/{path}", content) for path, content in bundled.items())
    notices = f"{name}/usr/share/doc/pell" if installer and system == "linux" else name
    if reviewed_notices is not None and not (public and system == "macos"):
        raise ValueError("--reviewed-notices requires the public Mac preview")
    texts = {path: (ROOT / path).read_bytes() for path in NOTICES}
    if reviewed_notices is not None:
        texts["THIRD-PARTY-NOTICES.txt"] = read_reviewed_notices(data, reviewed_notices)
    for path, content in texts.items():
        files[f"{notices}/{path}"] = content
        if public and system == "macos":
            # Keep the same licenses when only Pell.app is copied out of the ZIP.
            files[f"{name}/Pell.app/Contents/Resources/{path}"] = content
    if installer:
        files["SHA256SUMS"] = f"{hashlib.sha256(data).hexdigest()}  {executable}\n".encode()

    destination.mkdir(mode=0o700)
    work = ready.with_name("incomplete")
    work.mkdir()
    write_files(work, ((path, file_mode(path, executable), content)
                       for path, content in {**files, **beside}.items()))
    if installer:
        check_tree(work, files, executable)
        work.rename(ready)
        return [ready / executable, ready / "SHA256SUMS"]
    if system == "macos":
        app = Path(name) / "Pell.app"
        # Compare the complete copy to the identified input before signing.
        check_tree(work, files, executable)
        sign(work / app)
        verify(work / app)
        files[executable] = None
        files[(app / SEAL).as_posix()] = None
        check_tree(work, files, executable)

    archive = work / (name + (".tar.gz" if system == "linux" else ".zip"))
    pack(archive, files, executable)
    archive_data = archive.read_bytes()
    entries = unpack(archive, archive_data)
    if entries != [(path, file_mode(path, executable), content)
                   for path, content in files.items()]:
        raise ValueError("the archive does not match the staged files")
    if system == "macos":
        # Only materialize entries after checking every name, mode and byte.
        with tempfile.TemporaryDirectory(dir=work.parent) as folder:
            extracted = Path(folder).resolve()
            write_files(extracted, entries)
            del entries
            verify(extracted / app)
            check_tree(extracted, files, executable)
            check_identity(extracted / app, identifier)
        beside["BUILD-SHA256"] = (hashlib.sha256(data).hexdigest() + "\n").encode()
    archive_sum = f"{hashlib.sha256(archive_data).hexdigest()}  {archive.name}\n".encode()
    if public:
        beside[archive.name + ".sha256"] = archive_sum
    checksums = archive_sum + f"{hashlib.sha256(files[executable]).hexdigest()}  {executable}\n".encode()
    (work / "SHA256SUMS").write_bytes(checksums)
    if system == "macos":
        write_files(work, ((path, 0o644, content) for path, content in beside.items()))
        for path in (archive, work / "SHA256SUMS"):
            path.chmod(0o644)
        check_tree(work, {**files, **beside, archive.name: archive_data,
                          "SHA256SUMS": checksums}, executable)
    work.rename(ready)
    return [ready / path for path in (executable, *beside, archive.name, "SHA256SUMS")]


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--public", action="store_true",
                        help="stage the Apple silicon preview ZIP or provisional installer "
                             "inputs only for Windows x64 or Linux x64")
    parser.add_argument("--reviewed-notices", nargs=3,
                        metavar=("FILE", "NOTICE_SHA256", "BUILD_SHA256"),
                        help="public Mac only: reviewed UTF-8 text up to 16 MiB and independent "
                             "lowercase SHA-256 digests of the text and original executable")
    parser.add_argument("binary", type=Path)
    parser.add_argument("destination", type=Path, help="new directory on this host")
    args = parser.parse_args(arguments)
    try:
        if not args.binary.is_file():
            raise ValueError("expected a desktop executable file")
        # Read once, so a rebuild cannot change the file after it is identified.
        data = args.binary.read_bytes()
        system, arch = target(data)
        if system != HOSTS.get(sys.platform):
            raise ValueError("stage the executable on the system it was built for")
        outputs = stage(data, args.destination, system, arch, desktop_version(),
                        public=args.public, reviewed_notices=args.reviewed_notices)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
    # The package is complete. A narrow console encoding must not fail it now.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="backslashreplace")
    for output in outputs:
        print(output)


if __name__ == "__main__":
    main()
