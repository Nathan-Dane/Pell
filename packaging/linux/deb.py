"""Author a local Ubuntu 24.04 amd64 DEB without installing or registering it.

On the target builder, run stage.py --public first. Pass its ready directory,
the independent release build SHA-256 and an approved maintainer contact.
Optionally pass --reviewed-notices FILE NOTICE_SHA256 for this exact build.
Use an independent review record for both digests. The UTF-8 notice text
is installed as /usr/share/doc/pell/THIRD-PARTY-NOTICES.txt.
Use a fresh destination under a private parent outside the staged input.
Requires Cargo for the workspace version and dpkg-dev for dpkg-shlibdeps.
Only destination/ready contains the completed DEB and adjacent SHA-256.

Before release, verify provenance, third-party notices and corresponding source,
inspect with dpkg-deb and check runtime dependencies including dynamic loading.
Test installation, upgrade, removal, Open With and user-selected defaults for
each type on GNOME Wayland and Xorg. This tool proves none of those gates.
"""

import argparse
import gzip
import hashlib
import io
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import stage

BINARY = "usr/bin/pell"
DESKTOP = "usr/share/applications/io.github.nathan_dane.Pell.desktop"
ENTRY = b"""[Desktop Entry]
Type=Application
Name=Pell
Exec=/usr/bin/pell %F
MimeType=text/plain;text/csv;text/tab-separated-values;
"""


def checked_payload(ready, version, digest, reviewed_notices=None):
    if not stat.S_ISDIR(ready.lstat().st_mode):
        raise ValueError("expected a real installer input directory")
    prefix = f"Pell-InstallerInput-{version}-linux-x64/"
    executable = prefix + BINARY
    files = {executable: None, "SHA256SUMS": f"{digest}  {executable}\n".encode()}
    for notice in stage.NOTICES:
        files[prefix + "usr/share/doc/pell/" + notice] = (stage.ROOT / notice).read_bytes()
    # check_tree captures the executable only after checking its type and mode.
    stage.check_tree(ready, files, executable)
    data = files[executable]
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("executable differs from the build record")
    if stage.target(data, installer=True) != ("linux", "x64"):
        raise ValueError("expected a Linux amd64 executable")
    if reviewed_notices is not None:
        path, notice_digest = reviewed_notices
        files[prefix + "usr/share/doc/pell/THIRD-PARTY-NOTICES.txt"] = stage.read_reviewed_notices(
            data, (path, notice_digest, digest))
    del files["SHA256SUMS"]
    return {path[len(prefix):]: content for path, content in files.items()}


def dependencies(work, data, maintainer):
    # Analyze a private copy of the exact bytes that go into the data archive.
    source = work / "debian"
    source.mkdir()
    (source / "control").write_text(
        f"Source: pell\nMaintainer: {maintainer}\n\n"
        "Package: pell\nArchitecture: amd64\nDescription: Pell text editor\n",
        encoding="utf-8")
    stage.write_files(work, [(BINARY, 0o755, data)])
    result = subprocess.run(
        ["/usr/bin/dpkg-shlibdeps", "-O", "-e" + BINARY], cwd=work,
        stdout=subprocess.PIPE, check=True)
    if (work / BINARY).read_bytes() != data:
        raise ValueError("dependency analysis copy changed")
    # Accept a single substvar with ordinary library package relationships.
    package = r"[a-z0-9][a-z0-9+.-]+(?: \(>= [0-9][A-Za-z0-9.+:~-]*\))?"
    match = re.fullmatch(rf"shlibs:Depends=({package}(?:, {package})*)\n",
                         result.stdout.decode("ascii"))
    if not match:
        raise ValueError("missing or unsupported dpkg-shlibdeps dependencies")
    return match[1]


def archive(files):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        directories = {parent for path in files for parent in Path(path).parents}
        for parent in sorted(directories):
            entry = tarfile.TarInfo("." if parent == Path(".") else "./" + parent.as_posix())
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            entry.uname = entry.gname = "root"
            tar.addfile(entry)
        for path, data in files.items():
            entry = tarfile.TarInfo("./" + path)
            entry.mode = stage.file_mode(path, BINARY)
            entry.uname = entry.gname = "root"
            entry.size = len(data)
            tar.addfile(entry, io.BytesIO(data))
    return gzip.compress(stream.getvalue(), compresslevel=6, mtime=0)


def package(control, payload):
    # Debian binary format 2.0 uses three short ar names and even alignment.
    output = io.BytesIO()
    output.write(b"!<arch>\n")
    for name, data in (("debian-binary", b"2.0\n"),
                       ("control.tar.gz", archive({"control": control})),
                       ("data.tar.gz", archive(payload))):
        output.write(f"{name:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(data):<10}`\n".encode())
        output.write(data)
        if len(data) % 2:
            output.write(b"\n")
    return output.getvalue()


def author(ready, destination, digest, maintainer, *, reviewed_notices=None):
    if not re.fullmatch("[0-9a-f]{64}", digest):
        raise ValueError("expected a lowercase build SHA-256")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 .'-]* <[\w.+-]+@[\w.-]+\.[a-zA-Z]+>",
                        maintainer, re.ASCII):
        raise ValueError("expected a maintainer name and email")
    if ready.resolve() in destination.resolve().parents:
        raise ValueError("keep output outside the installer input")
    version = stage.desktop_version()
    payload = checked_payload(ready, version, digest, reviewed_notices)
    destination.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(dir=destination) as folder:
        depends = dependencies(Path(folder), payload[BINARY], maintainer)
    if (stage.desktop_version() != version
            or checked_payload(ready, version, digest, reviewed_notices) != payload):
        raise ValueError("installer input changed during dependency analysis")
    payload[DESKTOP] = ENTRY
    control = (
        f"Package: pell\nVersion: {version}\nArchitecture: amd64\n"
        f"Maintainer: {maintainer}\nSection: editors\nPriority: optional\n"
        f"Depends: {depends}\nDescription: Pell text and table editor\n"
    ).encode()
    name = f"pell_{version}_amd64.deb"
    data = package(control, payload)
    checksum = f"{hashlib.sha256(data).hexdigest()}  {name}\n".encode()
    files = {name: data, name + ".sha256": checksum}
    work = destination / "incomplete"
    work.mkdir()
    stage.write_files(work, ((path, 0o644, content) for path, content in files.items()))
    stage.check_tree(work, files, None)
    complete = destination / "ready"
    work.rename(complete)
    return complete / name


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("ready", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--build-sha256", required=True)
    parser.add_argument("--reviewed-notices", nargs=2, metavar=("FILE", "NOTICE_SHA256"),
                        help="reviewed text up to 16 MiB and its lowercase SHA-256")
    parser.add_argument("--maintainer", required=True, metavar="'Name <email>'")
    args = parser.parse_args()
    try:
        if sys.platform != "linux" or platform.machine() != "x86_64":
            raise ValueError("requires Ubuntu 24.04 amd64")
        release = platform.freedesktop_os_release()
        if (release["ID"], release.get("VERSION_ID")) != ("ubuntu", "24.04"):
            raise ValueError("requires Ubuntu 24.04 amd64")
        print(author(args.ready, args.destination, args.build_sha256, args.maintainer,
                     reviewed_notices=args.reviewed_notices))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
