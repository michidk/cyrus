#!/usr/bin/env python3
"""Add desktop application identity without moving the adjacent game/mod payloads."""
from pathlib import Path
import json
import plistlib
import shutil
import subprocess
import sys


def stage(bundle: Path, target: str, source: Path, version: str) -> None:
    resources = source / "dev/resources"
    for binary, name in (("cyrus-launcher", "Cyrus Launcher"), ("cyrus", "Cyrus")):
        launcher = binary == "cyrus-launcher"
        identifier = f"io.github.michidk.{binary}"
        if "apple" in target:
            contents = bundle / f"{name}.app/Contents"
            executable = contents / "MacOS" / binary
            executable.parent.mkdir(parents=True)
            # Keep one executable and one mod store in the archive. Finder entry points
            # resolve the sibling payload relative to themselves, including paths with spaces.
            executable.write_text(f'#!/bin/sh\ncd "$(dirname "$0")/../../.." || exit 1\nexec "./{binary}" "$@"\n')
            executable.chmod(0o755)
            info = dict(CFBundleName=name, CFBundleDisplayName=name,
                        CFBundleIdentifier=identifier, CFBundleExecutable=binary,
                        CFBundlePackageType="APPL", CFBundleShortVersionString=version,
                        CFBundleVersion=version, NSHighResolutionCapable=True,
                        NSHumanReadableCopyright="Cyrus contributors. MIT License.")
            if launcher:
                (contents / "Resources").mkdir()
                shutil.copy2(resources / "cyrus.icns", contents / "Resources/cyrus.icns")
                info["CFBundleIconFile"] = "cyrus.icns"
            (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        elif "linux" in target:
            applications = bundle / "share/applications"
            applications.mkdir(parents=True, exist_ok=True)
            icon = "Icon=cyrus\n" if launcher else ""
            (applications / f"{identifier}.desktop").write_text(
                f"[Desktop Entry]\nType=Application\nName={name}\nExec={binary}\n"
                f"TryExec={binary}\n{icon}Terminal=false\nCategories=Game;RolePlaying;\n")
            metadata = bundle / "share/metainfo"
            metadata.mkdir(parents=True, exist_ok=True)
            (metadata / f"{identifier}.metainfo.xml").write_text(
                '<?xml version="1.0" encoding="UTF-8"?>\n<component type="desktop-application">\n'
                f'  <id>{identifier}</id>\n  <name>{name}</name>\n'
                '  <summary>A native rebuild of The Elder Scrolls Adventures: Redguard</summary>\n'
                '  <metadata_license>CC0-1.0</metadata_license>\n  <project_license>MIT</project_license>\n'
                '  <developer id="io.github.michidk.cyrus"><name>Cyrus contributors</name></developer>\n'
                f'  <launchable type="desktop-id">{identifier}.desktop</launchable>\n'
                f'  <releases><release version="{version}"/></releases>\n</component>\n')
    if "linux" in target:
        icons = bundle / "share/icons/hicolor/scalable/apps"
        icons.mkdir(parents=True)
        shutil.copy2(resources / "cyrus.svg", icons / "cyrus.svg")


if __name__ == "__main__":
    source = Path(__file__).resolve().parents[2]
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=source, text=True))
    version = next(package["version"] for package in metadata["packages"]
                   if package["name"] == "cyrus-launcher")
    stage(Path(sys.argv[1]), sys.argv[2], source, version)
