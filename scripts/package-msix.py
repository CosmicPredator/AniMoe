#!/usr/bin/env python3
"""Build MSIX packages or an MSIX bundle for Microsoft Store publishing.

Usage:
  python3 scripts/package-msix.py --version 0.1.0 --arch x64 --binary target/release/animoe.exe --output-dir msix
  python3 scripts/package-msix.py --version 0.1.0 --arch arm64 --binary target/release/animoe.exe --output-dir msix
  python3 scripts/package-msix.py --version 0.1.0 --arch bundle --input-dir msix --output-dir dist

The Store identity values default to the repository's development identity
and can be overridden with the MSIX_IDENTITY_NAME, MSIX_PUBLISHER,
MSIX_PUBLISHER_DISPLAY_NAME and MSIX_DISPLAY_NAME environment variables (or
the matching command-line options). Microsoft Store submissions must use the
Package/Identity values shown in Partner Center.

MakeAppx.exe (Windows SDK) is required; pass --makeappx or set MAKEAPPX to
override auto-discovery.
"""

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import xml.sax.saxutils as xml_escape
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEMPLATE = ROOT / "packaging" / "windows" / "msix" / "AppxManifest.xml.in"
ASSETS = ROOT / "packaging" / "windows" / "msix" / "Assets"

DEFAULT_IDENTITY_NAME = "CosmicPredator.AniMoe"
DEFAULT_PUBLISHER = "CN=Cosmic Predator"
DEFAULT_PUBLISHER_DISPLAY_NAME = "Cosmic Predator"
DEFAULT_DISPLAY_NAME = "AniMoe"
DEFAULT_DESCRIPTION = "A native desktop client for AniList"


def option_or_env(value, env_name, default):
    if value:
        return value
    env_value = os.environ.get(env_name, "").strip()
    return env_value or default


def store_version(version):
    """Convert a Cargo/semver version to the 4-part numeric MSIX Version."""
    numeric = version.split("-", 1)[0].split("+", 1)[0]
    parts = numeric.split(".")
    if not 1 <= len(parts) <= 4 or any(not part.isdigit() for part in parts):
        raise SystemExit(
            f"version {version!r} cannot be converted to an MSIX version; "
            "expected major.minor.patch[-prerelease]"
        )
    numbers = [int(part) for part in parts]
    while len(numbers) < 4:
        numbers.append(0)
    if any(number > 65535 for number in numbers):
        raise SystemExit("MSIX version components must be between 0 and 65535")
    return ".".join(str(number) for number in numbers)


def escape_xml(value, attribute=False):
    return xml_escape.escape(value, {'"': "&quot;"} if attribute else {})


def find_makeappx(explicit):
    if explicit:
        path = Path(explicit)
        if not path.is_file():
            raise SystemExit(f"MakeAppx not found at {path}")
        return path
    env_path = os.environ.get("MAKEAPPX", "").strip()
    if env_path:
        path = Path(env_path)
        if not path.is_file():
            raise SystemExit(f"MAKEAPPX points to a missing file: {path}")
        return path
    for name in ("makeappx.exe", "makeappx", "MakeAppx.exe"):
        found = shutil.which(name)
        if found:
            return Path(found)

    if os.name == "nt":
        roots = [
            Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"))
            / "Windows Kits"
            / "10"
            / "bin",
            Path(os.environ.get("ProgramFiles", r"C:\Program Files"))
            / "Windows Kits"
            / "10"
            / "bin",
        ]
        candidates = []
        for root in roots:
            if root.is_dir():
                candidates.extend(root.rglob("MakeAppx.exe"))
        # MakeAppx is architecture-independent enough to run under emulation;
        # prefer the native architecture then x64, and newest SDK first.
        candidates.sort(key=lambda path: str(path).lower(), reverse=True)
        if candidates:
            return candidates[0]

    raise SystemExit(
        "MakeAppx.exe not found. Install the Windows 10/11 SDK, pass "
        "--makeappx, or set MAKEAPPX."
    )


def run_makeappx(makeappx, arguments):
    command = [str(makeappx), *arguments]
    print("+", " ".join(command), flush=True)
    result = subprocess.run(command, check=False)
    if result.returncode != 0:
        raise SystemExit(f"MakeAppx failed with exit code {result.returncode}")


def build_manifest(version, arch, identity_name, publisher, publisher_display_name, display_name):
    text = TEMPLATE.read_text(encoding="utf-8")
    replacements = {
        "__IDENTITY_NAME__": escape_xml(identity_name, attribute=True),
        "__PUBLISHER__": escape_xml(publisher, attribute=True),
        "__VERSION__": escape_xml(store_version(version), attribute=True),
        "__ARCH__": escape_xml(arch, attribute=True),
        "__DISPLAY_NAME__": escape_xml(display_name, attribute=True),
        "__PUBLISHER_DISPLAY_NAME__": escape_xml(publisher_display_name),
        "__DESCRIPTION__": escape_xml(DEFAULT_DESCRIPTION, attribute=True),
    }
    for placeholder, value in replacements.items():
        text = text.replace(placeholder, value)
    if "__" in text:
        raise SystemExit("unresolved placeholder remains in AppxManifest.xml")
    return text


def package(args, makeappx):
    if not binary_is_file(args.binary):
        raise SystemExit(f"binary not found: {args.binary}")
    if not ASSETS.is_dir():
        raise SystemExit(f"MSIX tile assets not found: {ASSETS}")

    output_dir = Path(args.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    output = output_dir / f"AniMoe-{args.version}-windows-{args.arch}.msix"

    with tempfile.TemporaryDirectory(prefix=f"animoe-msix-{args.arch}-") as tmp:
        stage = Path(tmp)
        shutil.copy2(binary_path(args.binary), stage / "animoe.exe")
        shutil.copytree(ASSETS, stage / "Assets")
        manifest = build_manifest(
            args.version,
            args.arch,
            args.identity_name,
            args.publisher,
            args.publisher_display_name,
            args.display_name,
        )
        (stage / "AppxManifest.xml").write_text(manifest, encoding="utf-8", newline="\n")
        run_makeappx(makeappx, ["pack", "/d", str(stage), "/p", str(output), "/o"])

    print(f"created {output}")


def bundle(args, makeappx):
    input_dir = Path(args.input_dir)
    if not input_dir.is_dir():
        raise SystemExit(f"MSIX input directory not found: {input_dir}")
    packages = sorted(input_dir.rglob("*.msix"))
    names = [path.name for path in packages]
    if not any(name.endswith("-x64.msix") for name in names) or not any(
        name.endswith("-arm64.msix") for name in names
    ):
        raise SystemExit(
            "MSIX bundle needs both an -x64.msix and an -arm64.msix package; "
            f"found: {names or 'none'}"
        )

    output_dir = Path(args.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    output = output_dir / f"AniMoe-{args.version}-windows.msixbundle"

    with tempfile.TemporaryDirectory(prefix="animoe-msixbundle-") as tmp:
        stage = Path(tmp)
        for package_path in packages:
            shutil.copy2(package_path, stage / package_path.name)
        run_makeappx(makeappx, ["bundle", "/d", str(stage), "/p", str(output), "/o"])

    print(f"created {output}")


def binary_is_file(binary):
    return binary_path(binary).is_file()


def binary_path(binary):
    path = Path(binary)
    if path.is_absolute() or path.exists():
        return path
    rooted = ROOT / path
    return rooted if rooted.exists() else path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="release version, e.g. 0.1.0")
    parser.add_argument(
        "--arch",
        required=True,
        choices=("x64", "arm64", "bundle"),
        help="package architecture, or 'bundle' to combine x64 and arm64 packages",
    )
    parser.add_argument("--binary", default="target/release/animoe.exe", help="built animoe.exe")
    parser.add_argument("--input-dir", default="msix", help="directory holding both .msix files")
    parser.add_argument("--output-dir", default="dist", help="output directory")
    parser.add_argument("--makeappx", default=None, help="path to MakeAppx.exe")
    parser.add_argument("--identity-name", default=None, help="Package/Identity/Name for Store")
    parser.add_argument("--publisher", default=None, help="Package/Identity/Publisher for Store")
    parser.add_argument(
        "--publisher-display-name", default=None, help="Publisher display name"
    )
    parser.add_argument("--display-name", default=None, help="app display name")
    args = parser.parse_args()

    args.identity_name = option_or_env(
        args.identity_name, "MSIX_IDENTITY_NAME", DEFAULT_IDENTITY_NAME
    )
    args.publisher = option_or_env(args.publisher, "MSIX_PUBLISHER", DEFAULT_PUBLISHER)
    args.publisher_display_name = option_or_env(
        args.publisher_display_name,
        "MSIX_PUBLISHER_DISPLAY_NAME",
        DEFAULT_PUBLISHER_DISPLAY_NAME,
    )
    args.display_name = option_or_env(args.display_name, "MSIX_DISPLAY_NAME", DEFAULT_DISPLAY_NAME)
    if args.arch != "bundle" and (
        args.identity_name == DEFAULT_IDENTITY_NAME
        or args.publisher == DEFAULT_PUBLISHER
    ):
        print(
            "note: using the default MSIX identity/publisher; set "
            "MSIX_IDENTITY_NAME and MSIX_PUBLISHER (or pass --identity-name/"
            "--publisher) to the values from Partner Center before Store submission",
            file=sys.stderr,
        )

    makeappx = find_makeappx(args.makeappx)
    if args.arch == "bundle":
        bundle(args, makeappx)
    else:
        package(args, makeappx)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
