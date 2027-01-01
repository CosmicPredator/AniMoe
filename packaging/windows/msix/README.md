# Windows MSIX bundle

AniMoe builds a full-trust MSIX package for each Windows architecture and
combines them into `AniMoe-<version>-windows.msixbundle` for Microsoft Store
submission.

## Store identity

The Store identity is fixed to AniMoe's Partner Center registration and is
used by default by both `scripts/package-msix.py` and the release workflow:

- `MSIX_IDENTITY_NAME` — `Package/Identity/Name`: `16315CosmicPredator.AniMoe`
- `MSIX_PUBLISHER` — `Package/Identity/Publisher`: `CN=3095021D-0F70-4143-AAE5-CB755D67D73B`
- `MSIX_PUBLISHER_DISPLAY_NAME` — `Cosmic Predator`
- `MSIX_DISPLAY_NAME` — `AniMoe`

The resulting package family name is
`16315CosmicPredator.AniMoe_x34zy5fgvceme`.

The environment variables and matching command-line options can still override
these for local test packaging, but release packages must keep the Store
identity values above. The release workflow attaches the generated
`.msixbundle` to the GitHub Release; upload that file to the Microsoft Store
submission. Microsoft Store signs the package during ingestion.

## Building locally on Windows

Requires Python 3 and the Windows SDK (`MakeAppx.exe`):

```powershell
python scripts/package-msix.py --version 0.1.2 --arch x64 --binary target\release\animoe.exe --output-dir dist
python scripts/package-msix.py --version 0.1.2 --arch arm64 --binary target\release\animoe.exe --output-dir dist
python scripts/package-msix.py --version 0.1.2 --arch bundle --input-dir dist --output-dir dist
```

The MSIX version is derived from the release version as a four-part number
(for example `0.1.0` becomes `0.1.0.0`; prerelease suffixes are ignored for the
package identity version). The manifest template is
[`AppxManifest.xml.in`](AppxManifest.xml.in), with tile assets in
[`Assets/`](Assets/).
