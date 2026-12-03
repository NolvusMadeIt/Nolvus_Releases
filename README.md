# Nolvus Launcher (Tauri 2, Windows)

## Why Tauri and not WPF
- **Smallest install:** about 6 MB exe (+160 KB WebView2Loader.dll). Uses the WebView2 that ships with Windows 10/11.
  A self-contained WPF app is ~60-150 MB, or needs testers to install the .NET Desktop Runtime.
- **Security:** Rust backend (memory-safe), the UI can only call the 15 commands in `src/main.rs`
  (capabilities file allows nothing else), strict CSP, no Node in the app.
- **Auto-update built in:** Tauri's updater refuses any launcher update not signed with the launcher's
  Ed25519 updater key. WPF would need a third-party updater (Velopack/Squirrel).

## What it does
| Feature | Where |
|---|---|
| Discord login: system browser, loopback `127.0.0.1:<random port>`, PKCE S256, state check | `src/auth.rs` |
| Session token encrypted with Windows DPAPI (current user) in `%APPDATA%\NolvusLauncher\session.bin` | `src/secure_store.rs` |
| Finds WoW: Blizzard registry key, Battle.net `product.db`, common folders; `_retail_` and `_forever_`; manual override in Settings | `src/wow.rs` |
| Update: signature (game+version+SHA-256, Ed25519) checked **before** download is trusted; bytes must match the signed hash; zip may only contain `Nolvus_*` folders (no `..`); file-by-file install with no backup copies; a failed write is undone from memory; modules install, update and remove per folder (remove deletes the folder, no backup) | `src/install.rs` |
| Reload vs Restart: restart if the update adds new files or changes a `.toc`; otherwise `/reload`; nothing if WoW is closed | `src/install.rs` |
| Unlock codes written to `WTF\Account\*\SavedVariables\Nolvus_Guides.lua` (`NolvusLauncherCodes`), **only when WoW is not running** | `src/savedvars.rs` |
| Play: starts the exe you pick in Settings (it never starts anything by itself) | `src/main.rs` |

## Built here
`staging/launcher/bin/nolvus-launcher.exe` + `WebView2Loader.dll` (keep them together). This test build was
cross-compiled on Linux (windows-gnu, zig linker). It points at `https://REPLACE_APP_URL` and has a DEV package
key, so it can't sign in or install until it is rebuilt with the real values.

## Real build (Windows)
1. Set the values in `src-tauri/src/config.rs` (or env vars at build time):
   `NOLVUS_API_BASE=https://<your site>` and `NOLVUS_PACKAGE_PUBKEY=<launcher public key hex>`.
2. In `src-tauri/tauri.conf.json` set `plugins.updater.endpoints` to `https://<your site>/api/launcher/update?...`
   and `plugins.updater.pubkey` to the output of `npx tauri signer generate -w %USERPROFILE%\.tauri\nolvus.key`.
3. Needs Rust (installed) plus **Visual Studio Build Tools (C++ workload)** for the official MSVC target.
4. `npm i -D @tauri-apps/cli@2` then, with `TAURI_SIGNING_PRIVATE_KEY` set to the updater key:
   `npx tauri build` → `src-tauri\target\release\bundle\nsis\Nolvus Launcher_0.1.0_x64-setup.exe` + `.sig`.
5. Publish: GitHub release `launcher-v0.1.0` in the releases repo with the setup exe and its `.sig`.

Without Build Tools you can repeat the Linux cross-build: `cargo zigbuild --release --target x86_64-pc-windows-gnu`
(needs zig and a windres shim, see `../NOTES-build.md`); that gives the exe but not the installer.
