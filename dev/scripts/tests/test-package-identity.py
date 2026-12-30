#!/usr/bin/env python3
"""Check platform identity and Finder entry points against portable bundle payloads."""
import importlib.util
from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET

SCRIPT = Path(__file__).parents[1] / "package-identity.py"
spec = importlib.util.spec_from_file_location("package_identity", SCRIPT)
identity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(identity)


class IdentityTest(unittest.TestCase):
    def test_platform_identity_and_relocatable_finder_launch(self):
        with tempfile.TemporaryDirectory(prefix="cyrus identity ") as directory:
            root = Path(directory)
            source = root / "source"
            resources = source / "dev/resources"
            resources.mkdir(parents=True)
            (source / "Cargo.toml").write_text('[workspace.package]\nversion = "9.8.7"\n')
            for name in ("cyrus.svg", "cyrus.icns"):
                (resources / name).write_bytes(b"authored launcher icon")
            for platform in ("x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-pc-windows-msvc"):
                bundle = root / platform
                bundle.mkdir()
                identity.stage(bundle, platform, source)
                if "linux" in platform:
                    for binary in ("cyrus", "cyrus-launcher"):
                        name = f"io.github.michidk.{binary}"
                        metadata = ET.parse(bundle / f"share/metainfo/{name}.metainfo.xml")
                        self.assertEqual(metadata.find("releases/release").get("version"), "9.8.7")
                        desktop = (bundle / f"share/applications/{name}.desktop").read_text()
                        self.assertIn(f"Exec={binary}\n", desktop)
                        self.assertEqual("Icon=" in desktop, binary == "cyrus-launcher")
                elif "apple" in platform:
                    for binary, name in (("cyrus", "Cyrus"), ("cyrus-launcher", "Cyrus Launcher")):
                        contents = bundle / f"{name}.app/Contents"
                        info = plistlib.loads((contents / "Info.plist").read_bytes())
                        self.assertEqual(info["CFBundleVersion"], "9.8.7")
                        self.assertEqual("CFBundleIconFile" in info, binary == "cyrus-launcher")
                        payload = bundle / binary
                        payload.write_text('#!/bin/sh\nprintf "%s\\n" "$PWD" "$@"\n')
                        payload.chmod(0o755)
                        result = subprocess.run([str(contents / "MacOS" / binary), "argument with spaces"],
                                                cwd=root, text=True, capture_output=True, check=True)
                        self.assertEqual(result.stdout.splitlines(), [str(bundle), "argument with spaces"])
                else:
                    self.assertEqual(list(bundle.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
