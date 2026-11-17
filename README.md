# Nolvus Releases (private)

Release files only. The Nolvus site (nolvusaddons.vercel.app) reads this repo's GitHub Releases
with a read-only token and hands signed download links to the launcher. Don't commit builds to the
branch; attach them to Releases.

## Addon releases
- Tag: `v<version>` (example `v2.0.2`).
- Files, per game (`retail` or `forever`), both required:
  - `Nolvus_Guides-<game>-<version>.zip` (the addon zip)
  - `Nolvus_Guides-<game>-<version>.zip.sig` (made by `scripts/sign-release.mjs` in Nolvus_Access with the offline package key)
- One release can hold both games. A zip without its `.sig` is ignored, and the launcher refuses unsigned files.

## Launcher releases
- Tag: `launcher-v<version>` (example `launcher-v0.1.0`).
- Files: the installer `*-setup.exe` (example `Nolvus Launcher_0.1.0_x64-setup.exe`) and its Tauri updater signature `*-setup.exe.sig`.

## Who gets what
- Normal release: everyone who can download.
- **Pre-release** = tester build: only the Tester rank and admins see it.
- Drafts are never shown.

The site looks at the 20 newest releases and picks the newest matching files for each game.
