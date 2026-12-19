# Releasing Huss 2.x

How a release is made, how 1.x (Electron) copies move to 2.x by themselves, and what to do before the first one.
All commands are PowerShell, run from the repo root on the `tauri` branch.

## What a release holds

`node scripts/release-tauri.js` builds the NSIS installer and writes `dist/<version>/`:

| File | Read by |
|---|---|
| `Huss-Setup-<v>.exe` | people downloading it, and both updaters |
| `Huss-Setup-<v>.exe.sig` | the signature of the installer (minisign, made by `cargo tauri build`) |
| `latest.json` | 2.x copies (tauri-plugin-updater; checks the signature against `plugins.updater.pubkey`) |
| `latest.yml` | 1.x copies (electron-updater 6.8; checks the installer's sha512 and size) |
| `notes.md`, `publish.cmd` | the release notes and the `gh release create` command |

Both updaters only ever look at the release GitHub marks **Latest** (`/releases/latest`). A pre-release is never
offered to anyone, which is how 2.0 can be tried before 1.x users get it.

## Step 1 (one time): make the update signing key

Without it, 2.x builds have updates switched off (the app logs `update: no updater public key in tauri.conf.json;
updates are off` to `%APPDATA%\SkinShot Studio\crash.log` and carries on), and the release script refuses to build
anything but `--dry`.

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.tauri" | Out-Null
cargo tauri signer generate -w "$env:USERPROFILE\.tauri\huss.key"
```

It asks for a password (use one, and keep it). It writes two files:

- `%USERPROFILE%\.tauri\huss.key` : the **private** key. Never commit it, never paste it anywhere public.
- `%USERPROFILE%\.tauri\huss.key.pub` : the **public** key, one line of base64.

Back up the private key and its password now (a password manager plus a second drive). If either is lost, installed
2.x copies can never update again: they only accept installers signed by this key, and the only way out would be
asking every user to download a new installer by hand.

## Step 2 (one time): put the public key in the app

Paste the text of `huss.key.pub` into `src-tauri/tauri.conf.json`:

```json
"plugins": {
  "updater": {
    "pubkey": "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IC4uLgpSV1Q...",
```

(the whole line from the .pub file, nothing added). Commit it. Every build from then on checks updates against it.

## Step 3 (every release): set the key for the build

In the PowerShell window the release is built from:

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$env:USERPROFILE\.tauri\huss.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '<the password from step 1>'
```

`TAURI_SIGNING_PRIVATE_KEY` may also be the path of the key file. These only live in that window; close it after.

## Step 4 (every release): version and notes

1. Raise `"version"` in `src-tauri/tauri.conf.json` **and** `version` under `[workspace.package]` in `Cargo.toml`
   (same value, e.g. `2.0.0`). A version with a `-` (`2.0.0-beta.1`) is always published as a pre-release.
2. Add an entry for that version at the top of the changelog (`ui/changelog.json` once the new UI has one, else
   `public/changelog.json`): `{ "version": "2.0.0", "items": ["...", "..."] }`. Its items become the release notes.
3. Commit, and push the `tauri` branch.

## Step 5: build and publish

```powershell
node scripts/release-tauri.js                          # build + sign, prints the gh command
node scripts/release-tauri.js --publish --prerelease   # build + sign + publish as a pre-release
node scripts/release-tauri.js --publish                # build + sign + publish as Latest (everyone updates)
node scripts/release-tauri.js --dry                    # unsigned installer only, nothing for the updaters
```

- Needs the GitHub CLI (`gh auth status` signed in to an account that can publish to `oldeeey/Huss`).
- The release is tagged on the branch you are on (`git rev-parse --abbrev-ref HEAD`); set
  `$env:HUSS_RELEASE_BRANCH = 'tauri'` to be sure.
- NSIS dislikes long paths: `$env:HUSS_TARGET_DIR = 'C:\hussb'` builds the app somewhere short. The engine (wasm) is
  always built in the repo's own `target`, where `scripts/build-engine.ps1` reads it back.
- A release build takes several GB in `target\release`; delete it afterwards if the disk is tight.

## The first 2.0 release

1. Steps 1 to 4 with version `2.0.0`.
2. `node scripts/release-tauri.js --publish --prerelease` on the `tauri` branch. 1.x and 2.x copies ignore it.
3. Try it before anyone gets it:
   - **Fresh install**: download `Huss-Setup-2.0.0.exe` from the pre-release on a PC without Huss.
   - **The 1.x to 2.x update, for real**: on a PC with 1.2.x installed, serve the release folder and point 1.x at it
     (1.x reads `SKINSHOT_UPDATE_URL` as a generic update feed):
     ```powershell
     npx http-server dist\2.0.0 -p 8765        # in one window
     $env:SKINSHOT_UPDATE_URL = 'http://127.0.0.1:8765/'
     & "<1.x folder>\Huss.exe"                   # in another; wait for "Restart to update", click it
     ```
     Expect: 1.x closes, 2.0 starts again in the same folder, the desktop and Start menu "Huss" shortcuts open 2.0,
     Settings > Apps lists one Huss (2.0.0), and the folder has no Electron files left (`resources\`, `locales\`,
     `*.pak`, `Uninstall Huss.exe`). 2.0 shows 1.x's last skin, settings, per-skin looks, thumbnail edits and
     After Effects forms (imported once from 1.x's localStorage; `crash.log` says how many keys).
   - **2.x to 2.x**: install 2.0, then build 2.0.1 the same way. Change the `url` in its `latest.json` to
     `http://127.0.0.1:8765/Huss-Setup-2.0.1.exe`, serve `dist\2.0.1` the same way, and start 2.0 with
     `$env:SKINSHOT_UPDATE_URL = 'http://127.0.0.1:8765/latest.json'`. Plain http is accepted from 127.0.0.1 and
     localhost only, and the signature is checked as always.
4. Promote it: `gh release edit v2.0.0 -R oldeeey/Huss --prerelease=false --latest`.
   1.x copies pick it up within 4 hours or on their next start, download it quietly, show "Restart to update",
   and put it in when clicked or when they close.
5. If something is wrong after promoting: `gh release edit v2.0.0 -R oldeeey/Huss --prerelease` makes 1.2.7 Latest
   again, so no more 1.x copies move. Copies already on 2.0 stay there until a fixed 2.0.1 is published as Latest.

Later 2.x releases keep shipping `latest.yml` too, so a 1.x copy that was offline for months still jumps straight to
the newest 2.x.

## How the 1.x to 2.x move works

- 1.x's updater reads `latest.yml` from the Latest release, checks the installer's sha512, and runs it as
  `Huss-Setup-2.0.0.exe --updated /S [--force-run] "/D=<1.x folder>"` (`--force-run` when "Restart to update" was
  clicked). The installer is not Authenticode-signed; 1.x does not check that (no `publisherName` in its
  `app-update.yml`), but a hand download shows a SmartScreen warning.
- Node quotes the `/D=` argument when the folder has a space, and NSIS then ignores it. The installer hooks
  (`src-tauri/nsis/hooks.nsh`) find 1.x's folder in its own registry key (`HKCU\Software\f03b3876-...`, electron-
  builder's id for `com.oldeeey.huss`) and install 2.x there when `--updated` is given and 2.x is not installed yet.
- After the files are in, the hooks delete Electron's files from that folder (2.x's `huss.exe` replaces `Huss.exe`),
  remove 1.x's uninstall entry and registry key, point any shortcut still aimed at the old `Huss.exe` (desktop,
  Start menu, taskbar pin) at 2.x with its icon and folder, and start 2.x when `--force-run` was given. Files the
  user put in the folder stay. An update adds no shortcuts, so one the user removed or moved does not come back.
- Installed by hand with 1.x on the PC: the folder page starts at 1.x's folder, so shortcuts kept anywhere still work.
  With another folder picked, the hooks remove the old 1.x files and entry there. If 1.x is running at that moment its
  folder is left alone.
- On its first start 2.x copies 1.x's localStorage (`%APPDATA%\SkinShot Studio\Local Storage\leveldb`) to a temp
  folder, imports the `skinshot.*` keys it does not have yet into `%APPDATA%\SkinShot Studio\settings\`, and records
  `migrated127` so it never runs again (`src-tauri/src/migrate.rs`).

## What the installer needs and leaves

- WebView2: Windows 11 and up to date Windows 10 have it. Without it the installer downloads Microsoft's bootstrapper
  and runs it quietly (Tauri's default), so that PC has to be online. Nothing else is needed: the Visual C++ runtime
  is linked into the exe.
- ffmpeg is not shipped. Huss looks for it on PATH, in winget's links folder, in `C:\ffmpeg\bin` and in
  `C:\Program Files\ffmpeg\bin`, and says `winget install ffmpeg` when a video is exported without it.
- Source 2 Viewer is not shipped. It is only fetched (68 MB, once) for a Deadlock file Huss's own reader can't do.
- Uninstalling keeps the settings. With "Delete the application data" ticked it also removes Huss's settings and caches
  in `%APPDATA%\SkinShot Studio` and `%LOCALAPPDATA%\SkinShot Studio`, but never `Templates\` or `exports\`.

## Trying the installer without touching an installed Huss

Never run a test build of the real installer on a PC whose Huss you want to keep: it replaces 1.x. Build a copy with
another identity through `cargo tauri build --config <overlay>`: its own `productName`, `mainBinaryName`, `identifier`
and `bundle.publisher`, and an `installerHooks` file that defines `HUSS_OLD_GUID`, `HUSS_OLD_UNINSTKEY`, `HUSS_OLD_KEY`,
`HUSS_DESKTOP`, `HUSS_STARTMENU`, `HUSS_TASKBAR`, `HUSS_DATA_ROAMING` and `HUSS_DATA_LOCAL` as scratch places before it
includes `${TAURIDIR}\nsis\hooks.nsh`. Check the generated `target\release\nsis\x64\installer.nsi` before running it.
