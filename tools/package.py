#!/usr/bin/env python3
"""Builds the download for a GitHub release into dist/.

    python tools/package.py                              on Windows
    python3 tools/package.py x86_64-pc-windows-gnu       cross-building

Writes bobamanager-<version>-windows-x64.zip and SHA256SUMS.txt.
"""
import hashlib, pathlib, re, subprocess, sys, zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
target = sys.argv[1] if len(sys.argv) > 1 else None
version = re.search(r'^version = "(.+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]

command = ["cargo", "build", "--release", "--locked"] + (["--target", target] if target else [])
subprocess.run(command, cwd=ROOT, check=True)
exe = ROOT / "target" / (target or "") / "release" / "bobamanager.exe"


def windows_text(path):
    """With the line ends that Notepad has always understood."""
    return path.read_text(encoding="utf-8").replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8")


files = {
    "bobamanager.exe": exe.read_bytes(),
    "README.txt": windows_text(ROOT / "packaging/README.txt"),
    "LICENSE.txt": windows_text(ROOT / "LICENSE"),
    "licenses/THIRD-PARTY-NOTICES.txt": windows_text(ROOT / "THIRD-PARTY-NOTICES.md"),
    "licenses/OFL.txt": windows_text(ROOT / "assets/fonts/OFL.txt"),
    "licenses/LGPL-2.1.txt": windows_text(ROOT / "assets/pawnio/COPYING"),
}
dist = ROOT / "dist"
dist.mkdir(exist_ok=True)
name = f"bobamanager-{version}-windows-x64.zip"
with zipfile.ZipFile(dist / name, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for path, data in files.items():
        z.writestr(f"bobamanager/{path}", data)
sums = [(name, (dist / name).read_bytes()), ("bobamanager.exe", files["bobamanager.exe"])]
(dist / "SHA256SUMS.txt").write_text("".join(f"{hashlib.sha256(d).hexdigest()}  {n}\n" for n, d in sums), newline="\n")
print(f"dist/{name}: {(dist / name).stat().st_size} bytes")
