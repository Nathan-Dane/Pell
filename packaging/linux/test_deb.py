"""Inert DEB fixtures. No Cargo, package tools or executable launches."""

import hashlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

import deb
import stage
from test_stage import linux_elf


def members(data):
    stream = io.BytesIO(data)
    if stream.read(8) != b"!<arch>\n":
        raise ValueError("invalid ar magic")
    while header := stream.read(60):
        if header[58:] != b"`\n":
            raise ValueError("invalid ar header")
        size = int(header[48:58])
        content = stream.read(size)
        if len(content) != size or (size % 2 and stream.read(1) != b"\n"):
            raise ValueError("invalid ar member")
        yield header[:16].rstrip(), content


@unittest.skipUnless(os.name == "posix", "requires POSIX modes and links")
class DebTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.dest = self.root / "output"
        self.data = linux_elf()
        self.digest = hashlib.sha256(self.data).hexdigest()
        with mock.patch.object(sys, "platform", "linux"):
            self.binary, self.sums = stage.stage(
                self.data, self.root / "input", "linux", "x64", "1.2.3", public=True)
        self.ready = self.sums.parent
        self.docs = self.binary.parents[1] / "share/doc/pell"
        version = mock.patch.object(stage, "desktop_version", return_value="1.2.3")
        self.version = version.start()
        self.addCleanup(version.stop)
        run = mock.patch.object(subprocess, "run", side_effect=self.analyze)
        self.run = run.start()
        self.addCleanup(run.stop)

    def analyze(self, command, *, cwd, stdout, check):
        self.assertEqual(command, ["/usr/bin/dpkg-shlibdeps", "-O", "-eusr/bin/pell"])
        self.assertEqual((cwd / "usr/bin/pell").read_bytes(), self.data)
        self.assertEqual(stdout, subprocess.PIPE)
        self.assertTrue(check)
        return mock.Mock(stdout=b"shlibs:Depends=libc6 (>= 2.34), libfoo1t64\n")

    def build(self, maintainer="Test Owner <test@example.org>", *, reviewed_notices=None):
        return deb.author(self.ready, self.dest, self.digest, maintainer,
                          reviewed_notices=reviewed_notices)

    def unpack(self, data, expected):
        dirs = {parent.as_posix() for path in expected for parent in Path(path).parents}
        files = {}
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            for entry in tar:
                self.assertEqual((entry.uid, entry.gid), (0, 0))
                name = entry.name.removeprefix("./")
                if entry.isdir():
                    self.assertEqual(entry.mode, 0o755)
                    dirs.remove(name)
                else:
                    self.assertTrue(entry.isfile())
                    self.assertNotIn(name, files)
                    self.assertEqual(entry.mode, 0o755 if name == "usr/bin/pell" else 0o644)
                    files[name] = tar.extractfile(entry).read()
        self.assertFalse(dirs)
        self.assertEqual(files, expected)

    def test_exact_package_ownership_without_hooks_or_defaults(self):
        result = self.build()
        self.run.assert_called_once()
        self.assertEqual(result, self.dest / "ready/pell_1.2.3_amd64.deb")
        checksum = result.with_suffix(".deb.sha256")
        self.assertEqual(set(result.parent.iterdir()), {result, checksum})
        for path in (result, checksum):
            self.assertEqual(path.stat().st_mode & 0o7777, 0o644)
        data = result.read_bytes()
        self.assertEqual(checksum.read_bytes(),
                         f"{hashlib.sha256(data).hexdigest()}  {result.name}\n".encode())
        version, control, payload = members(data)
        self.assertEqual(version, (b"debian-binary", b"2.0\n"))
        self.assertEqual(control[0], b"control.tar.gz")
        self.assertEqual(payload[0], b"data.tar.gz")
        self.unpack(control[1], {"control": (
            b"Package: pell\nVersion: 1.2.3\nArchitecture: amd64\n"
            b"Maintainer: Test Owner <test@example.org>\nSection: editors\nPriority: optional\n"
            b"Depends: libc6 (>= 2.34), libfoo1t64\nDescription: Pell text and table editor\n")})
        files = {
            "usr/bin/pell": self.data,
            "usr/share/applications/io.github.nathan_dane.Pell.desktop": (
                b"[Desktop Entry]\nType=Application\nName=Pell\nExec=/usr/bin/pell %F\n"
                b"MimeType=text/plain;text/csv;text/tab-separated-values;\n"),
        }
        for notice in ("LICENSE", "LICENSES/AGPL-3.0-only.txt", "LICENSES/CC-BY-SA-4.0.txt"):
            files["usr/share/doc/pell/" + notice] = (stage.ROOT / notice).read_bytes()
        self.unpack(payload[1], files)
        with self.assertRaises(FileExistsError):
            self.build()
        self.assertEqual(result.read_bytes(), data)

    def test_reviewed_notices_have_fixed_path_and_exact_bytes(self):
        source = self.root / "private input"
        text = "Synthetic ©\r\n  Terms  ".encode()
        source.write_bytes(text)
        result = self.build(reviewed_notices=(source, hashlib.sha256(text).hexdigest()))
        data = result.read_bytes()
        self.assertEqual(result.with_suffix(".deb.sha256").read_bytes(),
                         f"{hashlib.sha256(data).hexdigest()}  {result.name}\n".encode())
        _, _, payload = members(data)
        expected = {"usr/bin/pell": self.data, deb.DESKTOP: deb.ENTRY,
                    "usr/share/doc/pell/THIRD-PARTY-NOTICES.txt": text}
        for path in stage.NOTICES:
            expected["usr/share/doc/pell/" + path] = (stage.ROOT / path).read_bytes()
        self.unpack(payload[1], expected)
        self.assertFalse((self.docs / "THIRD-PARTY-NOTICES.txt").exists())

    def test_stale_notice_or_build_pin_stops_before_analysis(self):
        source = self.root / "notice"
        source.write_bytes(b"Synthetic")
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.build(reviewed_notices=(source, "0" * 64))
        self.binary.write_bytes(self.data + b"changed")
        updated = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        self.sums.write_bytes(updated.encode() + self.sums.read_bytes()[64:])
        with self.assertRaises(ValueError):
            self.build(reviewed_notices=(source, digest))
        self.run.assert_not_called()
        self.assertFalse(self.dest.exists())

    def test_notice_changed_during_analysis_never_promotes(self):
        source = self.root / "notice"
        source.write_bytes(b"Synthetic")
        digest = hashlib.sha256(source.read_bytes()).hexdigest()

        def change(*args, **kwargs):
            source.write_bytes(b"changed")
            return self.analyze(*args, **kwargs)

        self.run.side_effect = change
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.build(reviewed_notices=(source, digest))
        self.run.assert_called_once()
        self.assertFalse((self.dest / "ready").exists())

    def test_reject_stale_version_digest_and_rewritten_manifest(self):
        self.version.return_value = "1.2.4"
        with self.assertRaises(ValueError):
            self.build()
        self.version.return_value = "1.2.3"
        self.binary.write_bytes(self.data + b"changed")
        with self.assertRaises(ValueError):
            self.build()
        new = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        self.sums.write_bytes(self.sums.read_bytes().replace(self.digest.encode(), new.encode()))
        with self.assertRaises(ValueError):
            self.build()
        self.assertFalse(self.dest.exists())
        self.run.assert_not_called()

    def test_reject_wrong_architecture_even_with_matching_hash(self):
        self.binary.write_bytes(linux_elf(machine=183))
        self.digest = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        self.sums.write_bytes(self.digest.encode() + self.sums.read_bytes()[64:])
        with self.assertRaises(ValueError):
            self.build()
        self.run.assert_not_called()

    def test_reject_modified_tree_before_analysis(self):
        self.binary.chmod(0o644)
        with self.assertRaises(ValueError):
            self.build()
        self.binary.chmod(0o755)
        extra = self.ready / "extra"
        extra.mkdir()
        with self.assertRaises(ValueError):
            self.build()
        extra.rmdir()
        os.link(self.binary, self.root / "alias")
        with self.assertRaises(ValueError):
            self.build()
        (self.root / "alias").unlink()
        notice = self.docs / "LICENSE"
        notice.write_bytes(b"edited")
        with self.assertRaises(ValueError):
            self.build()
        notice.unlink()
        with self.assertRaises(ValueError):
            self.build()
        notice.symlink_to(stage.ROOT / "LICENSE")
        with self.assertRaises(ValueError):
            self.build()
        self.run.assert_not_called()

    def test_no_control_injection_or_input_overlap(self):
        with self.assertRaises(ValueError):
            self.build("Owner <test@example.org>\nProvides: other")
        self.dest = self.ready / "output"
        with self.assertRaises(ValueError):
            self.build()
        self.assertFalse(self.dest.exists())
        self.run.assert_not_called()

    def test_analysis_failure_never_promotes(self):
        for index, output in enumerate((b"", b"shlibs:Depends=\n", b"shlibs:Depends=???\n",
                                        b"shlibs:Depends=libc6\nConflicts: other\n")):
            self.dest = self.root / str(index)
            self.run.side_effect = None
            self.run.return_value = mock.Mock(stdout=output)
            with self.assertRaises(ValueError):
                self.build()
            self.assertFalse((self.dest / "ready").exists())
        self.dest = self.root / "failed"
        self.run.side_effect = subprocess.CalledProcessError(1, "dpkg-shlibdeps")
        with self.assertRaises(subprocess.CalledProcessError):
            self.build()
        self.assertFalse((self.dest / "ready").exists())

    def test_input_changed_during_analysis(self):
        def change(*args, **kwargs):
            self.binary.write_bytes(b"changed")
            return self.analyze(*args, **kwargs)

        self.run.side_effect = change
        with self.assertRaises(ValueError):
            self.build()
        self.assertFalse((self.dest / "ready").exists())

    def test_dependency_copy_changed_during_analysis(self):
        def change(*args, **kwargs):
            result = self.analyze(*args, **kwargs)
            (kwargs["cwd"] / "usr/bin/pell").write_bytes(b"changed")
            return result

        self.run.side_effect = change
        with self.assertRaises(ValueError):
            self.build()
        self.assertFalse((self.dest / "ready").exists())

    def test_corrupt_output_never_promotes(self):
        write = stage.write_files

        def corrupt(root, entries):
            write(root, entries)
            if root.name == "incomplete":
                next(root.glob("*.deb")).write_bytes(b"short")

        with mock.patch.object(stage, "write_files", corrupt), self.assertRaises(ValueError):
            self.build()
        self.assertFalse((self.dest / "ready").exists())


if __name__ == "__main__":
    unittest.main()
