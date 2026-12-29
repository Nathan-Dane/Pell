import hashlib
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import plistlib
import re
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest import mock
import zipfile

import stage

BINARY = b"fixture\x00"
PACKAGES = {
    "macos": ("Pell.app/Contents/MacOS/Pell", "Pell.app/Contents/Info.plist", None),
    "windows": ("PellLocal.exe", None, "OpenWith.reg.txt"),
    "linux": ("bin/pell-local", None,
              "share/applications/io.github.nathan_dane.PellLocal.desktop"),
}


def tree(root):
    return {p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()}


class LocalPackages(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name).resolve()
        self.binary = self.base / "desktop"
        self.binary.write_bytes(BINARY)

    def stage(self, system, root, version="1.2.3"):
        return stage.stage(self.binary, root, system, "arm64", version)

    def test_inventory_archive_and_checksums(self):
        for system, (executable, bundled, beside) in PACKAGES.items():
            root = self.base / ("日本 " + system)
            outputs = self.stage(system, root)
            ready = root / "ready"
            name = f"Pell-1.2.3-{system}-arm64"
            archive = name + (".tar.gz" if system == "linux" else ".zip")
            inside = {f"{name}/{path}" for path in (executable, bundled, *stage.NOTICES) if path}
            local = {beside} if beside else set()
            self.assertEqual(tree(root), {
                "ready/" + path for path in inside | local | {archive, "SHA256SUMS"}})
            self.assertEqual(set(outputs), {
                ready / path for path in {f"{name}/{executable}", archive, "SHA256SUMS"} | local})

            if system == "linux":
                with tarfile.open(ready / archive) as source:
                    entries = source.getmembers()
                    self.assertEqual({(e.uid, e.gid, e.uname, e.gname) for e in entries},
                                     {(0, 0, "", "")})
                    modes = {e.name: e.mode for e in entries}
            else:
                with zipfile.ZipFile(ready / archive) as source:
                    modes = {e.filename: e.external_attr >> 16 & 0o777 for e in source.infolist()}
            self.assertEqual(modes, {
                path: 0o755 if path == f"{name}/{executable}" else 0o644 for path in inside})
            packed = stage.unpack(ready / archive)
            self.assertEqual(packed, {path: (ready / path).read_bytes() for path in inside})
            self.assertEqual(packed[f"{name}/{executable}"], BINARY)
            for notice in stage.NOTICES:
                self.assertEqual(packed[f"{name}/{notice}"], (stage.ROOT / notice).read_bytes())

            # The path-bound file must name the final directory.
            if beside:
                text = (ready / beside).read_bytes().decode(
                    "utf-16" if system == "windows" else "utf-8")
                self.assertIn("ready", text)
                self.assertNotIn("incomplete", text)
            self.assertEqual((ready / "SHA256SUMS").read_text().splitlines(), [
                f"{hashlib.sha256((ready / path).read_bytes()).hexdigest()}  {path}"
                for path in (archive, f"{name}/{executable}")])

    def test_refusals_leave_nothing_and_keep_earlier_output(self):
        root = self.base / "out"
        self.stage("macos", root)
        before = {path: (root / path).read_bytes() for path in tree(root)}
        with self.assertRaises(FileExistsError):
            self.stage("macos", root)
        self.assertEqual({path: (root / path).read_bytes() for path in tree(root)}, before)
        with self.assertRaises(OSError):
            stage.stage(self.base / "missing", self.base / "unused", "macos", "arm64", "1.2.3")
        self.assertFalse((self.base / "unused").exists())

    def test_failure_or_interruption_never_looks_ready(self):
        def cut_short(archive, files, executable):
            archive.write_bytes(b"partial")
            raise KeyboardInterrupt

        copy = Path.write_bytes

        def disk_full_for(suffix):
            def write(path, data):
                if path.name.endswith(suffix):
                    raise OSError("disk full")
                return copy(path, data)
            return write

        failures = {
            "copy": (Path, "write_bytes", disk_full_for("Info.plist"), OSError),
            "archive": (stage, "pack", cut_short, KeyboardInterrupt),
            "verify": (stage, "unpack", lambda archive: {}, ValueError),
            "checksums": (Path, "write_bytes", disk_full_for("SHA256SUMS"), OSError),
        }
        for step, (owner, name, replacement, error) in failures.items():
            root = self.base / step
            with self.subTest(step), mock.patch.object(owner, name, replacement):
                with self.assertRaises(error):
                    self.stage("macos", root)
            self.assertEqual([p.name for p in root.iterdir()], ["incomplete"])

    def test_target_comes_from_the_executable(self):
        elf = b"\x7fELF\x02\x01" + bytes(12)
        pe = b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0"
        for data, expected in {
            b"\xcf\xfa\xed\xfe\x0c\0\0\x01": ("macos", "arm64"),
            b"\xcf\xfa\xed\xfe\x07\0\0\x01": ("macos", "x64"),
            elf + b"\x3e\0": ("linux", "x64"),
            elf + b"\xb7\0": ("linux", "arm64"),
            pe + b"\x64\x86": ("windows", "x64"),
            pe + b"\x64\xaa": ("windows", "arm64"),
        }.items():
            self.assertEqual(stage.target(data), expected)
        for data in (b"", b"MZ", BINARY, elf + b"\x03\0", b"\xca\xfe\xba\xbe" + bytes(8)):
            with self.assertRaises(ValueError):
                stage.target(data)

    def test_version_is_the_desktop_package_version(self):
        def reply(*versions):
            packages = [{"name": "other", "version": "9.9.9"}]
            packages += [{"name": "pell-desktop", "version": v} for v in versions]
            return mock.patch.object(subprocess, "run", return_value=mock.Mock(
                stdout=json.dumps({"packages": packages}).encode()))

        with reply("4.5.6") as run:
            self.assertEqual(stage.desktop_version(), "4.5.6")
            self.assertTrue(run.call_args[1]["check"])
        for versions in ((), ("1.0.0-rc.1",)):
            with reply(*versions), self.assertRaises(ValueError):
                stage.desktop_version()

    def test_alternate_editor_for_existing_types(self):
        executable, bundled, beside = stage.macos(Path("local"), "1.2.3")
        self.assertEqual(beside, {})
        info = plistlib.loads(bundled["Pell.app/Contents/Info.plist"])
        self.assertEqual(info["CFBundleExecutable"], Path(executable).name)
        self.assertEqual(info["CFBundleIdentifier"], "io.github.nathan-dane.PellLocal")
        self.assertEqual(info["CFBundleShortVersionString"], "1.2.3")
        self.assertEqual(info["CFBundleVersion"], "1.2.3")
        self.assertEqual(info["LSMinimumSystemVersion"], "12.0")
        self.assertTrue(info.keys().isdisjoint({
            "CFBundleURLTypes", "UTExportedTypeDeclarations", "UTImportedTypeDeclarations",
        }))
        document, = info["CFBundleDocumentTypes"]
        self.assertEqual(document["LSHandlerRank"], "Alternate")
        self.assertEqual(document["CFBundleTypeRole"], "Editor")
        self.assertEqual(document["LSItemContentTypes"], [
            "public.plain-text", "public.comma-separated-values-text",
            "public.tab-separated-values-text",
        ])

    def test_only_per_user_application_and_one_quoted_document(self):
        root = PureWindowsPath(r"C:\Blå 日本\Pell & Co")
        _, _, beside = stage.windows(root, "1.2.3")
        lines = beside["OpenWith.reg.txt"].decode("utf-16").split("\r\n")
        key = r"HKEY_CURRENT_USER\Software\Classes\Applications\PellLocal.exe"
        types = lines.index(rf"[{key}\SupportedTypes]") + 1
        end = lines.index("", types)
        self.assertEqual(lines[:types] + lines[end:], [
            "Windows Registry Editor Version 5.00", "",
            f"[{key}]", '"FriendlyAppName"="Pell"', "",
            rf"[{key}\SupportedTypes]", "",
            rf"[{key}\shell\open]", '"MultiSelectModel"="Document"', "",
            rf"[{key}\shell\open\command]",
            r'@="\"C:\\Blå 日本\\Pell & Co\\PellLocal.exe\" \"%1\""', "", "",
        ])
        # Offer plain text and exactly what the adapters declare, once each.
        extensions = ["txt"]
        manifests = list(stage.ROOT.glob("formats/adapters/*/format.toml"))
        self.assertTrue(manifests)
        for manifest in manifests:
            declared, = re.findall(r'^extensions = \[("[a-z0-9]+"(?:, "[a-z0-9]+")*)\]$',
                                   manifest.read_text(encoding="utf-8"), re.MULTILINE)
            extensions += json.loads(f"[{declared}]")
        self.assertEqual(sorted(lines[types:end]), sorted(f'".{e}"=""' for e in extensions))
        with self.assertRaises(ValueError):
            stage.windows(root / "%1", "1.2.3")

    def test_desktop_escaping_and_separate_local_arguments(self):
        root = PurePosixPath('Blå 日本 %F "$`\\')
        _, _, beside = stage.linux(root, "1.2.3")
        data, = beside.values()
        self.assertEqual(data.decode().splitlines(), [
            "[Desktop Entry]", "Type=Application", "Name=Pell",
            r'Exec="Blå 日本 %%F \\"\\$\\`\\\\/bin/pell-local" %F',
            "MimeType=text/plain;text/csv;text/tab-separated-values;",
        ])
        for invalid in ("a=b", "line\nExec=other", "line\rbreak", "a\tb"):
            with self.assertRaises(ValueError):
                stage.linux(root / invalid, "1.2.3")


if __name__ == "__main__":
    unittest.main()
