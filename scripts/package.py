#!/usr/bin/env python3
"""Builds the plugin and packs dist/souleco-<version>.soul with dist/SHA256SUMS.

    scripts/package.py                        # for this machine
    scripts/package.py x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
"""

import hashlib
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GLIBC = "2.28"
DOCS = [
    "README.md", "CHANGELOG.md", "LICENSE", "NOTICE", "THIRD_PARTY_LICENSES",
    "LICENSES/Apache-2.0.txt", "LICENSES/eco-MIT.txt",
]


def library(triple: str) -> str:
    if "windows" in triple:
        return "souleco.dll"
    return "libsouleco.dylib" if "apple" in triple else "libsouleco.so"


def host() -> str:
    text = subprocess.run(["rustc", "-vV"], check=True, capture_output=True, text=True, cwd=ROOT).stdout
    return re.search(r"^host: (.+)$", text, re.M).group(1)


def build(triple: str, target: Path) -> Path:
    """Builds the library of a target, without the paths of this machine in it."""
    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
    remap = {str(Path.home()): "home", str(Path(cargo_home).resolve()): "cargo", str(ROOT): "souleco"}
    flags = " ".join(f"--remap-path-prefix={path}={name}" for path, name in remap.items())
    environment = {**os.environ, "RUSTFLAGS": f"{os.environ.get('RUSTFLAGS', '')} {flags}".strip()}
    # A folder of its own keeps the different flags from rebuilding everything in target/release.
    command = ["cargo", "build", "--locked", "--release", "--target", triple, "--target-dir", str(target)]
    if triple.endswith("linux-gnu"):
        if shutil.which("cargo-zigbuild"):
            # The library then also loads on older distributions.
            command[1:2] = ["zigbuild"]
            command[command.index(triple)] = f"{triple}.{GLIBC}"
        else:
            print("cargo-zigbuild is missing: the package needs the glibc of this machine", file=sys.stderr)
    subprocess.run(command, check=True, cwd=ROOT, env=environment)
    return target / triple / "release" / library(triple)


def main() -> None:
    version = re.search(r'^version = "(.+)"$', (ROOT / "plugin.toml").read_text(), re.M).group(1)
    if f'version = "{version}"' not in (ROOT / "Cargo.toml").read_text():
        sys.exit("plugin.toml and Cargo.toml name different versions")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "package"
    triples = sys.argv[1:] or [host()]
    libraries = [(t, build(t, target)) for t in triples]
    standard_library = subprocess.run(
        ["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True, cwd=ROOT
    ).stdout.strip()
    out = ROOT / "dist" / f"souleco-{version}.soul"
    out.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as soul:
        soul.write(ROOT / "plugin.toml", "plugin.toml")
        documents = sorted(ROOT.glob("docs/*.md")) + sorted(ROOT.glob("docs/images/*.png"))
        for name in DOCS + [str(path.relative_to(ROOT)) for path in documents]:
            soul.write(ROOT / name, name)
        notices = Path(standard_library) / "share/doc/rust/COPYRIGHT-library.html"
        soul.write(notices, "RUST_STANDARD_LIBRARY.html")
        for triple, path in libraries:
            soul.write(path, f"native/{triple}/{path.name}")
    checksum = hashlib.sha256(out.read_bytes()).hexdigest()
    (out.parent / "SHA256SUMS").write_text(f"{checksum}  {out.name}\n")
    print(f"{out.relative_to(ROOT)}: {out.stat().st_size // 1024} KiB, {', '.join(triples)}")


main()
