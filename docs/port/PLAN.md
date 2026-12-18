# Huss: Tauri + Rust rebuild plan

Branch: `tauri`. Source of truth for behaviour: Huss 1.2.7 on `main`, mapped in
[backend.md](backend.md), [formats-renderer.md](formats-renderer.md) and [app-flow.md](app-flow.md).

## Goal and order
1. **Stable Tauri + Rust Huss** with everything 1.2.7 does for League and Deadlock.
2. **UI/UX rework** (the UI in this phase is a plain functional shell, made to be replaced).
3. **More games**: Genshin Impact, Honkai: Star Rail, Zenless Zone Zero, Wuthering Waves. Planned only, nothing built until 1 and 2 are done.

## Architecture

```
Huss/
  Cargo.toml                 workspace
  crates/
    huss-core/               shared scene model: Model, Skeleton, Mesh, Material, Texture, Clip, Constraint
                             + math, hashes (elf, fnv1a, xxh64, murmur2), settings schema + presets
    huss-league/             League adapter: WAD, modpkg, zip/fantome, bin, skn, skl, anm, tex/dds, mapgeo, game install
    huss-deadlock/           Deadlock adapter: VPK, KV3, glb hero, constraints, maps, live console protocol
    huss-engine/             renderer (wgpu) + character posing, skinning, delta mush, shots, env, particles,
                             post, thumbnail compositor. Builds for wasm32 (WebGPU) and native.
  src-tauri/                 Tauri app: file access, dialogs, ffmpeg encoder, After Effects, s2v, updater,
                             Deadlock live socket, settings store, windows
  ui/                        throwaway HTML/TS shell: panels and controls only; loads huss-engine.wasm
```

**Where things run**
- **Native (src-tauri):** everything that touches the disk, other programs or the network: opening archives and game installs, the Deadlock decode, ffmpeg, After Effects, the Deadlock console, updates, settings.
- **Engine (WASM in the window, WebGPU):** posing, rendering the viewport, and rendering stills, video frames and thumbnails. One engine instance, so the preview and the export are the same pixels. Frames go to the backend as binary IPC, and the backend feeds them to ffmpeg.
- **Parsing runs in the backend** (native, fast, and the skin files never enter the window). Adapters turn game files into a `huss_core::Model`; `huss_core::pack` sends it to the engine as one binary buffer (`load_model` → `Engine.setModel`).
- WebView2 (Chromium 159 here) has WebGPU. Required features: `float32-blendable` (accumulation; falls back to Rgba16Float), `texture-compression-bc` (falls back to CPU BC decode).

**Game adapter interface (built for League + Deadlock now, ready for more games later)**
```rust
trait GameAdapter {
    fn id(&self) -> &'static str;                         // "league", "deadlock", later "genshin", ...
    fn can_open(&self, path: &Path) -> bool;              // mod/archive/folder sniffing
    fn open(&self, path: &Path, ctx: &Ctx) -> Result<SkinPackage>;   // characters/models/forms in it
    fn load_model(&self, pkg: &SkinPackage, id: &str) -> Result<core::Model>;
    fn maps(&self, ctx: &Ctx) -> Vec<MapInfo>;            // optional scenes
    fn load_map(&self, id: &str) -> Result<core::Scene>;
    fn thumbnail_template(&self) -> Option<TemplateRef>;
    fn ae_template(&self) -> Option<AeTemplate>;
}
```
Rules: no League/Deadlock types outside their adapter crate. The renderer and every export only see `huss-core` types. Materials are an enum of shading models (`Painted`, `Pbr`, `BakedGame`, `LayeredSurface`, later `Toon`), so a new look is a new variant plus a WGSL shader, not a rewrite.

## Milestones

| # | Milestone | Done when |
|---|---|---|
| M0 ✅ | Scaffold: workspace, Tauri window, WASM engine boots WebGPU in the webview, IPC round trip, drag-drop path | an empty viewport renders and a dropped file path reaches Rust |
| M1 ✅ | League open: WAD/modpkg/zip/folder, bin skin info, skn, skl, tex/dds; character in bind pose, orbit camera, painted material | a `.fantome` shows its champion with textures |
| M2 ✅ | League animation: anm (compressed, v5, v4, legacy), clip list, timeline, best frame, pose ranking, adjust + joint gizmo | animations match the Electron app frame for frame |
| M3 ✅ | Picture: accumulation renderer (AA, DOF, soft shadows, sky AO), lights, post chain + all tone curves, presets tables, autoexposure, PNG export with trim, settings store + per-skin settings, undo | a PNG with the same settings looks the same as 1.2.7's |
| M4 ✅ | Deadlock heroes: s2v download/run (pinned 21.2), VPK, KV3 parse of the DATA block (replaces text scraping), glb hero, constraints, sway, PBR + room env | Deadlock `.vpk` skins open, pose and export |
| M5 ✅ | Video + League maps: game install, mapgeo, map materials, sky/moods/fog/studio, lens-blurred background, scene light probe, ground probe, shots, motion blur, ffmpeg encoder with resume | an mp4/mov renders and resumes after a cancel |
| M6 ✅ | Deadlock maps: lightmaps, probes, reflections, layered surfaces, particles, pickups | Sandbox/Tutorial scenes match 1.2.7 |
| M7 ✅ | Thumbnail: template model.json, compositor (blend modes, adjustments, LUTs, masks), text with layer effects (font raster), editor interactions, save to Footages | thumbnails match the PSD look |
| M8 🟡 | After Effects + live + shipping: AE checks/send/runner/poll, Deadlock live window + Ctrl+Alt+H, single instance, crash recovery, updater (`latest.json`), NSIS, release script, settings migration | 2.0.0 installer replaces the Electron build via auto-update |
| M9 ✅ | Rust PSD reader (layers, masks, text, effects, adjustments) and native `vmdl_c` decode to drop s2v | no .NET sidecar, PSD read directly |

Status 2026-12-18: all milestones built and merged on `tauri`. Open items:
- M6: done (layered surfaces with normal maps, pickups and effects, minimap fog, kept conversions). The Deadlock minimap is almost all fog, as in 1.2.7 (FogExp2 at the top camera's 50000 units); not compared side by side with a 1.2.7 render.
- M8: no updater signing key yet (updates switched off until one exists; steps in RELEASING.md). 1.2.7 settings are imported once on the first start (migrate.rs; checked read-only against this PC's data). The 1.x to 2.x path is built (latest.yml checked with 1.2.6's own electron-updater parser; NSIS hooks put 2.x into 1.x's folder, remove Electron's files and uninstall entry, fix shortcuts) and the hooks were run against scratch folders and keys, but a real end-to-end update (1.2.x clicking "Restart to update" into a real 2.0 installer) has not been run yet: do it from the pre-release (RELEASING.md, "The first 2.0 release"). The real After Effects handoff was tested by the user on 2026-12-18 and works.
- M9: done. All 159 game hero models and the maps decode natively (3 to 7 times faster than s2v, output matches it). s2v is only a fallback, plus it still exports the powerup/sewer/particle models and one sprite-sheet texture during map prep; nothing in 2.0 reads those models.
- Untested by a person: a real Explorer drag-and-drop (the drop handler itself was tested), the Ctrl+Alt+H hotkey in game, a 1080p video export speed in the app.

M9 is the last "everything in Rust" step. Until then s2v (the .NET Source 2 decoder) stays an external tool, as it is today, and thumbnails use the bundled model.json when no PSD reader is available.

## How parity is checked
- Format crates get tests against real files from a local skin folder (not committed): vertex/bone/key counts and sample values compared with the JS parsers' output (dumped once via a small Node script on `main`).
- Render parity: same skin + settings exported from 1.2.7 and from the new build, compared side by side (and by pixel diff for stills).

## Phase 3: more games (planning only)
Genshin Impact, Honkai: Star Rail, Zenless Zone Zero, Wuthering Waves. Each becomes a `GameAdapter` crate. What it will need, to work out then:
- **Input:** these games ship encrypted/proprietary asset bundles (Unity for the HoYoverse three, Unreal for Wuthering Waves), and mods are usually distributed as extracted meshes and textures (e.g. 3DMigoto-style buffers) or community model exports. The adapter will read the formats creators actually share, rather than the game files themselves.
- **Shading:** anime toon shading: ramp textures, light maps, face SDF shadow maps, outlines (inverted hull), rim light. Added as a `Toon` material model in the engine.
- **Templates:** each game gets its own thumbnail and After Effects template, same as Deadlock did.
