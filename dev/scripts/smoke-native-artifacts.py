#!/usr/bin/env python3
"""Run --help from native release payloads, without a game install or window."""
from pathlib import Path
import os
import subprocess
import sys
import tarfile
import tempfile
import zipfile


def windows_identity(binary: Path, launcher: bool) -> None:
    """Inspect the actual PE version/icon resources on the native Windows runner."""
    import ctypes
    from ctypes import wintypes

    version = ctypes.WinDLL("version", use_last_error=True)
    version.GetFileVersionInfoSizeW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD)]
    version.GetFileVersionInfoSizeW.restype = wintypes.DWORD
    version.GetFileVersionInfoW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID]
    version.VerQueryValueW.argtypes = [wintypes.LPCVOID, wintypes.LPCWSTR,
                                     ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(wintypes.UINT)]
    size = version.GetFileVersionInfoSizeW(str(binary), None)
    if not size:
        raise RuntimeError(f"{binary}: missing VERSIONINFO")
    data = ctypes.create_string_buffer(size)
    if not version.GetFileVersionInfoW(str(binary), 0, size, data):
        raise ctypes.WinError(ctypes.get_last_error())
    pointer, length = ctypes.c_void_p(), wintypes.UINT()
    if not version.VerQueryValueW(data, r"\VarFileInfo\Translation", ctypes.byref(pointer), ctypes.byref(length)):
        raise RuntimeError(f"{binary}: missing version translation")
    language, codepage = (ctypes.c_ushort * 2).from_address(pointer.value)
    fields = {}
    for field in ("FileDescription", "CompanyName", "FileVersion", "ProductVersion", "OriginalFilename"):
        key = f"\\StringFileInfo\\{language:04x}{codepage:04x}\\{field}"
        if not version.VerQueryValueW(data, key, ctypes.byref(pointer), ctypes.byref(length)):
            raise RuntimeError(f"{binary}: missing {field}")
        fields[field] = ctypes.wstring_at(pointer.value)
        if not fields[field]:
            raise RuntimeError(f"{binary}: empty {field}")
    if (fields["OriginalFilename"] != binary.name
            or fields["FileVersion"] != fields["ProductVersion"]):
        raise RuntimeError(f"{binary}: inconsistent version identity: {fields}")
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.LoadLibraryExW.argtypes = [wintypes.LPCWSTR, wintypes.HANDLE, wintypes.DWORD]
    kernel.LoadLibraryExW.restype = wintypes.HMODULE
    kernel.FindResourceW.argtypes = [wintypes.HMODULE, ctypes.c_void_p, ctypes.c_void_p]
    kernel.FindResourceW.restype = wintypes.HANDLE
    kernel.FreeLibrary.argtypes = [wintypes.HMODULE]
    module = kernel.LoadLibraryExW(str(binary), None, 2)
    if not module:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        has_icon = bool(kernel.FindResourceW(module, 1, 14))
        if has_icon != launcher:
            raise RuntimeError(f"{binary}: custom icon present={has_icon}, expected={launcher}")
    finally:
        kernel.FreeLibrary(module)
    print(f"Verified native application metadata: {binary.name}: {fields}")


def smoke(artifacts: Path, target: str, raytracing: bool = False) -> None:
    windows = "windows" in target
    suffix = ".exe" if windows else ""
    with tempfile.TemporaryDirectory(prefix="cyrus-package-smoke-") as directory:
        root = Path(directory)
        env = dict(os.environ, CYRUS_CONFIG_DIR=str(root / "config"))

        def run(package: Path, app: str, folder: str) -> None:
            destination = root / folder
            destination.mkdir()
            try:
                if package.suffix == ".exe":
                    binary = package
                else:
                    binary = destination / f"{app}{suffix}"
                    if package.suffix == ".zip":
                        with zipfile.ZipFile(package) as archive:
                            binary.write_bytes(archive.read(binary.name))
                            if os.name == "nt" and app == "cyrus":
                                launcher = destination / "cyrus-launcher.exe"
                                launcher.write_bytes(archive.read(launcher.name))
                                windows_identity(launcher, launcher=True)
                                windows_identity(binary, launcher=False)
                        binary.chmod(0o755)
                    else:
                        with tarfile.open(package) as archive:
                            member = next((entry for entry in archive
                                           if entry.name.removeprefix("./") == binary.name
                                           and entry.isfile()), None)
                            if member is None:
                                raise RuntimeError(f"{package}: missing regular executable {binary.name}")
                            with archive.extractfile(member) as source:
                                binary.write_bytes(source.read())
                            binary.chmod(member.mode & 0o777)
                subprocess.run([str(binary), "--help"], cwd=destination,
                               env=env, check=True, timeout=30)
            except (OSError, subprocess.SubprocessError, tarfile.TarError,
                    zipfile.BadZipFile, KeyError) as error:
                raise RuntimeError(f"{package}: packaged {app} smoke failed: {error}") from error

        extension = ".zip" if windows else ".tar.gz"
        if raytracing:
            run(artifacts / f"cyrus-raytracing-{target}{extension}", "cyrus", "raytracing")
            return
        viewer = artifacts / f"cyrus-viewer-{target}{extension}"
        if viewer.exists():
            run(viewer, "cyrus-viewer", "viewer")
        bundle_extension = ".zip" if windows else ".tar.gz"
        run(artifacts / f"cyrus-with-mods-{target}{bundle_extension}", "cyrus", "bundle")


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4) or (len(sys.argv) == 4 and sys.argv[3] != "--raytracing"):
        sys.exit("usage: smoke-native-artifacts.py ARTIFACT_DIRECTORY RUST_TARGET [--raytracing]")
    try:
        smoke(Path(sys.argv[1]).resolve(), sys.argv[2], len(sys.argv) == 4)
    except RuntimeError as error:
        sys.exit(str(error))
