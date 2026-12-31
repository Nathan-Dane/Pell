"""Synthetic Cargo captures only. Run with python3 -B packaging/notices/test_inventory.py."""

import json
import unittest

from inventory import DESKTOP, REGISTRY, inventory


TARGET = "aarch64-apple-darwin"
DIRECTORY = "/private/example/target"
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

    def report(self):
        return inventory(self.metadata, self.messages, self.lock, TARGET, "c" * 64)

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
