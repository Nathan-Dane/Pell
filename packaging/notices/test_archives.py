from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import archives


ROOT = "sample-1.0.0"
MANIFEST = b'[package]\nname = "sample"\nversion = "1.0.0"\nlicense = "MIT"\n'


def crate(entries):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w:gz", format=tarfile.GNU_FORMAT) as tar:
        for path, data in entries:
            member = tarfile.TarInfo(path)
            if data is None:
                member.type = tarfile.SYMTYPE
                member.linkname = "Cargo.toml"
                tar.addfile(member)
            else:
                member.size = len(data)
                tar.addfile(member, io.BytesIO(data))
    return stream.getvalue()


def locked(checksum, source=archives.REGISTRY, version="1.0.0"):
    return (f'[[package]]\nname = "sample"\nversion = "{version}"\n'
            f'source = "{source}"\nchecksum = "{checksum}"\n')


class Archives(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.lock = self.directory / "Cargo.lock"
        self.archive = self.directory / f"{ROOT}.crate"

    def report(self, packages, status=1):
        self.lock.write_text("version = 4\n" + packages, encoding="utf-8")
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(archives.main([str(self.lock), str(self.directory)]), status)
        self.assertNotIn(str(self.directory), output.getvalue())
        return json.loads(output.getvalue())["packages"]

    def inspect(self, data, status=1):
        self.archive.write_bytes(data)
        return self.report(locked(hashlib.sha256(data).hexdigest()), status)[0]

    def test_digest_and_metadata_are_separate_from_candidate_bytes(self):
        paths = ["LICENSE-MIT", "LICENCE", "docs/copying.txt", "NOTICE", "legal/terms",
                 "nested/" + "a" * 100 + "/License"]
        entries = [(f"{ROOT}/{path}", b"\xff\r\n") for path in paths]
        entries.append((f"{ROOT}/ignored", b"other"))
        entries.append((f"{ROOT}/Cargo.toml", MANIFEST + b'license-file = "./legal/terms"\n'))
        data = crate(entries)
        row = self.inspect(data, 0)
        self.assertEqual(row["archive_sha256"], hashlib.sha256(data).hexdigest())
        self.assertEqual(row["metadata"], {"license": "MIT", "license-file": "legal/terms"})
        self.assertEqual(row["candidates"], [
            {"path": path, "bytes": 3, "sha256": hashlib.sha256(b"\xff\r\n").hexdigest()}
            for path in sorted(paths)
        ])

    def test_license_paths_are_redacted_even_with_a_license_file(self):
        def archive(expression):
            manifest = MANIFEST.replace(b'"MIT"', json.dumps(expression).encode())
            return crate([(f"{ROOT}/Cargo.toml", manifest), (f"{ROOT}/LICENSE", b"text")])

        for expression in ["MIT OR /Users/private/terms", "MIT/private", "MIT/Apache-2.0/private"]:
            with self.subTest(expression=expression):
                row = self.inspect(archive(expression))
                self.assertEqual(row["status"], "invalid")
                self.assertEqual(row["reason"], "unsupported license metadata")
                self.assertNotIn("private", str(row))
                self.assertNotIn("metadata", row)

        for expression in ["MIT/Apache-2.0", "Apache-2.0/MIT", "(MIT OR Apache-2.0) AND BSD-3-Clause"]:
            with self.subTest(expression=expression):
                row = self.inspect(archive(expression), 0)
                self.assertEqual(row["metadata"]["license"], expression)

    def test_only_exact_source_version_and_checksum_join(self):
        data = crate([(f"{ROOT}/Cargo.toml", MANIFEST)])
        self.archive.write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()
        packages = [locked(digest, "git+file:///private/project"), locked("0" * 64),
                    locked(digest, version="1.0.1"), locked("bad", version="2.0.0"),
                    '[[package]]\nname = "workspace"\nversion = "1.0.0"\n']
        rows = self.report("".join(packages))
        self.assertEqual(rows, self.report("".join(reversed(packages))))
        self.assertEqual([row["status"] for row in rows],
                         ["unsupported", "invalid", "missing", "invalid", "unsupported"])
        self.assertEqual(rows[1]["reason"], "checksum mismatch")
        self.assertNotIn("private", str(rows))
        self.assertTrue(all("candidates" not in row for row in rows))

    def test_review_gaps_survive_verification(self):
        manifest = MANIFEST + b'license-file = "terms"\n'
        row = self.inspect(crate([(f"{ROOT}/Cargo.toml", manifest)]))
        self.assertEqual(row["status"], "verified")
        self.assertEqual(row["gaps"], ["declared license file missing", "no candidate files"])

    def test_no_partial_inventory_for_invalid_members_or_identity(self):
        valid = [(f"{ROOT}/Cargo.toml", MANIFEST), (f"{ROOT}/LICENSE", b"text")]
        for entry in [(f"{ROOT}/LICENSE", b"duplicate"), (f"{ROOT}/../outside", b"x"),
                      ("other/NOTICE", b"x"), (f"{ROOT}/link", None)]:
            with self.subTest(entry=entry):
                row = self.inspect(crate(valid + [entry]))
                self.assertEqual(row["status"], "invalid")
                self.assertNotIn("candidates", row)
        for manifest in [b"invalid", MANIFEST.replace(b"sample", b"other"),
                         MANIFEST + b'license-file = "/private/terms"\n']:
            row = self.inspect(crate([(valid[0][0], manifest), valid[1]]))
            self.assertEqual(row["status"], "invalid")
            self.assertNotIn("private", str(row))

    def test_compression_and_limits(self):
        data = crate([(f"{ROOT}/Cargo.toml", MANIFEST), (f"{ROOT}/LICENSE", b"text")])
        for malformed in [b"bad gzip", data[:-1], data + data]:
            self.assertEqual(self.inspect(malformed)["status"], "invalid")
        for limit in ["MAX_TAR", "MAX_ARCHIVE", "MAX_HEADERS", "MAX_MANIFEST"]:
            with self.subTest(limit=limit), patch.object(archives, limit, 1):
                self.assertEqual(self.inspect(data)["status"], "invalid")

    def test_invalid_lock_is_a_redacted_input_error(self):
        for packages in ["bad TOML", locked("0" * 64) * 2,
                         locked("0" * 64).replace("sample", "../private")]:
            errors = io.StringIO()
            with redirect_stderr(errors), self.assertRaises(SystemExit) as failure:
                self.report(packages)
            self.assertEqual(failure.exception.code, 2)
            self.assertNotIn("private", errors.getvalue())
            self.assertNotIn(str(self.directory), errors.getvalue())


if __name__ == "__main__":
    unittest.main()
