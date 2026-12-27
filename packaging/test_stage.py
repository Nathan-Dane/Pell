from pathlib import Path, PurePosixPath, PureWindowsPath
import plistlib
from tempfile import TemporaryDirectory
import unittest

import stage


class LocalPackages(unittest.TestCase):
    def test_inventory_and_no_overwrite(self):
        with TemporaryDirectory() as directory:
            base = Path(directory)
            binary = base / "desktop"
            binary.write_bytes(b"fixture\x00")
            layouts = {
                stage.macos: ("Pell.app/Contents/MacOS/Pell", "Pell.app/Contents/Info.plist"),
                stage.windows: ("PellLocal.exe", "OpenWith.reg.txt"),
                stage.linux: ("bin/pell-local",
                              "share/applications/io.github.nathan_dane.PellLocal.desktop"),
            }
            for layout, names in layouts.items():
                root = base.resolve() / ("日本 " + layout.__name__)
                files = stage.stage(binary, root, layout)
                self.assertEqual(files, tuple(root / name for name in names))
                self.assertEqual(set(files), {p for p in root.rglob("*") if p.is_file()})
                self.assertEqual(files[0].read_bytes(), binary.read_bytes())
                self.assertEqual(files[1].read_bytes(), layout(root)[2])
                with self.assertRaises(FileExistsError):
                    stage.stage(binary, root, layout)
            with self.assertRaises(ValueError):
                stage.stage(base / "missing", base / "unused", stage.macos)
            self.assertFalse((base / "unused").exists())

    def test_alternate_editor_for_existing_types(self):
        executable, _, data = stage.macos(Path("local"))
        info = plistlib.loads(data)
        self.assertEqual(info["CFBundleExecutable"], executable.name)
        self.assertEqual(info["CFBundleIdentifier"], "io.github.nathan-dane.PellLocal")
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
        _, _, data = stage.windows(root)
        key = r"HKEY_CURRENT_USER\Software\Classes\Applications\PellLocal.exe"
        self.assertEqual(data.decode("utf-16").split("\r\n"), [
            "Windows Registry Editor Version 5.00", "",
            f"[{key}]", '"FriendlyAppName"="Pell"', "",
            rf"[{key}\SupportedTypes]", '".txt"=""', '".csv"=""', '".tsv"=""', "",
            rf"[{key}\shell\open]", '"MultiSelectModel"="Document"', "",
            rf"[{key}\shell\open\command]",
            r'@="\"C:\\Blå 日本\\Pell & Co\\PellLocal.exe\" \"%1\""', "", "",
        ])
        with self.assertRaises(ValueError):
            stage.windows(root / "%1")

    def test_desktop_escaping_and_separate_local_arguments(self):
        root = PurePosixPath('Blå 日本 %F "$`\\')
        _, _, data = stage.linux(root)
        self.assertEqual(data.decode().splitlines(), [
            "[Desktop Entry]", "Type=Application", "Name=Pell",
            r'Exec="Blå 日本 %%F \\"\\$\\`\\\\/bin/pell-local" %F',
            "MimeType=text/plain;text/csv;text/tab-separated-values;",
        ])
        for invalid in ("a=b", "line\nExec=other", "line\rbreak", "a\tb"):
            with self.assertRaises(ValueError):
                stage.linux(root / invalid)


if __name__ == "__main__":
    unittest.main()
