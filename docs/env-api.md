# Backgrounds: maps, studios, moods (W1)

The renderer draws the background (`crates/huss-engine/src/env/`) into the env targets, lens-blurs it and
composites it under the character with the same tone and grade (1.2.7 env.js + the environment parts of cine.js and
video.js). The character always stands at the origin; the map is moved and turned around them.

## Units

- League maps: scene units = game units (1.2.7's mirrored x).
- Deadlock maps: scene = map file metres x 75. Game inches to scene: `scene x = game y * 1.905`,
  `scene z = game x * 1.905` (1.905 = 0.0254 x 75). `ui/scene.js` has `ctx.scene.gameSpot(x, z)` for the reverse.

## Backend (src-tauri/src/scene.rs, league.rs)

| Command | Returns |
| --- | --- |
| `load_map { id, compressed, extras }` | League map, `huss_core::scene` bytes (existing) |
| `deadlock_map_scene { name, near?: [gx, gy], compressed?, detail? }` | Deadlock map scene bytes; makes the baked light too and keeps it |
| `deadlock_map_light { name, near?, detail? }` | `huss_core::baked` bytes ("HUSB"), empty when the map has no lightmaps (Sandbox) |

`near` is the shot's spot in game units: the reflection cubemap and the live lamps are picked around it.
`detail` is settings.video.mapDetail (`light` / `balanced` / `full`): texture caps 512/256, 1024/512, 4096 and
lightmap caps 2048, 4096, 8192.

Big payloads also come by `fetch()` from the `huss-scene` URI scheme (same bytes, no invoke bridge; measured
~180 MB/s in a debug build: 290 MB in 1.6 s). Build the URL with
`__TAURI__.core.convertFileSrc(path, 'huss-scene')` (on Windows `http://huss-scene.localhost/<path>`):

- `league/<map id>?compressed=1`
- `deadlock/<name>?part=scene|light&near=gx,gy&compressed=1&detail=balanced`

Errors answer 500 with the message as text. Progress: `huss://map-progress` events.

Conversion (`huss_deadlock::map_scene`): the 1.2.7 cache (`maps.rs prepare_map`, unchanged layout) -> glb nodes with
the teleporter doors opened, helper surfaces dropped, positions x75, normals, lightmap UV channel, vertex colours,
game materials (shading, alpha, tint, roughness/metal map, self-illum glow; layered `environment_*` shaders as layer 1
with its tint); textures capped and BC1/BC3-encoded with mips (RGBA8 when the GPU has no BC). Baked light: dc EXR
(streamed, box-shrunk, Rgb9e5), lum and shadow PNGs (streamed, RGBA8), probe grid + shadows, 16 probe volumes, the
moon, live lamps, the reflection panorama with mips + its SH, the sky panorama.

## Engine (web_env.rs)

| Call | What |
| --- | --- |
| `setScene(bytes)` | puts a map up (League or Deadlock, read from the scene); returns `{ id, name, game, typicalY, view }` |
| `setBakedLight(bytes \| null)` | the Deadlock map's baked light (null = lit by the mood's sun and sky) |
| `setStudio(key)` | studio backdrop: `select amber sapphire occult ember smoke` |
| `clearScene()` | takes the background down, frees the GPU memory |
| `setBackground(json)` -> Promise<groundY> | settings.video fields: `background` (`none` hides), `mood sun side face spotX spotZ turn bgBlur vignette blend sceneLight`, plus `on` |
| `sceneInfo()` | `{ id, kind, loaded, gpuBytes, typicalY, view, spot, baked: { lightmaps, probes, sky, reflections, lamps, moon }, mood }` |
| `groundAt(x, z)` | ground height or null |
| `findSpot()` | `[x, z]` of a floor near the middle |
| `spotFromMinimap(u, v)` / `minimapFromSpot(x, z)` | minimap (0..1) <-> map spot |
| `renderMinimap(size)` -> Promise | `{ width, height, pixels }` top view, or null |
| `renderBackground(w, h, samples?)` -> Promise | the background alone at the current camera, RGBA top row first, straight alpha |
| `Engine.backgroundTables()` | `{ moods: [name], studios: [{ key, label }] }` |

`setBackground` also sets the character's light from the scene (`sceneLight`): on League maps and studios a light
probe is rendered around the spot (cached by spot / mood / sun), on Deadlock maps with baked light the probe grid at
the character (video.js gameHeroLight).

## Page (ui/scene.js)

`mountScenePanel(left, right, ctx)`: scene presets (1.2.7 SCENES, pictures in `ui/scenes/`), mood, map picker,
minimap placement, turn / sun / scene light / edge blending / background blur, map detail. Follows `mode`, `model`,
`pose` and `settings` events. Sets `ctx.renderMapScene(w, h)` for the thumbnail editor and
`ctx.scene = { SCENES, applyScene, showBackground, gameSpot }`.

## Not ported

Particles and pickups (vpcf effects, powerup, sewer beast); Valve's layered surfaces beyond layer 1; normal maps on
map surfaces; the minimap skips the Deadlock fog.
