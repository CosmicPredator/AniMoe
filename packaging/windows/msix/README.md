# Windows MSIX bundle

AniMoe builds a full-trust MSIX package for each Windows architecture and
combines them into `AniMoe-<version>-windows.msixbundle` for Microsoft Store
submission.

## Store identity

Before submitting to Partner Center, set these GitHub repository variables
(Settings → Secrets and variables → Actions → Variables) to match the
**Package/Identity** values shown on the app's Partner Center page:

- `MSIX_IDENTITY_NAME` — `Package/Identity/Name` (default `CosmicPredator.AniMoe`)
- `MSIX_PUBLISHER` — `Package/Identity/Publisher` (default `CN=Cosmic Predator`)
- `MSIX_PUBLISHER_DISPLAY_NAME` — publisher display name (default `Cosmic Predator`)
- `MSIX_DISPLAY_NAME` — app display name (default `AniMoe`)

If the values are not set, the development defaults above are used. The
release workflow attaches the generated `.msixbundle` to the GitHub Release;
upload that file to the Microsoft Store submission. Microsoft Store signs the
package during ingestion.

## Building locally on Windows

Requires Python 3 and the Windows SDK (`MakeAppx.exe`):

```powershell
python scripts/package-msix.py --version 0.1.0 --arch x64 --binary target\release\animoe.exe --output-dir dist
python scripts/package-msix.py --version 0.1.0 --arch arm64 --binary target\release\animoe.exe --output-dir dist
python scripts/package-msix.py --version 0.1.0 --arch bundle --input-dir dist --output-dir dist
```

The MSIX version is derived from the release version as a four-part number
(for example `0.1.0` becomes `0.1.0.0`; prerelease suffixes are ignored for the
package identity version). The manifest template is
[`AppxManifest.xml.in`](AppxManifest.xml.in), with tile assets in
[`Assets/`](Assets/).
