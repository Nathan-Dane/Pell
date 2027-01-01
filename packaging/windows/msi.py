"""Write Pell.wxs beside the checked ready directory from stage.py --public."""

import argparse
import hashlib
from pathlib import Path, PureWindowsPath
import re
import stat
import sys
import tomllib
import uuid
from xml.etree import ElementTree as ET

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import stage


NOTICE_FILE = "THIRD-PARTY-NOTICES.txt"
UPGRADE = uuid.UUID("8087d85a-11fc-4636-9f35-61979c861153")
CAPABILITIES = r"Software\Pell\Capabilities"
TYPES = {".txt": "Text", ".csv": "CSV", ".tsv": "TSV"}


def workspace_version():
    with (stage.ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    # Windows Installer compares only three numeric fields.
    if (not isinstance(version, str)
            or not re.fullmatch(r"(?:0|[1-9][0-9]{0,2})\.(?:0|[1-9][0-9]{0,2})\."
                                r"(?:0|[1-9][0-9]{0,4})", version)
            or any(int(v) > limit for v, limit in zip(version.split("."), (255, 255, 65535)))):
        raise ValueError("expected an MSI version up to 255.255.65535")
    return version


def check_inputs(destination, folder, digest):
    if not re.fullmatch("[0-9a-f]{64}", digest):
        raise ValueError("expected a lowercase build SHA-256")
    executable = f"{folder}/Pell.exe"
    files = {f"{folder}/{name}": (stage.ROOT / name).read_bytes() for name in stage.NOTICES}
    files["SHA256SUMS"] = f"{digest}  {executable}\n".encode()
    files[executable] = None

    # Check exact spellings even on case-insensitive hosts. Reject junctions
    # before walking into them or reading any payload through them.
    directories = {"", "ready", f"ready/{folder}", f"ready/{folder}/LICENSES"}
    expected = directories | {f"ready/{name}" for name in files}
    pending = [destination]
    while pending:
        path = pending.pop()
        name = path.relative_to(destination).as_posix() if path != destination else ""
        info = path.lstat()
        if (name not in expected
                or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            raise ValueError(f"unexpected input: {path}")
        expected.remove(name)
        if name in directories and stat.S_ISDIR(info.st_mode):
            pending.extend(path.iterdir())
        elif name in directories or not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError(f"expected plain installer inputs: {path}")
    if expected:
        raise ValueError(f"missing input: {min(expected)}")

    stage.check_tree(destination / "ready", files, executable)
    data = files[executable]
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("Pell.exe differs from the build record")
    if stage.target(data, installer=True) != ("windows", "x64"):
        raise ValueError("expected a Windows x64 GUI build")
    return data


def source(version, folder, *, include_notices=False):
    wix = ET.Element("Wix", xmlns="http://wixtoolset.org/schemas/v4/wxs")
    package = ET.SubElement(wix, "Package", Name="Pell", Manufacturer="Nathan Dane",
                            Version=version, UpgradeCode=str(UPGRADE), Scope="perUser")
    ET.SubElement(package, "MajorUpgrade", Schedule="afterInstallInitialize",
                  DowngradeErrorMessage="A newer version of Pell is already installed.")
    ET.SubElement(package, "MediaTemplate", EmbedCab="yes")
    ET.SubElement(package, "Property", Id="MSIRESTARTMANAGERCONTROL", Value="DisableShutdown")
    ET.SubElement(package, "Property", Id="MSIDISABLERMRESTART", Value="1")
    local = ET.SubElement(package, "StandardDirectory", Id="LocalAppDataFolder")
    programs = ET.SubElement(local, "Directory", Id="ProgramsDir", Name="Programs")
    app = ET.SubElement(programs, "Directory", Id="PellDir", Name="Pell")
    licenses = ET.SubElement(app, "Directory", Id="LicenseDir", Name="LICENSES")
    feature = ET.SubElement(package, "Feature", Id="Pell", Title="Pell", Level="1")

    def component(identity, directory):
        ET.SubElement(feature, "ComponentRef", Id=identity)
        return ET.SubElement(directory, "Component", Id=identity,
                             Guid=str(uuid.uuid5(UPGRADE, identity)), Bitness="always64")

    def registry(owner, key, value, name=None, *, primary=False):
        row = ET.SubElement(owner, "RegistryValue", Root="HKCU", Key=key,
                            Type="string", Value=value)
        if name is not None:
            row.set("Name", name)
        if primary:
            row.set("KeyPath", "yes")

    # Keep one stable HKCU key path per file. Remove only empty app folders.
    cleanup = set()
    files = {path: str(PureWindowsPath("ready", folder, path))
             for path in ("Pell.exe", *stage.NOTICES)}
    if include_notices:
        files[NOTICE_FILE] = NOTICE_FILE
    for path, relative in files.items():
        directory = licenses if path.startswith("LICENSES/") else app
        identity = path.replace("/", "_").replace("-", "_")
        owner = component("File_" + identity, directory)
        registry(owner, r"Software\Pell\Installer", version, identity, primary=True)
        ET.SubElement(owner, "File", Id=identity, Source=relative)
        if directory not in cleanup:
            ET.SubElement(owner, "RemoveFolder", Id="Remove" + directory.get("Id"), On="uninstall")
            cleanup.add(directory)

    owner = component("Registration", app)
    registry(owner, r"Software\RegisteredApplications", CAPABILITIES, "Pell", primary=True)
    registry(owner, CAPABILITIES, "Pell", "ApplicationName")
    registry(owner, CAPABILITIES, "Edit text, CSV and TSV files.", "ApplicationDescription")
    for extension, kind in TYPES.items():
        progid = "Pell." + kind
        key = rf"Software\Classes\{progid}"
        registry(owner, CAPABILITIES + r"\FileAssociations", progid, extension)
        registry(owner, rf"Software\Classes\{extension}\OpenWithProgids", "", progid)
        registry(owner, key, f"Pell {kind} Document")
        registry(owner, key + r"\shell\open\command", '"[#Pell.exe]" "%1"')
    ET.indent(wix)
    return ET.tostring(wix, encoding="utf-8", xml_declaration=True) + b"\n"


def author(destination, digest, reviewed_notices=None):
    version = workspace_version()
    folder = f"Pell-InstallerInput-{version}-windows-x64"
    data = check_inputs(destination, folder, digest)
    xml = source(version, folder, include_notices=reviewed_notices is not None)
    if reviewed_notices is not None:
        path, pin = reviewed_notices
        content = stage.read_reviewed_notices(data, (path, pin, digest))
        # Keep ready unchanged and bind only the fixed sibling of Pell.wxs.
        sibling = destination / NOTICE_FILE
        with sibling.open("xb") as output:
            output.write(content)
        info = sibling.lstat()
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                or stage.read_reviewed_notices(data, (sibling, pin, digest)) != content):
            raise ValueError("expected an unchanged plain notice copy")
    with (destination / "Pell.wxs").open("xb") as output:
        output.write(xml)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, allow_abbrev=False,
        epilog="Use Python 3.11+ and a private, unchanged staging destination. "
               "Recheck the optional notice copy at bind time. Before any build, review WiX v4 licensing and "
               "availability, recheck inputs and use that destination as the working "
               "directory with -arch x64. Release still requires notices and corresponding "
               "source review, artifact verification and native Windows install, upgrade, "
               "files-in-use, repair, uninstall and user-selected default checks.")
    parser.add_argument("destination", type=Path, help="directory containing only ready")
    parser.add_argument("sha256", help="lowercase Pell.exe SHA-256 from the independent "
                        "build record for this checkout, not from staged SHA256SUMS")
    parser.add_argument("--reviewed-notices", nargs=2, metavar=("FILE", "NOTICE_SHA256"),
                        help="copy reviewed UTF-8 text beside Pell.wxs. Supply both SHA-256 "
                        "values from the same independent review record.")
    args = parser.parse_args()
    try:
        author(args.destination, args.sha256, args.reviewed_notices)
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
