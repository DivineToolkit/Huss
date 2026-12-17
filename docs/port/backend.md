# Port spec: Node/Electron backend → Rust

Source of truth: Huss 1.2.7 (`main` branch). Mapped from main.js, preload.js, server.js, game.js, archive.js, encoder.js, kv3.js, s2v.js, deadlock.js, deadlocklive.js, thumbtemplate.js, localpaths.js, scripts/*.

## Architecture today
`main.js` starts `server.js` on `127.0.0.1:47815` (random port if busy) and the window loads `http://127.0.0.1:<port>/`. UI = fetch `/api/*` + a small `window.native` preload bridge. All frontend `localStorage` keys are `skinshot.*` and tied to that origin.

Rust plan: Tauri commands/events replace `window.native`; a custom URI protocol (`huss://`) or Tauri commands replace `/api/*`. Settings migrate once from the old origin (or are dropped, since the UI is being redone).

## 1. `window.native` (→ Tauri commands/events)
| API | Behaviour |
|---|---|
| pickFolder / pickFile | dialogs; file filter: modpkg, fantome, zip, client, wad, vpk |
| savePng(name, bytes) | save dialog (default last dir or Pictures), remembers dir |
| pickExportFolder / writePng(dir,name,bytes) | dir must equal chosen exportDir; name sanitised to `[a-z0-9._-]`; never overwrite (`-2`, `-3`…) |
| pickSave(name, ext mov/mp4) | returns path only (default Videos) |
| showFile(path) | reveal in Explorer |
| status() | `{version, ae:{found,name}, template:{found,path}, ffmpeg, video: aeFound&&templateFound}` |
| titleBar({color,symbol}) | recolours native caption buttons (titleBarOverlay, 36px) |
| update.get/install/onState | `idle|downloading|ready`, version, percent |
| ae.info/check/saveThumbnail/pickClip/prepare/write/send/result/open/show | see §5 After Effects |
| live.open/call/copyLaunch/onTop/fit/onState/onToast | floating 360×520 always-on-top window (min 320×360); see §6 |
| pathOf(File) | dropped-file path → use Tauri drag-drop event |

Session state: `lastSaveDir`, `exportDir`, `aeDir`, `aeGame`.

## 2. HTTP routes (→ commands / protocol)
All guarded: Host must be `127.0.0.1:<port>`/`localhost:<port>`, Origin likewise. Errors `{error}`.

| Route | Notes |
|---|---|
| GET /api/scan?path | Deadlock skin → `deadlock.prepare()`; archive → `{root, archive:true, files:[{p,s,h?,w?}]}` (max 2 archives open, LRU); folder → recursive, ≤60 000 files, exts `.skn .skl .anm .tex .dds .bin .png .jpg .jpeg .webp .json`, adds to openRoots |
| GET /api/dl/decoder | s2v download state (polled 500 ms during open) |
| GET /api/dl/maps, /api/dl/map?name | Deadlock map prep (§6) |
| GET /api/dl/c/<rel>, /api/dl/file?cache&p | cached Deadlock files, must stay inside CACHE, ext glb/png/jpg/exr/bin/json |
| GET /api/file?root&p | archive entry (`#` name or asset ext) or folder file (root in openRoots, no traversal) |
| POST /api/export?name | browser fallback PNG writer (≤400 MB, PNG magic) |
| GET /api/game?path | League install + maps |
| GET /api/game/file?map&p | p = 16-hex hash or `^(data|assets)/[a-z0-9_./-]+\.(mapgeo|bin|tex|dds)$` from `<map>.wad.client` |
| GET /api/ability-icons?c&sc&root, /api/champions, /api/champion-icons, /api/game/champion-icon?c | League icons (base64 .tex) |
| GET /api/video/check; POST /api/video/start, /frame, /end | ffmpeg encoder (§5) |
| GET /api/thumb/template?game, /api/thumb/file/<name>, /api/thumb/font?name | thumbnail template (§3 PSD) |

## 3. Formats
**xxh64**: seed 0 over lowercased UTF-8 path; hex = 16 lowercase digits.

**WAD (`RW`)**: byte 2 = major. v1 TOC@12, 24-byte entries; v2 TOC@104, 32 B; v3+ TOC@272, 32 B. Count = u32 at tocOffset-4. Entry: +0 u64 hash, +8 u32 offset, +12 u32 csize, +16 u32 usize, +20 u8 (low nibble type, high nibble subchunk count), +22 u16 first subchunk (32-byte entries). Types: 0 raw, 1 gzip, 2 link (unsupported, falls to zstd), 3 zstd (if fails and csize==usize return raw), 4 zstd subchunked. Subchunk TOC rows 16 B: u32 csize, u32 usize, u64 checksum; row index `(first+k)`; csize==usize → copy. Finding the TOC: entry `hashHex(gamePath+'.subchunktoc')` where gamePath from `/Game/(DATA/.+?\.wad)(\.client)?$` lowercased; else heuristic: candidates (type≠4, usize%16==0, 16 B–64 MB, ≤400) decoded and tested against ≤12 sample type-4 entries whose subchunk sums must equal csize/usize; cache per WAD. Without TOC, type 4 = single zstd stream. Listing: `{p:"<wad>#<hash>", h, s:usize, w}`.

**.modpkg**: magic `_modpkg_`, u32 version, u32 sigSize, u32 chunkCount, skip sig. Layers: u32 n × (u32 len, utf8 name, skip 4). Paths: u32 n × NUL strings. Wads: u32 n × NUL strings. Align 8. chunkCount × 61-byte records: +8 u64 offset, +16 u8 compression (1 zstd), +17 u64 csize, +25 u64 usize, +49 u32 pathIdx, +53 u32 layerIdx, +57 u32 wadIdx. Skip `_meta_/`. Name `<wad>/<path>` (fallback wads[0] or `mod.wad.client`). Duplicates: `base` layer wins, keep first-seen order.

**zip/.fantome**: EOCD in last 65 557 B, central dir 46 B headers, local 30 B; methods 0/8; no zip64; `\`→`/`. Inner `*.wad(.client)` inflated into memory and listed as `<wadBasename>#<hash>`.

**On-disk WAD**: ranged reads, handle kept open; `has(hash)`, `get(hash)`.

**KV3 text** (kv3.js): `<!-- -->` header, `//` `/* */` comments, `"""multi"""`, escaped strings, bare keys `[A-Za-z0-9_.]`, optional `=` and commas, `type:"x"` → string, true/false/null/numbers, other bare words → string.

**VPK dir**: magic `0x55aa1234`, version, treeSize; header 28 (v2) else 12. Tree ext → dir → name (NUL strings, empty terminates level); per file 18 B meta, preload size = u16 at +4, skip it. Dir `" "` = root. Paths only.

**EXR size**: find `dataWindow` in first 4 KB, skip `"dataWindow\0box2i\0"` + 4, read 4×i32 → w=x1-x0+1, h=y1-y0+1.

**f32→f16**: truncating, subnormal → ±0, overflow → 0x7bff (don't use rounding `half`).

**PSD thumbnail template** (ag-psd): PSD at `TEMPLATES\Spotlight Template\Spotlight Template.psd` / `TEMPLATES\Deadlock Template\Deadlock Thumbnail Template.psd`; cache key sha1(`path|size|mtimeMs|2`)[0:12] under `%LOCALAPPDATA%\SkinShot Studio\thumb\<game>\<key>\`; fallback bundled `templates/thumbnail[-deadlock]/model.json`. Model layers `{id:'L<n>', name, hidden, opacity, blend, clip, mask?{file,x,y,w,h,outside}}`, kinds: group, hue, levels, curves, balance, adjust-unsupported, text (text, transform, font, size, caps, tracking, colour, justify, effects, ref PNG), smart/fill/pixel (PNG cropped to doc). Effects kept: dropShadow, innerShadow, outerGlow, innerGlow, solidFill, gradientOverlay, stroke. Curves → 256 LUT via natural cubic spline. Masks grey RGB, alpha 255. `bundle()` copies extraction into app `templates/`. Fonts: normalise name to `[a-z0-9]`, search `templates/fonts`, `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, `%WINDIR%\Fonts`; stem equals or ends with name, shortest wins; retry without trailing `regular`.
**Decision for Rust:** phase 1 uses the bundled model.json; a Rust PSD reader (layers, masks, text, effects, adjustments) is a later task.

**League install** (game.js): hint → `SKINSHOT_GAME_DIR` → `%ProgramData%\Riot Games\Metadata\league_of_legends.live\league_of_legends.live.product_settings.yaml` (`product_install_full_path`) → drives C–G × `\Riot Games\League of Legends`, `\Games\Riot Games\League of Legends`, `\Program Files\Riot Games\League of Legends`; valid if it or ≤6 parents contains `Game\DATA\FINAL\Maps\Shipping`. Maps: `map\d+.wad.client` except map22; variants `base, base_srx, bloom, arcade` + `[A-Za-z0-9_]{3,40}` tokens from `data/maps/shipping/<map>/<map>.bin`, kept if `.mapgeo` and `.materials.bin` both exist under `data/maps/mapgeometry/<map>/`. Champion icon in `Champions\<c>.wad.client`: `assets/characters/<c>/hud/<c>{_square.tex,_square_0.tex,_square.dds,_square_0.dds}`. Ability slot: basename contains champ, not `buff|debuff|cancel|64$|quest`, suffix `^_?(q|w|e|r|p|passive)([12])?$`, rank digit+len/100 lowest wins; icons from `/icons2d/` dds paths in `data/characters/<c>/<c>.bin`, prefer .tex. Champions list from `ChampionData.lua` (Ability Bar `_wiki`), skip `ruby_ tft pet slime strawberry kingporo annietibbers`.

## 4. Paths
- Config: `%APPDATA%\SkinShot Studio\` (crash.log, deadlock-live.json). Templates root: `SKINSHOT_TEMPLATES` → `paths.json.templates` → `%APPDATA%\SkinShot Studio\Templates`.
- AE League: `TEMPLATES\Spotlight Template\{Footages\, Spotlight Template.aep}`, `TEMPLATES\Tools\Ability Bar\Ability Bar.jsx`. AE Deadlock: `TEMPLATES\Deadlock Template\{Footages\, Deadlock Source.aep}` + shipped `ae\Deadlock Loader.jsx`.
- Skin folder: `Footages\<safeName>\{<name>.aep, Videos\Intro.mov|Outro.mov, Icons\Q/W/E/R/Passive.png, SkinShot\{skinshot.json, Load into After Effects.jsx, SkinShot log.txt}, Thumbnail.png}`; safeName replaces `\/:*?"<>|` with space, collapses whitespace, ≤80 chars.
- Video resume: `%LOCALAPPDATA%\SkinShot Studio\resume\<sha1(lower(out))[0:16]>\` (seg files, pieces.json, pieces.txt), pruned after 7 days.
- s2v: `%LOCALAPPDATA%\SkinShot Studio\tools\s2v-21.2\Source2Viewer-CLI.exe`. Deadlock cache: `%LOCALAPPDATA%\SkinShot Studio\deadlock\{<key>, maps\<name>, assets}`.

## 5. External processes
**ffmpeg** discovery: `SKINSHOT_FFMPEG`, PATH, `%LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe`, `C:\ffmpeg\bin`, `C:\Program Files\ffmpeg\bin`; first with `-version` exit 0 in 8 s, cached.
- mp4: `-vf premultiply=inplace=1,vflip,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p -c:v libx264 -preset slow -crf 14 -color_primaries bt709 -color_trc bt709 -colorspace bt709 -movflags +faststart`
- mov: `-vf vflip -c:v prores_ks -profile:v 4444 -pix_fmt yuva444p10le -vendor apl0 -qscale:v 9`
- edit: `-vf premultiply=inplace=1,vflip,scale=out_color_matrix=bt709:out_range=tv,format=yuv422p10le -c:v prores_ks -profile:v 2 -vendor apl0` + bt709 flags
- Segments of 120 frames: `ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt rgba -s WxH -r FPS -i pipe:0 <args minus faststart> seg_NNNNN.ext`; frames bottom-up RGBA; backpressure (frame call returns after write drains); keep last 4000 chars stderr; pieces.json `{key,file,segments,frames}`; resume when key `key|file|format|w|h|fps` matches → resumeFrom=segments×120. w,h even 16–8192, fps 1–240. Idle job >2 min killed. Join: `-f concat -safe 0 -i pieces.txt -c copy [+faststart]`, lines `file '<path / , ' as '\''>'`.
- Deadlock image uses (texture shrink to 1024 lanczos, EXR→float, PNG→rgba) → replace with `image`/`exr` crates.

**Source2Viewer-CLI 21.2**: `https://github.com/ValveResourceFormat/ValveResourceFormat/releases/download/21.2/cli-windows-x64.zip`, sha256 `baf2c34a5d6a7b8424a9f67444823871bdf585f3a3be8d1bd1c2e92974da41ba`, UA `Huss`; one download at a time; status downloading%/installing/idle/error. Run hidden, timeout 300 s, error = last 3 lines.

**After Effects**: `C:\Program Files\Adobe\Adobe After Effects*\Support Files\AfterFX.exe` (newest). Running/ready/unsaved/hung via window title (`Adobe After Effects… - x`, `*` = unsaved) → use windows-rs EnumWindows + IsHungAppWindow. ae-check: stop if Footages/.aep/Ability Bar or loader/ffmpeg missing or <2 GB free; warn <6 GB, AE missing, not responding, unsaved; info AE closed / sent before. ae-send writes runner jsx (League main.js:340-373, Deadlock `deadlockRunner` :382 — copy exactly, CRLF, JSON paths with `/`) that writes `SkinShot log.txt` (`working` / `ok\n` / `error\n`) and calls `AbilityBar.loadSkinShot(dir)` (ABILITYBAR_HEADLESS) or `SkinShotDeadlock.load(dir)`. Deliver: copy to `%TEMP%\SkinShot Studio\load-<ts>.jsx`; `AfterFX.exe -s "$.evalFile(new File('<path / , ' as \x27>'))"` passed via `raw_arg`, no inner double quotes; start AE first if closed (detached); poll 1.5 s for ready (+4 s settle if just started), re-run every 8 s until log exists, give up 300 s/60 s.

**All children**: `CREATE_NO_WINDOW`.

## 6. Deadlock
**Game**: Steam roots (`%ProgramFiles(x86)%\Steam`, `C:\Program Files (x86)\Steam`, `C:\Program Files\Steam`, + `libraryfolders.vdf` paths, + drives C–H × `\SteamLibrary`, `\Steam`, `\Games\Steam`); valid when `steamapps\common\Deadlock\game\citadel\gameinfo.gi`. Hero names: `resource\localization\citadel_gc_hero_names\citadel_gc_hero_names_english.txt`, `"hero_([a-z0-9_]+):n"\s+"([^"]+)"`, skip `_search/_sort`.

**Skin `prepare`**: input .vpk or zip containing one (close zip handle!). Key sha1(`lower(path)|size|mtimeMs`)[0:16]. Heroes: `^models/heroes(?:_[a-z]+)?/([^/]+)/([^/]+)\.vmdl_c$` with dir == name or starts `name_`. Export: `-i <vpk> -f <vmdl> -o <cache>\<hero> --gltf_export_format glb --gltf_export_materials --gltf_textures_adapt --gltf_export_animations --game <citadel> -q`, flatten, rename first non-`_physics` glb to `<hero>.glb`. Default meshes from `-b DATA` dump: `m_refMeshGroupMasks`, `m_refLODGroupMasks`, `m_nDefaultMeshGroupMask` (u64), keep LOD bit 1, visible = mask & default ≠ 0, null if all visible. Bone constraints from DATA: `COrientConstraint`/`CPointConstraint`, `m_nBoneHash` as u32, name, weight, isAttachment, qOffset, vOffset; skip attachment targets; slaves weight >0.99. → parse with the KV3 parser instead of text scraping. Returns `{root, cache, game:'deadlock', name, models:[{hero,label,glb,meshVisible,constraints}]}`.

**Maps** (`hero_testing` Sandbox, `new_player_basics` Tutorial): geometry glb export (`--threads 8`, 15 min), lightmaps (`directional_irradiance_sh2_dc`, `_sh2_lum`, `direct_light_shadows`, `env_light_probe_volume_atlas`, `_dlshd` decompiled; probes packed to RGBA f16 x→y→slice `probes.bin` + json; shadows RGBA8 `probe_shadows.bin`), entities (`default_ents.vents_c -d`, `====N====` blocks of `key value` → probeVolumes, lights, things, sky, reflections), env (`env_cubemap_array` → `cube_NN.bin` f16 alpha 1; sky texture from sky material `"SkyTexture"` scaled 2048×1024), material textures (glb JSON chunk `materials[].extras.vmat.TextureParams` *.vtex, batches of 100, pak01 then map vpk, shrink 1024), assets (powerup_01, sewer_beast glbs; .vpcf BFS from `particles/environment/powerup_spawner_ambient.vpcf` + map info_particle_system → KV3 JSON). Per-part cache tags `tag|version`.

**Live** (deadlocklive.js): TCP 127.0.0.1:29090, 2 s connect, nodelay. Launch opts `-dev -insecure -console -condebug -netconport 29090`; process check needs those flags (use sysinfo). execute: `echo SS_BEGIN_<t>\n<cmd>\necho SS_END_<t>\n`, collect between markers (allow `[tag]` prefix/quotes), 3.5 s timeout, error regex `Unknown command:|Can't use cheat|Cannot change replicated|cheats are not enabled|requires sv_cheats|not allowed to run|Version Mismatch`. Batch `a; b` ≤200 chars/line. apply → set, read back, ±0.005. Numbers 6 dp. Actions: state, log, connect, disconnect, hideHud, showHud, hideBars, showBars, showTesting, hideTesting, removeBots, preset(far|showcase), applyCamera, applyAim, mode(0|1|2), resetCamera, restore (cvars + presets: deadlocklive.js:13-43). connect saves original cvars per pid to deadlock-live.json. Global hotkey Ctrl+Alt+H → showHud while connected.

## 7. Window / update / packaging
- 1680×980, min 1100×640, bg `#0b0912`, custom 36 px title bar with native caption buttons → Tauri `decorations:false` + own buttons + drag region. No menu, F12 devtools, external links to browser, block navigation, single instance, id `com.oldeeey.huss`.
- Page crash → stop encodes, reload with `?recovered=`; quit → unregister hotkeys, close socket, stop encodes.
- Updater: GitHub releases, check 5 s after start then every 4 h, auto download, install over running copy → `tauri-plugin-updater` (signed `latest.json`; release script changes).
- NSIS x64 per-user, custom install dir, shortcuts. Release: changelog[0].version must match; build from short path; `gh release create`.

## 8. Crates
zstd, flate2, zip, xxhash-rust, sha1/sha2, reqwest, tokio, sysinfo, windows-rs, image, exr, tauri-plugin-{dialog,updater,single-instance,global-shortcut,opener,clipboard-manager}.
