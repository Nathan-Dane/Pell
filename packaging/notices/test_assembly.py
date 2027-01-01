"""Exercise private notice assembly with synthetic in-memory crates only."""

import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import archives
import assembly
from inventory import match_archives
from test_archives import crate


def sha(data):
    return hashlib.sha256(data).hexdigest()


EXECUTABLE = b"synthetic executable"
BUILD = sha(EXECUTABLE)


class Assembly(unittest.TestCase):
    def setUp(self):
        self.snapshots = {}

    def select(self, version, text, extra=()):
        root = f"sample-{version}"
        manifest = f'[package]\nname = "sample"\nversion = "{version}"\nlicense = "MIT"\n'
        data = crate([(f"{root}/Cargo.toml", manifest.encode()), (f"{root}/LICENSE", text),
                      *((f"{root}/{path}", content) for path, content in extra)])
        checksum = sha(data)
        self.snapshots[checksum] = data
        package = dict(name="sample", version=version, source=archives.REGISTRY, checksum=checksum)
        return package, sha(text)

    def test_exact_bytes_order_and_pins(self):
        text = "© Synthetic\r\n  ".encode()
        first = self.select("2.0.0", text, [("NOTICE", b"Credits"), ("COPYING", b"Skipped")])
        second = self.select("1.0.0", text)
        selections = [first, (first[0], sha(b"Credits")), second]
        result = assembly.assemble(BUILD, selections, self.snapshots)
        expected = (b"sample 2.0.0\n\n" + text + b"\n\nsample 2.0.0\n\nCredits"
                    + b"\n\nsample 1.0.0\n\n" + text)
        self.assertEqual(result.content, expected)
        self.assertEqual(result.notice_sha256, sha(expected))
        self.assertEqual(result.executable_sha256, BUILD)
        self.assertNotIn("Credits", repr(result))

    def matched_inventory(self, *items):
        rows = []
        reports = []
        for package, _ in items:
            name, version = package["name"], package["version"]
            checksum = package["checksum"]
            rows.append(dict(name=name, version=version, source=archives.REGISTRY,
                             package_id=f"{archives.REGISTRY}#{name}@{version}",
                             locked_checksum=checksum, declared_license="MIT",
                             license_file_declared=False))
            report = archives.inspect(self.snapshots[checksum], name, version)
            reports.append(dict(report, **package, expected_sha256=checksum,
                                archive_sha256=checksum))
        inventory = dict(reported_artifact_sha256=BUILD, registry_inputs=rows, gaps=[])
        match_archives(inventory, {"packages": reports})
        return inventory

    def test_inventory_preserves_explicit_selection(self):
        first = self.select("1.0.0", b"Terms", [("NOTICE", b"Credits")])
        second = self.select("2.0.0", b"Terms")
        unused = self.select("3.0.0", b"Other")
        report = self.matched_inventory(first, second, unused)
        chosen = [second, (first[0], sha(b"Credits")), first]
        self.assertEqual(assembly.assemble(BUILD, chosen, self.snapshots, inventory=report),
                         assembly.assemble(BUILD, chosen, self.snapshots))
        with self.assertRaises(archives.Invalid):
            assembly.assemble(BUILD, [first], self.snapshots,
                              inventory=self.matched_inventory(second))

    def test_inventory_refuses_stale_or_ambiguous_evidence(self):
        item = self.select("1.0.0", b"Terms")
        report = self.matched_inventory(item)
        row, = report["registry_inputs"]
        evidence = row["archive_evidence"]
        digest = item[1]
        with self.assertRaisesRegex(archives.Invalid, "inventory executable"):
            assembly.assemble(sha(b"changed"), [item], self.snapshots, inventory=report)
        cases = [[], [row, row], [dict(row, source="other")],
                 [dict(row, package_id="wrong")], [dict(row, locked_checksum=sha(b"other"))],
                 [dict(row, archive_evidence=None)],
                 [dict(row, archive_evidence=dict(evidence, status="missing"))]]
        for hashes in ([], [sha(b"other")], [digest, digest], [digest, None], digest):
            cases.append([dict(row, archive_evidence=dict(evidence, candidate_sha256=hashes))])
        for rows in cases:
            with self.subTest(rows=rows), self.assertRaises(archives.Invalid):
                assembly.assemble(BUILD, [item], self.snapshots,
                                  inventory=dict(report, registry_inputs=rows))

    def test_reviewed_notice_handoff(self):
        text = "© Synthetic\r\n  ".encode()
        selections = [self.select("1.0.0", text), self.select("2.0.0", b"Credits")]
        review = assembly.assemble(BUILD, selections, self.snapshots)
        with TemporaryDirectory() as directory:
            path = Path(directory) / "notices.txt"
            path.write_bytes(review.content)
            inputs = (str(path), review.notice_sha256, review.executable_sha256)
            expected = b"sample 1.0.0\n\n" + text + b"\n\nsample 2.0.0\n\nCredits"
            self.assertEqual(assembly.stage.read_reviewed_notices(EXECUTABLE, inputs), expected)

            with self.assertRaisesRegex(ValueError, "executable checksum"):
                assembly.stage.read_reviewed_notices(EXECUTABLE + b"x", inputs)
            path.write_bytes(review.content.replace(b"Credits", b"credits"))
            with self.assertRaisesRegex(ValueError, "checksum differs"):
                assembly.stage.read_reviewed_notices(EXECUTABLE, inputs)

    def test_missing_duplicate_and_stale(self):
        item = self.select("1.0.0", b"Terms")
        package, digest = item
        other = self.select("1.0.0", b"Other")
        for selections in ([], [item, item], [item, other], [(package, sha(b"stale"))],
                           [(dict(package, source="other"), digest)], [(package, None)],
                           [(dict(package, checksum=sha(b"missing")), digest)]):
            with self.subTest(selections=selections), self.assertRaises(archives.Invalid):
                assembly.assemble(BUILD, selections, self.snapshots)
        for build in (None, "short", BUILD.upper()):
            with self.assertRaises(archives.Invalid):
                assembly.assemble(build, [item], self.snapshots)
        self.snapshots[package["checksum"]] += b"changed"
        with self.assertRaisesRegex(archives.Invalid, "archive checksum"):
            assembly.assemble(BUILD, [item], self.snapshots)

    def test_one_notice_limit(self):
        item = self.select("1.0.0", b"x" * (4 * 1024 * 1024 + 1))
        with self.assertRaisesRegex(archives.Invalid, "notice size"):
            assembly.assemble(BUILD, [item], self.snapshots)

    def test_combined_limit_includes_headers_and_separators(self):
        size = 4 * 1024 * 1024
        entries = [self.select(f"{i}.0.0", b"x" * size) for i in range(1, 4)]
        remaining = size - 4 * len(b"sample 1.0.0\n\n") - 3 * len(b"\n\n")
        last = self.select("4.0.0", b"y" * remaining)
        result = assembly.assemble(BUILD, entries + [last], self.snapshots)
        self.assertEqual(len(result.content), 16 * 1024 * 1024)
        over = self.select("4.0.0", b"y" * (remaining + 1))
        with self.assertRaisesRegex(archives.Invalid, "combined notices"):
            assembly.assemble(BUILD, entries + [over], self.snapshots)


if __name__ == "__main__":
    unittest.main()
