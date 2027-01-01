from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest import mock
import warnings
import zipfile

import stage

NOTICES = ("LICENSE", "LICENSES/AGPL-3.0-only.txt", "LICENSES/CC-BY-SA-4.0.txt")
PACKAGES = {
    "macos": ("Pell.app/Contents/MacOS/Pell", "Pell.app/Contents/Info.plist", None),
    "windows": ("PellLocal.exe", None, "OpenWith.reg.txt"),
    "linux": ("bin/pell-local", None,
              "share/applications/io.github.nathan_dane.PellLocal.desktop"),
}
HOSTS = {"macos": "darwin", "windows": "win32", "linux": "linux"}


def mach(cpu=0x0100000C, kind=2):
    return struct.pack("<8I", 0xFEEDFACF, cpu, 0, kind, 0, 0, 0, 0)


def build_version(platform=1, minimum=12 << 16):
    return struct.pack("<8I", 0x32, 32, platform, minimum, 14 << 16, 1, 3, 0)


def preview_mach(*commands):
    table = b"".join(commands)
    return struct.pack("<8I", 0xFEEDFACF, 0x0100000C, 0, 2, len(commands),
                       len(table), 0, 0) + table


def elf(machine=62, kind=3, entry=0x1040):
    return (b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack("<HHIQ", kind, machine, 1, entry)
            + bytes(32))


def pe(machine=0x8664, flags=0x22, magic=0x20B, optional=240):
    return (b"MZ" + bytes(58) + struct.pack("<I", 64) + b"PE\0\0"
            + struct.pack("<HHIIIHH", machine, 0, 0, 0, 0, optional, flags)
            + struct.pack("<H", magic) + bytes(max(optional - 2, 0)))


def gui_pe(subsystem=2, entry=0x1000, virtual_size=1, raw_size=1, **options):
    data = bytearray(pe(**options))
    struct.pack_into("<H", data, 70, 1)  # One section
    struct.pack_into("<I", data, 88 + 16, entry)
    struct.pack_into("<H", data, 88 + 68, subsystem)
    section = struct.pack("<8sIIII12xI", b".text", virtual_size, 0x1000,
                          raw_size, len(data) + 40, 0x60000020)
    return bytes(data) + section + bytes(raw_size)


def linux_elf(flags=5, **options):
    data = bytearray(elf(**options))
    struct.pack_into("<Q", data, 32, 64)
    struct.pack_into("<HHH", data, 52, 64, 56, 1)
    segment = struct.pack("<II6Q", 1, flags, 120, 0x1040, 0, 1, 1, 1)
    return bytes(data) + segment + b"\0"


BINARIES = {"macos": mach(), "windows": pe(), "linux": elf()}
SEAL = "Pell.app/Contents/_CodeSignature/CodeResources"


def simulate_sign(app):
    binary = app / "Contents/MacOS/Pell"
    binary.write_bytes(binary.read_bytes() + b"signed")
    seal = app.parent / SEAL
    seal.parent.mkdir()
    seal.write_bytes(b"resources")
    seal.chmod(0o644)


def tree(root):
    return {p.relative_to(root).as_posix(): p.read_bytes()
            for p in root.rglob("*") if p.is_file()}


class PackageTest(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name).resolve()


class LocalPackages(PackageTest):
    def setUp(self):
        super().setUp()
        for name, effect in (("sign", simulate_sign), ("verify", None)):
            patch = mock.patch.object(stage, name, side_effect=effect)
            self.addCleanup(patch.stop)
            setattr(self, name, patch.start())

        details = mock.patch.object(stage, "seal_details")
        self.addCleanup(details.stop)
        self.details = details.start()
        self.details.return_value = [b"Identifier=io.github.nathan-dane.PellLocal",
                                     b"Signature=adhoc"]

    def stage(self, system, root):
        return stage.stage(BINARIES[system], root, system, "arm64", "1.2.3")

    def run_main(self, system, binary, root, version="1.2.3", during_lookup=None, public=False,
                 extra=()):
        def metadata(command, **options):
            self.assertIn("--locked", command)
            self.assertTrue(options["check"])
            if during_lookup:
                during_lookup()
            return mock.Mock(stdout=json.dumps({"packages": [
                {"name": "other", "version": "9.9.9"},
                {"name": "pell-desktop", "version": version}]}).encode())

        with mock.patch.object(subprocess, "run", metadata), \
                mock.patch.object(sys, "platform", HOSTS[system]), \
                redirect_stdout(io.StringIO()) as output, redirect_stderr(io.StringIO()):
            flags = ["--public"] if public else []
            stage.main([*flags, *extra, str(binary), str(root)])
        return output.getvalue().splitlines()

    def test_command_line_packages_every_system(self):
        arches = {"macos": "arm64", "windows": "x64", "linux": "x64"}
        for version in ("1.2.3", "4.5.6"):
            for system, (executable, bundled, beside) in PACKAGES.items():
                binary = self.base / "desktop"
                binary.write_bytes(BINARIES[system])
                root = self.base / f"日本 {system} {version}"
                printed = self.run_main(system, binary, root, version)
                ready = root / "ready"
                name = f"Pell-{version}-{system}-{arches[system]}"
                archive = name + (".tar.gz" if system == "linux" else ".zip")
                inside = {f"{name}/{path}" for path in (executable, bundled, *NOTICES) if path}
                local = {beside} if beside else set()
                expected = BINARIES[system]
                if system == "macos":
                    inside.add(f"{name}/{SEAL}")
                    local.add("BUILD-SHA256")
                    expected += b"signed"
                files = tree(ready)
                self.assertEqual([p.name for p in root.iterdir()], ["ready"])
                self.assertEqual(files.keys(), inside | local | {archive, "SHA256SUMS"})
                main = f"{name}/{executable}"
                self.assertEqual(set(printed), {
                    str(ready / path) for path in {main, archive, "SHA256SUMS"} | local})
                self.assertEqual(files[main], expected)
                self.assertEqual(binary.read_bytes(), BINARIES[system])
                for notice in NOTICES:
                    self.assertEqual(files[f"{name}/{notice}"],
                                     (stage.ROOT / notice).read_bytes())

                entries = stage.unpack(ready / archive, files[archive])
                self.assertEqual(sorted(entries), sorted(
                    (path, 0o755 if path == main else 0o644, files[path]) for path in inside))
                if system == "linux":
                    with tarfile.open(ready / archive) as source:
                        self.assertEqual({(e.uid, e.gid, e.uname, e.gname) for e in source},
                                         {(0, 0, "", "")})
                self.assertEqual(files["SHA256SUMS"].decode().splitlines(), [
                    f"{hashlib.sha256(files[path]).hexdigest()}  {path}"
                    for path in (archive, main)])

                path = str(ready / main)
                if system == "macos":
                    self.assertEqual(files[f"{name}/{SEAL}"], b"resources")
                    self.assertEqual(files["BUILD-SHA256"].decode(),
                                     hashlib.sha256(binary.read_bytes()).hexdigest() + "\n")
                    info = plistlib.loads(files[f"{name}/{bundled}"])
                    self.assertEqual(info["CFBundleShortVersionString"], version)
                    self.assertEqual(info["CFBundleVersion"], version)
                elif system == "windows":
                    command = path.replace("\\", "\\\\")
                    self.assertIn(rf'@="\"{command}\" \"%1\""',
                                  files[beside].decode("utf-16").split("\r\n"))
                else:
                    command = path.replace("\\", "\\" * 4)
                    self.assertIn(f'Exec="{command}" %F', files[beside].decode().splitlines())

    def test_public_preview(self):
        binary = self.base / "input"
        data = preview_mach(struct.pack("<II", 0x1B, 24) + bytes(16), build_version())
        binary.write_bytes(data)
        root = self.base / "preview"
        self.details.return_value = [b"Identifier=io.github.nathan-dane.Pell", b"Signature=adhoc"]

        def check_notices(app):
            for path in NOTICES:
                expected = (stage.ROOT / path).read_bytes()
                self.assertEqual((app.parent / path).read_bytes(), expected)
                self.assertEqual((app / "Contents/Resources" / path).read_bytes(), expected)

        def sign_with_notices(app):
            check_notices(app)
            simulate_sign(app)

        self.sign.side_effect = sign_with_notices
        self.verify.side_effect = check_notices
        outputs = self.run_main("macos", binary, root, public=True)
        ready = root / "ready"
        name = "Pell-Preview-1.2.3-macos-arm64"
        archive = name + ".zip"
        checksum = archive + ".sha256"
        files = tree(ready)
        self.assertIn(str(ready / checksum), outputs)
        digest = hashlib.sha256(files[archive]).hexdigest()
        self.assertEqual(files[checksum], f"{digest}  {archive}\n".encode())
        self.assertTrue(files["SHA256SUMS"].startswith(files[checksum]))
        self.assertEqual(files["BUILD-SHA256"].decode().strip(), hashlib.sha256(data).hexdigest())
        with zipfile.ZipFile(ready / archive) as source:
            main, info, _ = PACKAGES["macos"]
            resources = [f"Pell.app/Contents/Resources/{path}" for path in NOTICES]
            expected = (main, info, SEAL, *NOTICES, *resources)
            self.assertCountEqual(source.namelist(), [f"{name}/{path}" for path in expected])
            for path, resource in zip(NOTICES, resources):
                for entry in (path, resource):
                    self.assertEqual(source.read(f"{name}/{entry}"), (stage.ROOT / path).read_bytes())
            self.assertEqual(plistlib.loads(source.read(f"{name}/{info}"))["CFBundleIdentifier"],
                             "io.github.nathan-dane.Pell")
        self.sign.assert_called_once()
        staged, extracted = [call.args[0] for call in self.verify.call_args_list]
        self.assertNotEqual(staged, extracted)
        self.details.assert_called_once_with(extracted)
        if sys.platform == "darwin" or shutil.which("shasum"):
            download = self.base / "download"
            download.mkdir()
            for path in (archive, checksum):
                shutil.copyfile(ready / path, download / path)
            subprocess.run(["shasum", "-a", "256", "-c", checksum], cwd=download,
                           stdout=subprocess.PIPE, check=True)

    def test_reviewed_notices_use_fixed_paths_and_original_bytes(self):
        data = preview_mach(build_version())
        binary = self.base / "input"
        binary.write_bytes(data)
        source = self.base / "private-name"
        content = "Synthetic ©\r\n  Terms  ".encode()
        source.write_bytes(content)
        filename = "THIRD-PARTY-NOTICES.txt"
        self.details.return_value = [b"Identifier=io.github.nathan-dane.Pell", b"Signature=adhoc"]

        def check(app):
            self.assertEqual((app.parent / filename).read_bytes(), content)
            self.assertEqual((app / "Contents/Resources" / filename).read_bytes(), content)

        def sign(app):
            check(app)
            source.write_bytes(b"later replacement")
            simulate_sign(app)

        self.sign.side_effect = sign
        self.verify.side_effect = check
        root = self.base / "preview"
        args = ("--reviewed-notices", str(source), hashlib.sha256(content).hexdigest(),
                hashlib.sha256(data).hexdigest())
        self.run_main("macos", binary, root, public=True, extra=args)
        self.sign.assert_called_once()
        self.assertEqual(self.verify.call_count, 2)
        with zipfile.ZipFile(next((root / "ready").glob("*.zip"))) as archive:
            name = "Pell-Preview-1.2.3-macos-arm64"
            self.assertEqual(archive.read(f"{name}/{filename}"), content)
            self.assertEqual(archive.read(f"{name}/Pell.app/Contents/Resources/{filename}"), content)
            self.assertNotIn(source.name, str(archive.namelist()))

    def test_reviewed_notices_refuse_stale_or_invalid_input_before_writes(self):
        binary = self.base / "input"
        source = self.base / "review"
        root = self.base / "preview"
        content = b"Synthetic notice"
        data = preview_mach(build_version())
        binary.write_bytes(data)
        source.write_bytes(content)
        build = hashlib.sha256(data).hexdigest()
        notice = hashlib.sha256(content).hexdigest()
        option = "--reviewed-notices"
        for args in [(option, str(source), notice), (option, str(source), notice, "0" * 64),
                     (option, str(source), "0" * 64, build), (option, str(self.base), notice, build)]:
            with self.subTest(args=args), self.assertRaises(SystemExit):
                self.run_main("macos", binary, root, public=True, extra=args)
            self.assertFalse(root.exists())
        for system, sample, public in (("macos", data, False), ("windows", gui_pe(), True),
                                       ("linux", linux_elf(), True)):
            binary.write_bytes(sample)
            args = (option, str(source), notice, hashlib.sha256(sample).hexdigest())
            with self.subTest(system=system), self.assertRaises(SystemExit):
                self.run_main(system, binary, root, public=public, extra=args)
            self.assertFalse(root.exists())
        with mock.patch.object(stage, "MAX_REVIEWED_NOTICES", len(content) - 1):
            with self.assertRaisesRegex(ValueError, "exceed"):
                stage.stage(data, root, "macos", "arm64", "1.2.3", public=True,
                            reviewed_notices=(source, notice, build))
            self.assertFalse(root.exists())
        for text in (b"", b" \t", b"\xff", b"terms\0"):
            source.write_bytes(text)
            inputs = (source, hashlib.sha256(text).hexdigest(), build)
            with self.subTest(text=text), self.assertRaises(ValueError):
                stage.stage(data, root, "macos", "arm64", "1.2.3", public=True,
                            reviewed_notices=inputs)
            self.assertFalse(root.exists())
        self.sign.assert_not_called()

    def test_reviewed_notices_reject_tampering(self):
        source = self.base / "review"
        source.write_bytes(b"Synthetic notice")
        data = preview_mach(build_version())
        inputs = (source, hashlib.sha256(source.read_bytes()).hexdigest(),
                  hashlib.sha256(data).hexdigest())
        for index, location in enumerate(("Contents/Resources", ".."), 1):
            root = self.base / str(index)
            self.verify.reset_mock()

            def tamper(app):
                if self.verify.call_count == index:
                    (app / location / "THIRD-PARTY-NOTICES.txt").write_bytes(b"changed")

            self.verify.side_effect = tamper
            with self.assertRaisesRegex(ValueError, "wrong package contents"):
                stage.stage(data, root, "macos", "arm64", "1.2.3", public=True,
                            reviewed_notices=inputs)
            self.assertFalse((root / "ready").exists())

    def test_public_preview_refuses_modified_notices(self):
        for location in ("root", "app"):
            for phase in ("staged", "extracted"):
                root = self.base / f"{location}-{phase}"
                self.verify.reset_mock()

                def tamper(app):
                    if self.verify.call_count == (1 if phase == "staged" else 2):
                        folder = app.parent if location == "root" else app / "Contents/Resources"
                        (folder / "LICENSES/AGPL-3.0-only.txt").write_bytes(b"changed")

                with self.subTest(location=location, phase=phase):
                    self.verify.side_effect = tamper
                    with self.assertRaisesRegex(ValueError, "wrong package contents"):
                        stage.stage(preview_mach(build_version()), root, "macos", "arm64",
                                    "1.2.3", public=True)
                    self.assertFalse((root / "ready").exists())

    def test_preview_refuses_incompatible_deployment_before_signing(self):
        valid = build_version()
        legacy = struct.pack("<4I", 0x24, 16, 11 << 16, 12 << 16)
        cases = [
            mach(), preview_mach(build_version(platform=2)),
            preview_mach(build_version(minimum=0)), preview_mach(build_version(minimum=10 << 16)),
            preview_mach(build_version(minimum=(12 << 16) + 1)),
            preview_mach(valid, valid), preview_mach(legacy, valid),
            preview_mach(valid)[:-1], preview_mach(valid + bytes(8)),
            preview_mach(valid, struct.pack("<II", 1, 0)),
            preview_mach(valid, struct.pack("<II", 1, 16)),
            preview_mach(valid, struct.pack("<II", 1, 9) + b"x"),
            preview_mach(struct.pack("<II", 0x32, 8)),
            preview_mach(valid[:20] + bytes(12)),  # Wrong tool count.
        ]
        binary = self.base / "input"
        for index, data in enumerate(cases):
            with self.subTest(index=index):
                binary.write_bytes(data)
                root = self.base / f"bad-preview-{index}"
                with self.assertRaises(SystemExit):
                    self.run_main("macos", binary, root, public=True)
                self.assertFalse(root.exists())
                self.assertEqual(binary.read_bytes(), data)
        self.sign.assert_not_called()

    def test_public_installer_inputs_only(self):
        binary = self.base / "input"
        for system, data, path, docs in (
            ("windows", gui_pe(), "Pell.exe", ""),
            ("linux", linux_elf(), "usr/bin/pell", "usr/share/doc/pell/"),
        ):
            root = self.base / f"日本 %= {system}"
            binary.write_bytes(data)
            outputs = self.run_main(system, binary, root, public=True,
                                    during_lookup=lambda: binary.write_bytes(b"replacement"))
            ready = root / "ready"
            name = f"Pell-InstallerInput-1.2.3-{system}-x64"
            main = f"{name}/{path}"
            digest = hashlib.sha256(data).hexdigest()
            expected = {main: data, "SHA256SUMS": f"{digest}  {main}\n".encode()}
            for notice in NOTICES:
                expected[f"{name}/{docs}{notice}"] = (stage.ROOT / notice).read_bytes()
            self.assertEqual(tree(ready), expected)
            self.assertEqual(outputs, [str(ready / main), str(ready / "SHA256SUMS")])
            if os.name != "nt":
                for file in expected:
                    self.assertEqual((ready / file).stat().st_mode & 0o7777,
                                     0o755 if file == main else 0o644)
            binary.write_bytes(data)
            with self.assertRaises(SystemExit):
                self.run_main(system, binary, root, public=True)
            self.assertEqual(tree(ready), expected)
        self.sign.assert_not_called()
        self.verify.assert_not_called()

    def test_public_installer_input_must_be_complete_before_promotion(self):
        write = stage.write_files
        binary = self.base / "input"
        for system, data, filename in (("windows", gui_pe(), "Pell.exe"),
                                       ("linux", linux_elf(), "usr/bin/pell")):
            binary.write_bytes(data)
            faults = [filename, "LICENSE", "SHA256SUMS", "extra", "missing", "interrupted"]
            if os.name != "nt":
                faults.append("permissions")
            for fault in faults:
                def tamper(work, entries):
                    write(work, entries)
                    if fault == "extra":
                        (work / "extra").mkdir()
                    elif fault == "missing":
                        (work / "SHA256SUMS").unlink()
                    elif fault == "interrupted":
                        raise OSError("write failed")
                    elif fault == "permissions":
                        next(work.rglob(filename)).chmod(0o644)
                    else:
                        next(work.rglob(fault)).write_bytes(b"changed")

                root = self.base / f"{system}-{Path(fault).name}"
                with self.subTest(system=system, fault=fault), mock.patch.object(
                        stage, "write_files", tamper):
                    with self.assertRaises(SystemExit):
                        self.run_main(system, binary, root, public=True)
                    self.assertEqual(list(root.iterdir()), [root / "incomplete"])

    def test_public_pe_entry_requires_both_file_and_virtual_bytes(self):
        for virtual, raw in ((2, 3), (3, 2)):
            with self.subTest(virtual=virtual, raw=raw):
                data = gui_pe(entry=0x1001, virtual_size=virtual, raw_size=raw)
                self.assertEqual(stage.target(data, installer=True), ("windows", "x64"))

        binary = self.base / "input"
        for virtual, raw in ((1, 2), (2, 1), (0, 1)):
            with self.subTest(virtual=virtual, raw=raw):
                entry = 0x1000 + min(virtual, raw)
                data = gui_pe(entry=entry, virtual_size=virtual, raw_size=raw)
                self.assertEqual(stage.target(data), ("windows", "x64"))
                binary.write_bytes(data)
                root = self.base / "invalid-entry"
                with self.assertRaises(SystemExit):
                    self.run_main("windows", binary, root, public=True)
                self.assertFalse(root.exists())
                self.assertEqual(binary.read_bytes(), data)

    def test_public_rejects_other_targets_before_staging(self):
        binary = self.base / "input"
        cases = {
            "macos": [mach(0x01000007)],
            "linux": [elf(), gui_pe(), linux_elf(machine=183), linux_elf(flags=4),
                      linux_elf(entry=0x1041), linux_elf()[:-1], linux_elf()[:100]],
            "windows": [pe(), linux_elf(), gui_pe(machine=0xAA64), gui_pe(subsystem=3),
                        gui_pe(flags=0x2022), gui_pe(entry=0), gui_pe(entry=0x1001),
                        gui_pe()[:-1], gui_pe()[:350]],
        }
        for system, samples in cases.items():
            for index, data in enumerate(samples):
                binary.write_bytes(data)
                root = self.base / system
                with self.subTest(system=system, index=index), self.assertRaises(SystemExit):
                    self.run_main(system, binary, root, public=True)
                self.assertFalse(root.exists())
        self.sign.assert_not_called()

    def test_extracted_identity_must_match_mode_and_ad_hoc_seal(self):
        layout = stage.macos
        local = "io.github.nathan-dane.PellLocal"
        preview = "io.github.nathan-dane.Pell"
        for public, expected, other in ((True, preview, local), (False, local, preview)):
            for fault in ("bundle", "seal", "signature"):
                root = self.base / f"{public}-{fault}"
                bundle = other if fault == "bundle" else expected
                seal = other if fault == "seal" else expected
                self.details.return_value = [f"Identifier={seal}".encode()]
                if fault != "signature":
                    self.details.return_value.append(b"Signature=adhoc")
                error = "bundle identifier" if fault == "bundle" else "ad hoc seal"
                with self.subTest(public=public, fault=fault), mock.patch.object(
                        stage, "macos", return_value=layout(root, "1.2.3", bundle)):
                    with self.assertRaisesRegex(ValueError, error):
                        stage.stage(preview_mach(build_version(minimum=11 << 16)), root,
                                    "macos", "arm64", "1.2.3", public=public)
                    self.assertFalse((root / "ready").exists())

    def test_every_layout_refuses_reuse_and_keeps_earlier_output(self):
        for system in PACKAGES:
            root = self.base / system
            self.stage(system, root)
            before = tree(root)
            with self.assertRaises(FileExistsError):
                self.stage(system, root)
            self.assertEqual(tree(root), before)

    def test_bad_input_creates_nothing(self):
        binary = self.base / "desktop"
        binary.write_bytes(BINARIES["macos"])
        text = self.base / "text"
        text.write_bytes(b"fixture\x00")
        cases = [(self.base / "missing", "macos", "1.2.3"), (self.base, "macos", "1.2.3"),
                 (text, "macos", "1.2.3"), (binary, "linux", "1.2.3"),
                 (binary, "macos", "1.0.0-rc.1")]
        for path, system, version in cases:
            with self.assertRaises(SystemExit):
                self.run_main(system, path, self.base / "unused", version)
            self.assertFalse((self.base / "unused").exists())

    def test_package_holds_the_bytes_that_were_identified(self):
        binary = self.base / "desktop"
        binary.write_bytes(BINARIES["macos"])
        root = self.base / "out"
        self.run_main("macos", binary, root,
                      during_lookup=lambda: binary.write_bytes(b"replacement"))
        files = tree(root / "ready")
        self.assertEqual(files["Pell-1.2.3-macos-arm64/Pell.app/Contents/MacOS/Pell"],
                         BINARIES["macos"] + b"signed")
        self.assertEqual(files["BUILD-SHA256"].decode().strip(),
                         hashlib.sha256(BINARIES["macos"]).hexdigest())

    def test_signing_and_both_verifications_are_required(self):
        failure = subprocess.CalledProcessError(1, "codesign")
        for step, sign, verify, error in (
            ("sign", failure, [], subprocess.CalledProcessError),
            ("missing seal", lambda app: None, [None], ValueError),
            ("staged", simulate_sign, [failure], subprocess.CalledProcessError),
            ("extracted", simulate_sign, [None, failure], subprocess.CalledProcessError),
        ):
            with self.subTest(step):
                self.sign.side_effect = sign
                self.verify.side_effect = verify
                self.verify.reset_mock()
                root = self.base / step
                with self.assertRaises(error):
                    self.stage("macos", root)
                self.assertEqual(self.verify.call_count, len(verify))
                self.assertEqual(list(root.iterdir()), [root / "incomplete"])

    def test_copy_must_match_before_signing(self):
        write = stage.write_files

        def corrupt(root, entries):
            write(root, entries)
            next(root.rglob("Pell")).write_bytes(b"replacement")

        with mock.patch.object(stage, "write_files", corrupt), self.assertRaises(ValueError):
            self.stage("macos", self.base / "out")
        self.sign.assert_not_called()
        self.assertFalse((self.base / "out/ready").exists())

    def test_recheck_staged_and_extracted_bytes_before_promotion(self):
        for copy in ("staged", "extracted"):
            root = self.base / copy
            verified = []

            def tamper(app):
                verified.append(app)
                if len(verified) == 2:
                    target = verified[0] if copy == "staged" else app
                    (target / "Contents/MacOS/Pell").write_bytes(b"changed")

            with self.subTest(copy):
                self.verify.side_effect = tamper
                with self.assertRaisesRegex(ValueError, "wrong package contents"):
                    self.stage("macos", root)
                self.assertEqual(len(verified), 2)
                self.assertFalse((root / "ready").exists())

    def test_only_expected_signed_files_can_change(self):
        def changed_info(app):
            simulate_sign(app)
            (app / "Contents/Info.plist").write_bytes(b"changed")

        def extra(app):
            simulate_sign(app)
            (app / "extra").mkdir()

        def wrong_mode(app):
            simulate_sign(app)
            (app.parent / SEAL).chmod(0o1644)

        cases = [changed_info, extra]
        if os.name != "nt":
            cases.append(wrong_mode)
        for change in cases:
            with self.subTest(change.__name__):
                self.sign.side_effect = change
                root = self.base / change.__name__
                with self.assertRaises(ValueError):
                    self.stage("macos", root)
                self.assertFalse((root / "ready").exists())

    def test_failure_or_interruption_never_looks_ready(self):
        copy = Path.write_bytes
        pack = stage.pack

        def disk_full_for(suffix):
            def write(path, data):
                if path.name.endswith(suffix):
                    raise OSError("disk full")
                return copy(path, data)
            return write

        def interrupted(archive, files, executable):
            archive.write_bytes(b"partial")
            raise KeyboardInterrupt

        def cut_short(archive, files, executable):
            pack(archive, files, executable)
            archive.write_bytes(archive.read_bytes()[:-8])

        def wrong_mode(archive, files, executable):
            pack(archive, files, None)

        def member_missing(archive, files, executable):
            pack(archive, dict(list(files.items())[:-1]), executable)

        def member_repeated(archive, files, executable):
            pack(archive, files, executable)
            with warnings.catch_warnings(), zipfile.ZipFile(archive, "a") as output:
                warnings.simplefilter("ignore")
                output.writestr(executable, files[executable])

        for step, system, owner, name, replacement, error in (
            ("copy", "macos", Path, "write_bytes", disk_full_for("Info.plist"), OSError),
            ("build digest", "macos", Path, "write_bytes", disk_full_for("BUILD-SHA256"), OSError),
            ("checksums", "macos", Path, "write_bytes", disk_full_for("SHA256SUMS"), OSError),
            ("interrupted", "macos", stage, "pack", interrupted, KeyboardInterrupt),
            ("cut zip", "macos", stage, "pack", cut_short, ValueError),
            ("cut gzip", "linux", stage, "pack", cut_short, ValueError),
            ("mode", "linux", stage, "pack", wrong_mode, ValueError),
            ("missing", "windows", stage, "pack", member_missing, ValueError),
            ("repeated", "macos", stage, "pack", member_repeated, ValueError),
        ):
            root = self.base / step
            with self.subTest(step):
                with mock.patch.object(owner, name, replacement), self.assertRaises(error):
                    self.stage(system, root)
                self.assertEqual([p.name for p in root.iterdir()], ["incomplete"])

    def test_target_comes_from_a_complete_executable_header(self):
        for data, expected in (
            (mach(), ("macos", "arm64")), (mach(0x01000007), ("macos", "x64")),
            (elf(), ("linux", "x64")), (elf(183, 2), ("linux", "arm64")),
            (pe(), ("windows", "x64")), (pe(0xAA64), ("windows", "arm64")),
        ):
            self.assertEqual(stage.target(data), expected)
            for end in range(len(data)):
                with self.assertRaises(ValueError):
                    stage.target(data[:end])
        for name, data in {
            "object": mach(kind=1), "library": mach(kind=6), "other cpu": mach(7),
            "relocatable": elf(kind=1), "shared object": elf(entry=0), "32-bit machine": elf(3),
            "dll": pe(flags=0x2022), "not runnable": pe(flags=0x20), "pe32": pe(magic=0x10B),
            "short optional header": pe(optional=111),
            "universal": b"\xca\xfe\xba\xbe" + bytes(60),
            "far header": b"MZ" + bytes(58) + b"\xff" * 4 + bytes(64),
        }.items():
            with self.subTest(name), self.assertRaises(ValueError):
                stage.target(data)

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
        self.assertEqual(len(extensions), len(set(extensions)))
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


@unittest.skipUnless(sys.platform == "darwin", "requires macOS codesign and clang")
class NativeSeal(PackageTest):
    def test_sign_and_reject_tampering(self):
        binary = self.base / "fixture"
        subprocess.run(["/usr/bin/clang", "-x", "c", "-", "-o", binary],
                       input=b"int main(void) { return 0; }", check=True)
        original = binary.read_bytes()
        root = self.base / "local"
        with mock.patch.object(stage, "desktop_version", return_value="1.2.3"), \
                mock.patch.object(stage, "verify", wraps=stage.verify) as verify, \
                redirect_stdout(io.StringIO()):
            stage.main([str(binary), str(root)])
        self.assertEqual(binary.read_bytes(), original)
        staged, extracted = [call.args[0] for call in verify.call_args_list]
        self.assertIn(root / "incomplete", staged.parents)
        self.assertNotIn(root / "incomplete", extracted.parents)
        self.assertEqual(staged.name, extracted.name)
        ready = root / "ready"
        app = next(ready.glob("*/Pell.app"))
        stage.verify(app)
        signed = (app / "Contents/MacOS/Pell").read_bytes()
        self.assertNotEqual(signed, original)
        self.assertEqual((ready / "BUILD-SHA256").read_text().strip(),
                         hashlib.sha256(original).hexdigest())
        self.assertIn(hashlib.sha256(signed).hexdigest(), (ready / "SHA256SUMS").read_text())
        info = app / "Contents/Info.plist"
        info.write_bytes(info.read_bytes() + b"\n")
        with self.assertRaises(subprocess.CalledProcessError):
            stage.verify(app)

    def test_invalid_mach_header_cannot_be_packaged(self):
        root = self.base / "invalid"
        with self.assertRaises((subprocess.CalledProcessError, ValueError)):
            stage.stage(mach(), root, "macos", "arm64", "1.2.3")
        self.assertFalse((root / "ready").exists())


if __name__ == "__main__":
    unittest.main()
