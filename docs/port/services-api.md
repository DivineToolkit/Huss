# Backend services: commands and events (agent E)

Replaces 1.2.7's `window.native` (preload.js) and the `/api/video/*` routes. Call with
`window.__TAURI__.core.invoke(name, args)`. Errors reject with a plain string (the same text 1.2.7 showed).

**Raw-body calls** (marked *raw*): pass the bytes as the second argument and the other arguments as headers,
each value `encodeURIComponent`-ed:
```js
invoke('video_frame', rgbaUint8Array, { headers: { 'x-id': id } });
invoke('write_png', pngBytes, { headers: { 'x-dir': encodeURIComponent(dir), 'x-name': encodeURIComponent(name) } });
```
(For convenience they also accept a JSON object `{ name, dir, skin, game, data }` where `data` is a string or a
number array, but that is slow for images.)

## Settings (settings_store.rs)
Files in `%APPDATA%\SkinShot Studio\settings\`, one per key, written 400 ms after the last change (atomic), and on quit.
Keys are 1.2.7's localStorage keys without `skinshot.`: `settings.v3`, `skin.<fnv1a36>`, `thumb.<root lowercase>`,
`ae.<root>`, `ae.credit`, `lastFolder`, `theme`, `lastSeenVersion`; 2.x adds `recent`.
On the first start, migrate.rs imports 1.2.7's localStorage (a temp copy of its leveldb) into the keys 2.x does not
have yet and saves `migrated127` (`{ at, from, imported, note }`) so it never runs again.

| command | args | returns |
|---|---|---|
| `settings_get` | `{ key }` | the saved JSON value, or `null` |
| `settings_set` | `{ key, value }` (`null` removes) | `null` |
| `settings_keys` | `{ prefix? }` | `string[]` (whatsnew.js "any skinshot.* key" check = `settings_keys({})`) |
| `settings_skin_key` | `{ root }` | `"skin.<fnv1a36(lowercase root)>"` (same hash as settings.js keyOf) |
| `settings_flush` | – | `null` (call on `pagehide`) |

## Video encoder (encoder.rs)
| command | args | returns |
|---|---|---|
| `video_check` | – | `{ ffmpeg: bool }` |
| `video_start` | `{ w, h, fps, format: 'mp4'\|'mov'\|'edit', name?, key?, out? }` | `{ id, path, resumeFrom }` |
| `video_frame` *raw* | body = RGBA, bottom row first, exactly w·h·4 bytes; header `x-id` | `null` once ffmpeg took the frame |
| `video_end` | `{ id, cancel? }` | `{ path, frames, resumedFrom }` or `{ cancelled: true }` |

`out` = a path from `pick_save` (extension must match the format, folder must exist); only then `key` resumes an
earlier run of the same export. Without `out` the file goes to `SKINSHOT_EXPORT_DIR` or
`%LOCALAPPDATA%\SkinShot Studio\exports\<name>` (never overwriting). Pieces live in
`%LOCALAPPDATA%\SkinShot Studio\resume\<sha1(lower(out))[0:16]>\` and survive crashes; cancel removes them.
Idle exports (no frame for 2 min) are stopped; a page crash or quitting stops all.

## Pictures and places (export.rs)
| command | args | returns |
|---|---|---|
| `save_png` *raw* | body = PNG; header `x-name` | saved path or `null` (cancelled); default folder = last used or Pictures |
| `pick_export_folder` | – | folder or `null`; the only folder `write_png` accepts |
| `write_png` *raw* | body = PNG; headers `x-dir`, `x-name` | the written path (`name.png`, `name-2.png`…; name sanitised to `[a-z0-9._-]`) |
| `pick_save` | `{ name, ext: 'mov'\|'mp4' }` | chosen path or `null` (default folder: last used or Videos) |
| `show_file` | `{ path }` | `null` (selects it in Explorer when it exists) |
| `pick_clip` | – | a video path (mp4/mov/mkv/avi) or `null` |

## After Effects (aftereffects.rs)
| command | args | returns |
|---|---|---|
| `status` | – | `{ version, ae: { found, name }, template: { found, path }, ffmpeg, video }` (`SKINSHOT_NO_AE=1`: no AE) |
| `ae_info` | `{ game?: 'league'\|'deadlock' }` | `{ footages, project, exe, running, ready }` |
| `ae_check` | `{ game?, skin }` | `[{ level: 'stop'\|'warn'\|'info', text }]` |
| `ae_prepare` | `{ skin, game? }` | the skin folder `Footages\<safeName>` (Videos, SkinShot, + Icons for League) |
| `ae_write` *raw* | body = bytes or text; header `x-name` = `Icons/<x>.png` or `SkinShot/<x>.json` | written path |
| `ae_send` | – | `{ ran: true, started, folder }` or `{ ran: false, folder, exe }` (no AE / test mode) |
| `ae_result` | – | `{ done: false }`, `{ done: false, working: true }`, or `{ done: true, ok, message }` (poll it) |
| `ae_open` | – | `true` (opens the template project in AE) |
| `ae_show` | – | `null` (opens the skin folder) |
| `ae_save_thumbnail` *raw* | body = PNG; headers `x-skin`, `x-game` | path or `null`; `Footages\<skin>\Thumbnail.png`, the old one kept as `Thumbnail (previous).png`; save dialog when there is no template |

## Updates (updater.rs)
| command / event | shape |
|---|---|
| `update_get` | `{ state: 'idle'\|'downloading'\|'ready', version?, percent? }` |
| `update_install` | `bool` (only when ready; the app closes and restarts updated) |
| event `huss://update` | same shape as `update_get`, on every change |

## Window
- Crash: the page reloads with `?recovered=<reason>` (`crashed`, `oom`, `killed`, …) once per 30 s; show the
  "the studio was restarted" note when that query is present. Logged to `%APPDATA%\SkinShot Studio\crash.log`.
- Links: navigation away from the app is blocked; http(s) links (and `target=_blank`) open in the browser.
- Not ported: `titleBar({color, symbol})` (Tauri has no native caption overlay; the new UI draws its own title bar
  with `decorations: false`, or calls `getCurrentWindow().setBackgroundColor`).
