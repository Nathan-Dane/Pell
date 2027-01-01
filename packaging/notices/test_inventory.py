"""Synthetic Cargo captures only. Run with python3 -B packaging/notices/test_inventory.py."""

import json
import unittest

from inventory import DESKTOP, REGISTRY, inventory, match_archives


TARGET = "aarch64-apple-darwin"
DIRECTORY = "/private/example/target"
BUILD = "/private/example/intermediate"
RELEASE = f"{DIRECTORY}/{TARGET}/release"
ROOT = "path+file:///private/example/desktop#pell-desktop@0.0.1"
LIB = f"{REGISTRY}#sample@1.2.3"
OLD = f"{REGISTRY}#sample@1.0.0"
BIN = {"name": DESKTOP, "kind": ["bin"]}
LIBRARY = {"name": "sample", "kind": ["lib"]}


def artifact(key, unit, filename, features):
    return {
        "reason": "compiler-artifact", "package_id": key, "target": unit,
        "features": features, "filenames": [filename], "profile": {"test": False},
        "executable": filename if unit == BIN else None,
    }


class InventoryTests(unittest.TestCase):
    def setUp(self):
        desktop = dict(name=DESKTOP, version="0.0.1")
        current = dict(name="sample", version="1.2.3", source=REGISTRY)
        old = dict(current, version="1.0.0")
        self.lock = {"package": [
            desktop, dict(current, checksum="a" * 64), dict(old, checksum="b" * 64),
        ]}
        self.metadata = {
            "target_directory": DIRECTORY, "workspace_members": [ROOT],
            "packages": [
                dict(desktop, id=ROOT, source=None, targets=[BIN]),
                dict(current, id=LIB, targets=[LIBRARY], license="MIT OR Apache-2.0",
                     license_file="/private/example/LICENSE"),
                dict(old, id=OLD, targets=[LIBRARY], license="MIT"),
            ],
            "resolve": {"nodes": [
                dict(id=ROOT, features=["default"], deps=[
                    dict(pkg=LIB, dep_kinds=[{"kind": None}]),
                    dict(pkg=OLD, dep_kinds=[{"kind": "build"}]),
                ]),
                dict(id=LIB, features=["host", "std", "extra"], deps=[]),
                dict(id=OLD, features=[], deps=[]),
            ]},
        }
        self.messages = [
            artifact(OLD, LIBRARY, f"{DIRECTORY}/release/deps/old.rlib", []),
            artifact(LIB, LIBRARY, f"{DIRECTORY}/release/deps/new.rlib", ["host"]),
            artifact(LIB, LIBRARY, f"{RELEASE}/deps/new.rlib", ["std", "extra"]),
            artifact(ROOT, BIN, f"{RELEASE}/{DESKTOP}", ["default"]),
            {"reason": "build-finished", "success": True},
        ]

    def report(self, build_directory=None):
        return inventory(self.metadata, self.messages, self.lock, TARGET, "c" * 64,
                         build_directory)

    def archive_rows(self):
        return [
            dict(name="sample", version=version, source=REGISTRY, status="verified",
                 expected_sha256=key * 64, archive_sha256=key * 64, gaps=[],
                 metadata={"license-file": declared,
                           "license": "MIT OR Apache-2.0" if declared else "MIT"},
                 candidates=[dict(path="private/LICENSE", bytes=10, sha256=value * 64)])
            for version, key, value, declared in [
                ("1.2.3", "a", "d", "private/LICENSE"), ("1.0.0", "b", "e", None)
            ]
        ]

    def test_archive_match_keeps_exact_versions_and_private_paths_separate(self):
        rows = self.archive_rows()
        rows.append(dict(name="unused", version="2.0.0", source=REGISTRY, status="missing"))
        rows.append(dict(name=DESKTOP, version="0.0.1", source="local", status="unsupported"))
        report = self.report()
        self.assertNotIn("archive_evidence", report["registry_inputs"][0])
        match_archives(report, {"packages": rows})
        self.assertEqual(report["gaps"], [])
        self.assertIn("archive bytes", report["unverified"])
        self.assertNotIn("private", json.dumps(report))
        self.assertEqual({row["package_id"]: row["archive_evidence"]["candidate_sha256"]
                          for row in report["registry_inputs"]}, {LIB: ["d" * 64], OLD: ["e" * 64]})
        other = self.report()
        match_archives(other, {"packages": rows[::-1]})
        self.assertEqual(report, other)

    def test_notice_digest_must_be_unique_only_within_its_crate(self):
        rows = self.archive_rows()
        candidate = rows[0]["candidates"][0]
        rows[1]["candidates"][0]["sha256"] = candidate["sha256"]
        report = self.report()
        match_archives(report, {"packages": rows})
        self.assertEqual(report["gaps"], [])

        rows[0]["candidates"].append(dict(candidate, path="private/COPYING"))
        report = self.report()
        match_archives(report, {"packages": rows})
        evidence = {row["package_id"]: row["archive_evidence"] for row in report["registry_inputs"]}
        self.assertEqual(report["gaps"], ["ambiguous notice digest"])
        self.assertEqual(evidence[LIB], {"status": "ambiguous notice digest"})
        self.assertEqual(evidence[OLD]["status"], "matched")
        self.assertNotIn("private", json.dumps(report))

    def test_notice_size_limit_includes_exactly_four_mib(self):
        rows = self.archive_rows()
        notice = dict(path="private/NOTICE", bytes=4 * 1024 * 1024, sha256="f" * 64)
        rows[0]["candidates"].append(notice)
        report = self.report()
        match_archives(report, {"packages": rows})
        self.assertEqual(report["gaps"], [])
        current = next(r for r in report["registry_inputs"] if r["package_id"] == LIB)
        self.assertEqual(current["archive_evidence"]["candidate_sha256"], ["d" * 64, "f" * 64])

        notice["bytes"] += 1
        report = self.report()
        match_archives(report, {"packages": rows})
        self.assertEqual(report["gaps"], ["notice size limit exceeded"])
        current = next(r for r in report["registry_inputs"] if r["package_id"] == LIB)
        self.assertEqual(current["archive_evidence"], {"status": "notice size limit exceeded"})
        self.assertNotIn("private", json.dumps(report))

    def test_archive_gaps_do_not_erase_build_gaps(self):
        self.messages.pop(0)
        for changes, gap in [
            (dict(source="other"), "missing archive evidence"),
            (dict(status="missing"), "missing archive evidence"),
            (dict(status="invalid"), "unverified archive evidence"),
            (dict(expected_sha256="b" * 64), "archive checksum mismatch"),
            (dict(archive_sha256="b" * 64), "archive checksum mismatch"),
            (dict(gaps=["private"]), "incomplete archive notices"),
            (dict(candidates=[]), "incomplete archive notices"),
            (dict(metadata={"license-file": "missing", "license": "MIT OR Apache-2.0"}),
             "incomplete archive notices"),
            (dict(metadata={"license-file": "private/LICENSE", "license": "BSD-3-Clause"}),
             "incomplete archive notices"),
        ]:
            with self.subTest(changes=changes):
                rows = self.archive_rows()
                rows[0].update(changes)
                report = self.report()
                match_archives(report, {"packages": rows})
                self.assertIn("missing compiler artifact", report["gaps"])
                self.assertIn(gap, report["gaps"])
                self.assertNotIn("private", json.dumps(report))
                current = next(r for r in report["registry_inputs"] if r["package_id"] == LIB)
                self.assertEqual(current["archive_evidence"], {"status": gap})

    def test_ambiguous_or_malformed_archive_evidence(self):
        rows = self.archive_rows()
        with self.assertRaisesRegex(ValueError, "duplicate identity"):
            match_archives(self.report(), {"packages": rows + rows})
        candidates = rows[0]["candidates"]
        candidates.append(candidates[0])
        with self.assertRaisesRegex(ValueError, "duplicate identity"):
            match_archives(self.report(), {"packages": rows})
        candidates.pop()
        candidates[0]["sha256"] = "/private/example"
        with self.assertRaisesRegex(ValueError, "invalid SHA-256"):
            match_archives(self.report(), {"packages": rows})

    def split_build(self):
        for message in self.messages[:3]:
            filename, = message["filenames"]
            message["filenames"] = [filename.replace(DIRECTORY, BUILD)]
        script = {"name": "build-script-build", "kind": ["custom-build"]}
        self.metadata["packages"][1]["targets"].append(script)
        host = f"{BUILD}/release/build/sample-abc"
        target = f"{BUILD}/{TARGET}/release/build/sample-def"
        self.messages[3:3] = [
            artifact(LIB, script, f"{host}/build-script-build", ["host"]),
            dict(reason="build-script-executed", package_id=LIB, out_dir=f"{host}/out"),
            artifact(LIB, script, f"{BUILD}/release/build/sample-123/build-script-build",
                     ["std", "extra"]),
            dict(reason="build-script-executed", package_id=LIB, out_dir=f"{target}/out"),
        ]

    def test_split_build_and_final_executable(self):
        self.split_build()
        report = self.report(BUILD)
        self.assertEqual(report["gaps"], [])
        self.assertNotIn("private", json.dumps(report))
        self.metadata["build_directory"] = BUILD
        self.assertEqual(report, self.report())
        with self.assertRaisesRegex(ValueError, "conflicting build directories"):
            self.report(DIRECTORY)
        misplaced = f"{BUILD}/{TARGET}/release/{DESKTOP}"
        self.messages[-2].update(executable=misplaced, filenames=[misplaced])
        with self.assertRaisesRegex(ValueError, "unexpected executable"):
            self.report()

    def test_wrong_intermediate_roots_and_traversal(self):
        self.split_build()
        for index in (0, 2, 3):
            message = self.messages[index]
            filename, = message["filenames"]
            for wrong in (DIRECTORY, BUILD + "/../intermediate"):
                message["filenames"] = [filename.replace(BUILD, wrong)]
                with self.subTest(index=index, root=wrong), self.assertRaises(ValueError):
                    self.report(BUILD)
            message["filenames"] = [filename]

    def test_stale_or_missing_script_output(self):
        self.split_build()
        execution = self.messages[6]
        original = execution["out_dir"]
        for wrong in (original.replace(BUILD, DIRECTORY), original.replace(TARGET, "other"),
                      original.replace("release", "debug"), original.replace("sample", "other"),
                      original.replace(TARGET + "/", ""), original + "/../out", None):
            execution["out_dir"] = wrong
            with self.subTest(output=wrong), self.assertRaises(ValueError):
                self.report(BUILD)
        self.messages.pop(6)
        with self.assertRaisesRegex(ValueError, "missing or stale"):
            self.report(BUILD)

    def test_missing_compiled_script(self):
        self.split_build()
        self.messages.pop(5)
        with self.assertRaisesRegex(ValueError, "missing or stale"):
            self.report(BUILD)
        self.messages.pop(3)
        with self.assertRaisesRegex(ValueError, "missing or stale"):
            self.report(BUILD)

    def test_host_copy_cannot_replace_target_library(self):
        self.messages.pop(2)
        self.assertIn("missing compiler artifact for required role", self.report()["gaps"])

    def test_transitive_normal_dependency_needs_target_copy(self):
        current = self.metadata["resolve"]["nodes"][1]
        current["deps"].append(dict(pkg=OLD, dep_kinds=[{"kind": None}]))
        self.assertIn("missing compiler artifact for required role", self.report()["gaps"])
        self.messages.insert(0, artifact(OLD, LIBRARY, f"{RELEASE}/deps/old.rlib", []))
        self.assertEqual(self.report()["gaps"], [])

    def test_proc_macro_and_its_normal_dependencies_stay_on_host(self):
        root, _, old = self.metadata["resolve"]["nodes"]
        root["deps"] = [dict(pkg=OLD, dep_kinds=[{"kind": None}])]
        old["deps"].append(dict(pkg=LIB, dep_kinds=[{"kind": None}]))
        macro = {"name": "sample", "kind": ["proc-macro"]}
        self.metadata["packages"][2]["targets"] = [macro]
        self.messages[0]["target"] = macro
        self.messages.pop(2)
        report = self.report()
        self.assertEqual(report["gaps"], [])
        for row in report["registry_inputs"]:
            self.assertEqual(row["artifacts"][0]["role"], "host-build")

    def test_exact_versions_and_per_artifact_features(self):
        report = self.report()
        self.assertEqual(report["gaps"], [])
        self.assertEqual(report["reported_artifact_sha256"], "c" * 64)
        self.assertEqual(report["target"], TARGET)
        self.assertEqual(report["features"], ("default",))
        old, current = report["registry_inputs"]
        self.assertEqual(old["locked_checksum"], "b" * 64)
        self.assertEqual(old["artifacts"][0]["role"], "host-build")
        self.assertEqual(current["package_id"], LIB)
        self.assertEqual(current["locked_checksum"], "a" * 64)
        host, shipped = current["artifacts"]
        self.assertEqual(host["features"], ("host",))
        self.assertEqual(shipped["role"], "possible-shipped")
        self.assertEqual(shipped["features"], ("extra", "std"))
        self.assertNotIn("private", json.dumps(report))
        self.metadata["packages"].reverse()
        self.lock["package"].reverse()
        self.messages[:3] = reversed(self.messages[:3])
        self.assertEqual(report, self.report())

    def test_missing_evidence(self):
        self.messages.pop(0)
        self.metadata["packages"][2]["targets"].append(
            {"name": "build-script-build", "kind": ["custom-build"]})
        self.metadata["packages"][1]["license"] = "/private/example/license"
        self.metadata["resolve"]["nodes"][1]["features"] = []
        report = self.report()
        self.assertIn("missing compiler artifact", report["gaps"])
        self.assertIn("missing or unsupported license declaration", report["gaps"])
        self.assertIn("artifact features absent from metadata", report["gaps"])
        self.assertNotIn("private", json.dumps(report))

    def test_wrong_registry_or_checksum(self):
        self.metadata["packages"][1]["checksum"] = "d" * 64
        with self.assertRaisesRegex(ValueError, "conflicting checksum"):
            self.report()
        self.lock["package"][1]["source"] = "registry+file:///private/example"
        with self.assertRaisesRegex(ValueError, "missing exact lock entry"):
            self.report()

    def test_unknown_artifact(self):
        self.messages[1]["package_id"] = "path+file:///private/example/unknown"
        with self.assertRaisesRegex(ValueError, "^unknown artifact package$"):
            self.report()

    def test_wrong_target(self):
        self.messages[2]["filenames"] = [f"{DIRECTORY}/other/release/deps/new.rlib"]
        with self.assertRaisesRegex(ValueError, "unexpected target"):
            self.report()

    def test_failed_or_truncated_build(self):
        self.messages[-1]["success"] = False
        with self.assertRaisesRegex(ValueError, "failed build"):
            self.report()
        self.messages.pop()
        with self.assertRaisesRegex(ValueError, "missing completion"):
            self.report()


if __name__ == "__main__":
    unittest.main()
