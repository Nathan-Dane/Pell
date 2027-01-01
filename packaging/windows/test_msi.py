"""Inspect WiX source using only temporary files and a synthetic PE."""

import hashlib
import os
from pathlib import Path, PureWindowsPath
from tempfile import TemporaryDirectory
import unittest
from unittest import mock
from xml.etree import ElementTree as ET

import msi
from test_stage import gui_pe


class Authoring(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.version = msi.workspace_version()
        self.data = gui_pe()
        self.digest = hashlib.sha256(self.data).hexdigest()
        self.root = self.base / "input & $(var.Bad) [BAD] %1"
        self.exe, self.sums = self.inputs(self.root, self.version)
        self.output = self.root / "Pell.wxs"

    def inputs(self, root, version):
        with mock.patch.object(msi.stage, "HOSTS", {msi.sys.platform: "windows"}):
            return msi.stage.stage(self.data, root, "windows", "x64", version, public=True)

    def package(self, root, notices=None):
        msi.author(root, self.digest, notices)
        xml = (root / "Pell.wxs").read_bytes()
        self.assertNotIn(b"$(var.Bad)", xml)
        wix = ET.fromstring(xml)
        self.assertEqual(wix.tag, "{http://wixtoolset.org/schemas/v4/wxs}Wix")
        for node in wix.iter():
            node.tag = node.tag.split("}")[1]
        return wix.find("Package")

    def test_payload_and_upgrade(self):
        package = self.package(self.root)
        self.assertEqual(package.get("Scope"), "perUser")
        self.assertEqual(package.get("Version"), self.version)
        self.assertEqual(package.find("MajorUpgrade").get("Schedule"), "afterInstallInitialize")
        self.assertEqual({p.get("Id"): p.get("Value") for p in package.findall("Property")},
                         {"MSIRESTARTMANAGERCONTROL": "DisableShutdown", "MSIDISABLERMRESTART": "1"})
        app = package.find("StandardDirectory[@Id='LocalAppDataFolder']/"
                           "Directory[@Name='Programs']/Directory[@Name='Pell']")
        self.assertEqual({f.get("Source") for f in app.findall(".//File")},
                         {str(PureWindowsPath("ready", self.exe.parent.name, name))
                          for name in ("Pell.exe", *msi.stage.NOTICES)})
        self.assertEqual(len(app.findall(".//RemoveFolder[@On='uninstall']")), 2)
        for tag in ("RemoveFile", "RemoveRegistryKey", "CustomAction", "ServiceInstall"):
            self.assertIsNone(package.find(".//" + tag))

        def identities(package):
            components = package.findall(".//Component")
            for item in components:
                self.assertEqual(item.get("Bitness"), "always64")
                self.assertEqual(len(item.findall("RegistryValue[@KeyPath='yes']")), 1)
            self.assertEqual({c.get("Id") for c in components},
                             {c.get("Id") for c in package.findall("Feature/ComponentRef")})
            self.assertEqual(len({c.get("Guid") for c in components}), 5)
            return package.get("UpgradeCode"), {c.get("Id"): c.get("Guid") for c in components}

        other = self.base / "next"
        self.inputs(other, "255.255.65535")
        with mock.patch.object(msi, "workspace_version", return_value="255.255.65535"):
            self.assertEqual(identities(package), identities(self.package(other)))

    def notice_input(self):
        path = self.base / "private-$(var.Bad).txt"
        data = "Synthetic © text\r\n".encode()
        path.write_bytes(data)
        return path, hashlib.sha256(data).hexdigest()

    def test_reviewed_notices(self):
        notices = self.notice_input()

        def component(root):
            ready = root / "ready"

            def snapshot():
                return {p: p.read_bytes() for p in ready.rglob("*") if p.is_file()}

            before = snapshot()
            package = self.package(root, notices)
            self.assertEqual(snapshot(), before)
            name = "THIRD-PARTY-NOTICES.txt"
            self.assertEqual((root / name).read_bytes(), notices[0].read_bytes())
            app = package.find(".//Directory[@Id='PellDir']")
            owners = [c for c in app.findall("Component")
                      if c.find(f"File[@Source='{name}']") is not None]
            owner, = owners
            self.assertIsNotNone(owner.find("RegistryValue[@KeyPath='yes'][@Root='HKCU']"))
            self.assertIsNotNone(package.find(f"Feature/ComponentRef[@Id='{owner.get('Id')}']"))
            return owner.get("Id"), owner.attrib["Guid"]

        identity = component(self.root)
        other = self.base / "next"
        self.inputs(other, "255.255.65535")
        with mock.patch.object(msi, "workspace_version", return_value="255.255.65535"):
            self.assertEqual(identity, component(other))

    def test_stale_notice_inputs(self):
        path, pin = self.notice_input()
        for build, text in (("0" * 64, pin), (self.digest, "0" * 64)):
            with self.assertRaises(ValueError):
                msi.author(self.root, build, (path, text))
            self.assertFalse((self.root / msi.NOTICE_FILE).exists())
            self.assertFalse(self.output.exists())

    def test_changed_notice_copy(self):
        notices = self.notice_input()
        read = msi.stage.read_reviewed_notices

        def tamper(data, inputs):
            if inputs[0] == self.root / msi.NOTICE_FILE:
                inputs[0].write_bytes(b"changed")
            return read(data, inputs)

        with mock.patch.object(msi.stage, "read_reviewed_notices", side_effect=tamper):
            with self.assertRaises(ValueError):
                msi.author(self.root, self.digest, notices)
        self.assertFalse(self.output.exists())

    def test_user_choices_are_untouched(self):
        package = self.package(self.root)
        caps = r"Software\Pell\Capabilities"
        expected = {(r"Software\RegisteredApplications", "Pell"): caps,
                    (caps, "ApplicationName"): "Pell",
                    (caps, "ApplicationDescription"): "Edit text, CSV and TSV files."}
        for ext, progid in ((".txt", "Pell.Text"), (".csv", "Pell.CSV"), (".tsv", "Pell.TSV")):
            expected[caps + r"\FileAssociations", ext] = progid
            expected[rf"Software\Classes\{ext}\OpenWithProgids", progid] = ""
            key = "Software\\Classes\\" + progid
            expected[key, None] = "Pell " + progid[5:] + " Document"
            expected[key + r"\shell\open\command", None] = '"[#Pell.exe]" "%1"'
        actual = {}
        for row in package.findall(".//RegistryValue"):
            self.assertEqual(row.get("Root"), "HKCU")
            if row.get("Key") != r"Software\Pell\Installer":
                actual[row.get("Key"), row.get("Name")] = row.get("Value")
        self.assertEqual(actual, expected)

    def rejected(self):
        with self.assertRaises((ValueError, OSError)):
            msi.author(self.root, self.digest)
        self.assertFalse(self.output.exists())

    def test_invalid_versions(self):
        for version in ("256.0.0", "0.256.0", "0.0.65536", "01.2.3", "1.2.3.4",
                        "1.2.3-rc", "1.2.٣", "1.2.3/../bad"):
            with self.subTest(version=version), mock.patch.object(
                    msi.tomllib, "load", return_value={"workspace": {"package": {"version": version}}}):
                with self.assertRaises(ValueError):
                    msi.workspace_version()

    def test_stale_or_extra(self):
        with mock.patch.object(msi, "workspace_version", return_value="99.99.99"):
            self.rejected()
        (self.exe.parent / "extra").mkdir()
        self.rejected()

    def test_tampering(self):
        for path in (self.sums, self.exe, *(self.exe.parent / n for n in msi.stage.NOTICES)):
            with self.subTest(path=path):
                original = path.read_bytes()
                path.write_bytes(original + b"x")
                self.rejected()
                path.write_bytes(original)
        self.exe.unlink()
        self.rejected()

    def test_rewritten_manifest_and_bad_pe(self):
        for data in (self.data + b"x", gui_pe(machine=0xAA64), gui_pe(subsystem=3), b"MZ"):
            digest = hashlib.sha256(data).hexdigest()
            self.exe.write_bytes(data)
            self.sums.write_bytes(f"{digest}  {self.exe.parent.name}/Pell.exe\n".encode())
            self.rejected()
            if data != self.data + b"x":
                with self.assertRaises(ValueError):
                    msi.author(self.root, digest)

    def test_alias_and_collision(self):
        os.link(self.exe, self.base / "alias")
        self.rejected()
        (self.base / "alias").unlink()
        self.output.write_bytes(b"keep")
        with self.assertRaises((ValueError, OSError)):
            msi.author(self.root, self.digest)
        self.assertEqual(self.output.read_bytes(), b"keep")


if __name__ == "__main__":
    unittest.main()
