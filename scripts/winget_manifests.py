#!/usr/bin/env python3
"""Generates WinGet manifests for the Windows Inno Setup installers.

Called from the release workflow's publish-winget job. Manifests follow the
current WinGet schema and are submitted with wingetcreate.
"""

import argparse
import hashlib
import pathlib


TEMPLATE_VERSION = """# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.12.0.schema.json
PackageIdentifier: CosmicPredator.AniMoe
PackageVersion: {version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.12.0
"""

TEMPLATE_INSTALLER = """# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.12.0.schema.json
PackageIdentifier: CosmicPredator.AniMoe
PackageVersion: {version}
InstallerType: inno
Scope: user
Installers:
  - Architecture: x64
    InstallerUrl: {base}/AniMoe-{version}-windows-x64-setup.exe
    InstallerSha256: {x64_sha}
  - Architecture: arm64
    InstallerUrl: {base}/AniMoe-{version}-windows-arm64-setup.exe
    InstallerSha256: {arm64_sha}
ManifestType: installer
ManifestVersion: 1.12.0
"""

TEMPLATE_LOCALE = """# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.1.12.0.schema.json
PackageIdentifier: CosmicPredator.AniMoe
PackageVersion: {version}
PackageLocale: en-US
Publisher: Cosmic Predator
PublisherUrl: https://github.com/CosmicPredator
PublisherSupportUrl: https://github.com/CosmicPredator/AniMoe/issues
PackageName: AniMoe
PackageUrl: https://github.com/CosmicPredator/AniMoe
License: GPL-3.0-or-later
LicenseUrl: https://github.com/CosmicPredator/AniMoe/blob/main/LICENSE
ShortDescription: Native desktop client for AniList built with Rust and GPUI.
Description: Native desktop client for AniList with anime and manga libraries, media details, character and staff pages, activity, search, profile statistics charts and customisable appearance.
Tags:
  - anilist
  - anime
  - manga
  - tracking
  - desktop
ManifestType: defaultLocale
ManifestVersion: 1.12.0
"""


def sha256(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest().upper()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--dist", default="dist")
    parser.add_argument("--out", default="winget")
    args = parser.parse_args()

    dist = pathlib.Path(args.dist)
    x64 = dist / f"AniMoe-{args.version}-windows-x64-setup.exe"
    arm64 = dist / f"AniMoe-{args.version}-windows-arm64-setup.exe"
    for installer in (x64, arm64):
        if not installer.is_file():
            raise SystemExit(f"winget: missing installer {installer}")

    base = f"https://github.com/CosmicPredator/AniMoe/releases/download/{args.tag}"
    folder = pathlib.Path(args.out) / "manifests" / "c" / "CosmicPredator" / "AniMoe" / args.version
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "CosmicPredator.AniMoe.yaml").write_text(
        TEMPLATE_VERSION.format(version=args.version), encoding="utf-8"
    )
    (folder / "CosmicPredator.AniMoe.installer.yaml").write_text(
        TEMPLATE_INSTALLER.format(
            version=args.version,
            base=base,
            x64_sha=sha256(x64),
            arm64_sha=sha256(arm64),
        ),
        encoding="utf-8",
    )
    (folder / "CosmicPredator.AniMoe.locale.en-US.yaml").write_text(
        TEMPLATE_LOCALE.format(version=args.version), encoding="utf-8"
    )
    print(f"winget: wrote manifests to {folder}")


if __name__ == "__main__":
    main()
