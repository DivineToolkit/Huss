// The Map tool of Video mode (1.2.7 video.js: scenes, fillBackgrounds, showBackground, drawMinimap, updateSceneLight).
// The renderer does the work (web_env.rs, docs/env-api.md); this page picks the map, places the character and keeps
// settings.video in step. Exports mountScenePanel(left, right, ctx) and sets ctx.renderMapScene(w, h) for the
// thumbnail editor.

import { sceneGrade } from './app/settings.js';

export const START_SPOTS = {
  map11: { x: -6588, z: 6780, turn: -135 },
  map12: { x: -6400, z: 6400, turn: 45 },
};

const DEADLOCK_GRADE = { tone: 'deadlock', exposure: 0.25, contrast: 1, saturation: 1, temperature: 0, tint: 0, split: 0 };
// the studio ids stay as the engine names them ('select' is the green one); only what shows is named here
export const STUDIO_LABELS = { select: 'Jade', amber: 'Amber', sapphire: 'Sapphire', occult: 'Occult', ember: 'Ember', smoke: 'Smoke' };
export const DEADLOCK_MAPS = [['deadlock/new_player_basics', 'Tutorial map'], ['deadlock/hero_testing', 'Sandbox map']];
/** The moods keep their engine names in the settings; one of them reads as a place, so it shows by another name. */
const MOOD_LABELS = { 'Cool street': 'Cool daylight' };
export const moodLabel = (m) => MOOD_LABELS[m] || m;

/** video.js SCENES: whole scenes (map, place, direction, mood, sun) in one click. */
export const SCENES = [
  { id: 'mid', name: 'Mid lane', map: 'map11/base_srx', x: -6588, z: 6780, turn: -135, mood: 'Cinematic', sun: 45 },
  { id: 'ridge', name: 'Golden ridge', map: 'map11/base_srx', x: -2300, z: 12300, turn: -90, mood: 'Golden hour', sun: 152 },
  { id: 'river', name: 'River at dusk', map: 'map11/base_srx', x: -7450, z: 7450, turn: 0, mood: 'Blue hour', sun: 160 },
  { id: 'dragon', name: 'Dragon pit, dawn', map: 'map11/base_srx', x: -9866, z: 4414, turn: 0, mood: 'Misty dawn', sun: 145 },
  { id: 'baron', name: 'Baron pit, night', map: 'map11/base_srx', x: -5007, z: 10471, turn: 0, mood: 'Moonlit', sun: 125 },
  { id: 'outro', name: 'Baron pit mouth', map: 'map11/base', x: -4590, z: 9900, turn: -165, mood: 'Natural', sun: 125 },
  { id: 'ruins', name: 'Ruins at sunset', map: 'map11/base_srx', x: -12900, z: 12900, turn: 180, mood: 'Golden hour', sun: -150 },
  { id: 'pines', name: 'Storm in the pines', map: 'map11/base_srx', x: -12400, z: 2500, turn: 90, mood: 'Stormy', sun: 60 },
  { id: 'plains', name: 'Open plains', map: 'map11/base_srx', x: -1900, z: 2000, turn: 0, mood: 'Cinematic', sun: 120 },
  { id: 'blossom', name: 'Spirit Blossom', map: 'map11/bloom', x: -6588, z: 6780, turn: 90, mood: 'Blue hour', sun: 150 },
  { id: 'abyss', name: 'Howling Abyss', map: 'map12/base', x: -3300, z: 3300, turn: 0, mood: 'Stormy', sun: 70 },
  { id: 'fires', name: 'Abyss by firelight', map: 'map12/base', x: -9500, z: 9500, turn: 180, mood: 'Moonlit', sun: 130 },
  { id: 'desert', name: 'Desert arena', map: 'map30/arenac', turn: 0, mood: 'Golden hour', sun: 150 },
  { id: 'dl_storage', name: 'Storage street', map: 'deadlock/new_player_basics', x: -3379.4, z: 4295.3, turn: -90, mood: 'Cool street', sun: 40, game: 'deadlock', near: [2254.75, -1773.97], grade: DEADLOCK_GRADE },
  { id: 'dl_shop', name: 'Shop', map: 'deadlock/new_player_basics', x: -2026.9, z: 2682.2, turn: 0, mood: 'Cool street', sun: 40, game: 'deadlock', near: [1408, -1064], grade: DEADLOCK_GRADE },
  { id: 'dl_corner', name: 'Sunny corner', map: 'deadlock/new_player_basics', x: -1638.3, z: 4998.7, turn: 0, mood: 'Cool street', sun: 40, game: 'deadlock', near: [2624, -860], grade: DEADLOCK_GRADE },
  { id: 'dl_sandbox', name: 'Sandbox', map: 'deadlock/hero_testing', x: 2250, z: 0, turn: 0, mood: 'Natural', sun: 40, game: 'deadlock' },
  ...[['select', 'Cinematic'], ['amber', 'Golden hour'], ['sapphire', 'Blue hour'], ['occult', 'Moonlit'], ['ember', 'Golden hour'], ['smoke', 'Overcast']]
    .map(([key, mood]) => ({ id: 'dl_' + key, name: STUDIO_LABELS[key], map: 'studio/' + key, x: 0, z: 0, turn: 0, mood, sun: 40, game: 'deadlock' })),
];

const DEG = Math.PI / 180;
const ACCENT = '#0485f7';
/** The minimap's margin inside its well (page px): room for the view cone of a spot by the map's edge. */
const MINI_EDGE = 20;
/** Deadlock scene units per game inch (0.0254 m x 75). Scene x = game y * k, scene z = game x * k. */
const DL_UNIT = 0.0254 * 75;
const gameSpot = (x, z) => [z / DL_UNIT, x / DL_UNIT];

/**
 * The shared dropdown (ui/app/widgets.js) caps every list at 280 px, which cut these lists part way through a row.
 * Once the list is open this lets it run to its whole length when the window has the room, or else end on a whole
 * row; `heads` ([option value, text]) become small headings in it, which the list's keys and clicks pass over.
 */
const LIST_MAX = 440;
function fitList(row, heads = []) {
  const sel = row.querySelector('select');
  for (const [at, text] of heads) {
    const o = sel.querySelector(`option[value="${at}"]`);
    if (o) o.before(Object.assign(document.createElement('option'), { disabled: true, textContent: text, className: 'vhead' }));
  }
  const names = new Set(heads.map(([, t]) => t));
  const fit = () => requestAnimationFrame(() => {
    const trig = row.querySelector('.select-trigger'), pop = document.querySelector('body > .pop');
    if (!pop || trig?.getAttribute('aria-expanded') !== 'true') return;
    for (const r of pop.querySelectorAll('.pop-option.disabled')) if (names.has(r.textContent)) r.classList.add('vpop-head');
    const box = row.getBoundingClientRect(), above = pop.classList.contains('pop-above');
    // a long list (League's maps) still scrolls, as tall as the widget's own long lists
    const want = pop.scrollHeight;
    const room = Math.min(Math.floor(above ? box.top - 6 - 8 : innerHeight - box.bottom - 6 - 8), want > LIST_MAX ? 400 : LIST_MAX);
    let h = want;
    if (want > room) { // the last row that ends inside the room, and the list's own padding under it
      const top = pop.getBoundingClientRect().top - pop.scrollTop;
      h = 0;
      for (const r of pop.children) { const end = r.getBoundingClientRect().bottom - top + 4; if (end <= room) h = end; }
      h = Math.max(h, 76);
    }
    pop.style.maxHeight = h + 'px';
    pop.querySelector('.active')?.scrollIntoView({ block: 'nearest' });
  });
  row.addEventListener('click', fit);
  row.addEventListener('keydown', fit, true);
}

export function mountScenePanel(left, right, ctx) {
  const { ui, settings } = ctx;
  const v = settings.video;
  // Edge blending's old default (35%) glowed around the outline; settings still on it move to the new 15%
  if (v.blend === 0.35) v.blend = 0.15;
  const S = ctx.state;
  const st = { maps: null, gameFound: null, loading: false, loaded: '', near: null, minimap: null, minimapBusy: false, lensBefore: null };
  const els = {};
  const sceneGame = (sc) => sc.game || 'league';
  const gameNow = () => (S.game === 'deadlock' ? 'deadlock' : 'league');
  const isMap = (id) => id && id !== 'none' && !id.startsWith('studio/');
  // the map is up in Video, and while the thumbnail's map picker borrows it
  const live = () => S.mode === 'video' || !!st.borrowed; // a real false: an `on` left out of the JSON reads as on

  // progress of map loading
  // (after the textures reach 100% the map is still being built: say so instead of sitting on "100%")
  ctx.listen?.('huss://map-progress', (e) => {
    if (!st.loading) return;
    const text = /100%$/.test(String(e.payload)) ? 'Setting up the map' : String(e.payload);
    ctx.busy(text);
    if (els.miniText) els.miniText.textContent = text;
  });

  /* ----- loading ----- */

  async function bytesOf(url, invokeCmd, args) {
    // the custom scheme streams big maps without the invoke bridge; invoke is the fallback
    const t = performance.now();
    let out;
    try {
      const r = await fetch(url);
      if (!r.ok) throw new Error(await r.text());
      out = new Uint8Array(await r.arrayBuffer());
    } catch (err) {
      if (String(err.message || err).startsWith('The map')) throw err;
      out = new Uint8Array(await ctx.invoke(invokeCmd, args));
    }
    console.info(`background ${url}: ${(out.byteLength / 1e6).toFixed(1)} MB in ${Math.round(performance.now() - t)} ms`);
    return out;
  }
  const schemeUrl = (path) => (ctx.tauri?.core?.convertFileSrc ? ctx.tauri.core.convertFileSrc(path, 'huss-scene') : 'huss-scene://localhost/' + path);

  async function loadBackground(id) {
    const e = ctx.engine;
    if (id.startsWith('studio/')) { e.setStudio(id.slice(7)); return; }
    const compressed = !!e.info().bc;
    if (id.startsWith('deadlock/')) {
      const name = id.slice(9), detail = v.mapDetail || 'balanced';
      const sc = SCENES.find((s) => s.map === id && s.near);
      st.near = sc ? sc.near : (v.placedOn === id ? gameSpot(v.spotX, v.spotZ) : null);
      const q = `?compressed=${compressed ? 1 : 0}&detail=${detail}` + (st.near ? `&near=${st.near.join(',')}` : '');
      let bytes = await bytesOf(schemeUrl(`deadlock/${name}`) + q + '&part=scene', 'deadlock_map_scene', { name, near: st.near, compressed, detail });
      e.setScene(bytes);
      bytes = null;
      const light = await bytesOf(schemeUrl(`deadlock/${name}`) + q + '&part=light', 'deadlock_map_light', { name, near: st.near, detail });
      e.setBakedLight(light.byteLength ? light : null);
      return;
    }
    const bytes = await bytesOf(schemeUrl(`league/${id}`) + `?compressed=${compressed ? 1 : 0}`, 'load_map', { id, compressed });
    e.setScene(bytes);
  }

  /** video.js showBackground: the map up, placed, lit; the character's light from the scene. One run at a time; what
   *  changes meanwhile is shown by a run after it. Resolves once the map that was asked for is up. */
  let running = null, again = false;
  function showBackground() {
    if (running) { again = true; return running; }
    running = (async () => {
      do { again = false; await updateBackground(); } while (again);
    })().finally(() => { running = null; });
    return running;
  }

  async function updateBackground() {
    const e = ctx.engine;
    if (!e) return;
    const id = v.background || 'none';
    if (live() && id !== 'none' && st.loaded !== id) {
      st.loading = true;
      els.miniText.textContent = 'Loading the map';
      ctx.busy('Reading the map');
      ui.refreshAll(); // the card being loaded shows its spinner
      drawMinimap();
      try {
        await loadBackground(id);
        st.loaded = id;
        const still = (v.background || 'none') === id; // another scene picked meanwhile keeps its own spot
        if (still && v.placedOn !== id) {
          const start = START_SPOTS[id.split('/')[0]] || (isMap(id) ? (([x, z]) => ({ x, z, turn: 0 }))(e.findSpot()) : { x: 0, z: 0, turn: 0 });
          Object.assign(v, { spotX: start.x, spotZ: start.z, turn: start.turn, placedOn: id });
        }
        st.minimap = null;
      } catch (err) {
        console.error(err);
        ctx.toast('That background could not be loaded: ' + (err.message || err), 'error');
        if ((v.background || 'none') === id) v.background = 'none';
        st.loaded = '';
        e.clearScene();
      } finally {
        st.loading = false;
        ctx.busy(null);
      }
      if ((v.background || 'none') !== id) { again = true; return; } // another one was picked while this one loaded
    }
    // the mode now, not when the load began: Video may have been left meanwhile
    await e.setBackground(JSON.stringify({ ...v, on: !!(live() && id !== 'none' && st.loaded === id) }));
    drawMinimap();
    ui.refreshAll();
  }
  let pending = null;
  const apply = () => { if (pending) return; pending = requestAnimationFrame(() => { pending = null; showBackground(); }); };

  function changed() { ctx.changed(); apply(); }

  /** A scene that copies a game's own picture sets the colour while it is up in Video mode (the user's own is kept
   *  in sceneGrade.before, and that is what gets saved); real Deadlock places have no lens blur. */
  function gradeFor(sc) {
    const want = S.mode === 'video' ? sc?.grade : null;
    if (want) {
      if (!sceneGrade.before) sceneGrade.before = { ...settings.grade };
      sceneGrade.scene = { ...want };
      Object.assign(settings.grade, want);
      return true;
    }
    if (!sceneGrade.before) return false;
    Object.assign(settings.grade, sceneGrade.before);
    sceneGrade.before = null;
    sceneGrade.scene = null;
    return true;
  }
  const currentScene = () => SCENES.find((sc) => sc.id === v.scene && sc.map === v.background) || null;
  function sceneLook(sc) {
    gradeFor(sc);
    const sharp = sceneGame(sc || {}) === 'deadlock' && !String(sc?.map || '').startsWith('studio/');
    if (sharp) {
      if (!st.lensBefore) st.lensBefore = { blur: v.blur, bgBlur: v.bgBlur };
      v.blur = 0; v.bgBlur = 0;
    } else if (st.lensBefore) {
      Object.assign(v, st.lensBefore);
      st.lensBefore = null;
    }
  }

  function applyScene(sc) {
    v.side = (((v.side + (v.face || 0)) + 540) % 360) - 180;
    Object.assign(v, { scene: sc.id, background: sc.map, mood: sc.mood, sun: sc.sun ?? 45, turn: sc.turn ?? 0, face: 0 });
    sceneLook(sc);
    if (sc.x != null) Object.assign(v, { spotX: sc.x, spotZ: sc.z, placedOn: sc.map });
    else v.placedOn = '';
    // the Deadlock light (reflections, lamps) is picked around the spot: another spot reads it again
    if (sc.near && st.loaded === sc.map && String(st.near) !== String(sc.near)) st.loaded = '';
    fillBackgrounds();
    changed();
  }

  /* ----- the minimap ----- */

  async function drawMinimap() {
    const cv = els.minimap, e = ctx.engine;
    const id = v.background || 'none';
    // the well stays while its map loads, with the load in it; the pointer's hint only once it can be clicked
    const want = isMap(id) && S.mode === 'video', show = want && st.loaded === id;
    els.placeBox.hidden = id === 'none';
    els.miniBox.hidden = els.mapNote.hidden = !want;
    els.miniBox.classList.toggle('loading', want && !show);
    if (!show) { if (want) { cv.width = cv.width; } return; } // a cleared well under the spinner, not the last map
    // drawn at the screen's own pixels; nothing to draw while the section is folded (the observer calls again)
    // the map sits MINI_EDGE in from the well's edges, so the view cone of a spot near the edge is not cut off
    const dpr = window.devicePixelRatio || 1, W = Math.round(cv.clientWidth * dpr), M = Math.round(MINI_EDGE * dpr), inner = W - 2 * M;
    if (!W || inner < 16) return;
    let pic = st.minimap;
    if (!pic || pic.id !== id || pic.size !== W) {
      if (st.minimapBusy) return;
      st.minimapBusy = true;
      let px = null;
      try { px = await e.renderMinimap(inner); } catch (err) { console.error(err); } finally { st.minimapBusy = false; }
      // another map or size meanwhile: draw that one
      if (st.loaded !== id || (v.background || 'none') !== id || Math.round(cv.clientWidth * (window.devicePixelRatio || 1)) !== W) return drawMinimap();
      if (!px) return;
      const c = document.createElement('canvas');
      c.width = px.width; c.height = px.height;
      c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.pixels.buffer, px.pixels.byteOffset, px.pixels.byteLength), px.width, px.height), 0, 0);
      pic = st.minimap = { id, size: W, canvas: c };
    }
    if (cv.width !== W || cv.height !== W) { cv.width = W; cv.height = W; }
    const g = cv.getContext('2d');
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, W, W);
    g.drawImage(pic.canvas, M, M, inner, inner);
    const p = e.minimapFromSpot(v.spotX, v.spotZ);
    if (!p) return;
    drawMarker(g, (M + p[0] * inner) / dpr, (M + p[1] * inner) / dpr, dpr);
  }

  /** The character on the minimap: a dot with a point where they face, and the part of the map the camera sees behind
   *  them. Every white part has a dark edge, so it reads on snow as well as on asphalt. Sizes in page pixels. */
  function drawMarker(g, x, y, dpr) {
    g.setTransform(dpr, 0, 0, dpr, x * dpr, y * dpr);
    g.lineJoin = 'round';
    // a direction of the scene, turned back into map space; on the minimap x runs right to left and z bottom to top
    const c = Math.cos(v.turn * DEG), s = Math.sin(v.turn * DEG);
    const onMap = (dx, dz) => Math.atan2(-(dx * s + dz * c), -(dx * c - dz * s));
    const a = (v.side || 0) * DEG;
    const looks = onMap(-Math.sin(a), -Math.cos(a)), faces = onMap(0, 1);
    const edge = (w) => { g.lineWidth = w; g.strokeStyle = 'rgb(6 6 7 / .75)'; g.stroke(); };
    g.beginPath(); g.moveTo(0, 0); g.arc(0, 0, 44, looks - 0.42, looks + 0.42); g.closePath();
    edge(3);
    g.fillStyle = 'rgb(255 255 255 / .3)'; g.fill();
    g.lineWidth = 1; g.strokeStyle = 'rgb(255 255 255 / .9)'; g.stroke();
    // the dot and its point as one shape
    g.rotate(faces);
    g.beginPath(); g.arc(0, 0, 6, 0.75, 2 * Math.PI - 0.75); g.lineTo(11.5, 0); g.closePath();
    edge(4);
    g.fillStyle = '#fff'; g.fill();
    g.beginPath(); g.arc(0, 0, 3, 0, 2 * Math.PI);
    g.fillStyle = ACCENT; g.fill();
  }

  function placeFromMinimap(ev) {
    const r = els.minimap.getBoundingClientRect(), m = MINI_EDGE * r.width / els.minimap.clientWidth;
    const fx = (ev.clientX - r.left - m) / (r.width - 2 * m), fy = (ev.clientY - r.top - m) / (r.height - 2 * m);
    const spot = fx >= 0 && fx <= 1 && fy >= 0 && fy <= 1 ? ctx.engine.spotFromMinimap(fx, fy) : null;
    if (!spot || ctx.engine.groundAt(spot[0], spot[1]) == null) { ctx.toast('There is no ground there.'); return; }
    Object.assign(v, { spotX: spot[0], spotZ: spot[1], placedOn: v.background, scene: '' });
    changed();
  }

  /* ----- the two dropdowns this panel shares with the thumbnail's map dialog ----- */

  /** Backdrop: None (only here), the maps, then on Deadlock the studios, each kind under a small heading. */
  function backdropSelect(host, onChange, { none = true } = {}) {
    const deadlock = gameNow() === 'deadlock';
    const maps = deadlock ? DEADLOCK_MAPS : (st.maps || []).map((x) => [x.id, x.label]);
    const studios = deadlock ? Object.entries(STUDIO_LABELS).map(([key, label]) => ['studio/' + key, label + ' studio']) : [];
    const options = [...(none ? [['none', 'None (transparent)'], '-'] : []), ...maps, ...(studios.length ? ['-', ...studios] : [])];
    const bg = v.background || 'none';
    if (bg !== 'none' && !options.some((o) => o[0] === bg)) options.push([bg, bg]);
    const row = ui.select(host, 'Backdrop', v, 'background', options, { onChange });
    const heads = [];
    if (maps.length) heads.push([options.indexOf(maps[0]), 'Maps']);
    if (studios.length) heads.push([options.indexOf(studios[0]), 'Studios']);
    fitList(row, heads);
    return row;
  }
  /** Mood: the sky, its light and haze (the engine's own list). */
  function moodSelect(host, onChange) {
    const moods = ctx.engine?.constructor?.backgroundTables?.().moods || SCENES.map((s) => s.mood).filter((m, i, a) => a.indexOf(m) === i);
    const row = ui.select(host, 'Mood', v, 'mood', moods.map((m) => [m, moodLabel(m)]), { onChange, title: 'Mood\nThe sky, its light and haze. Picking a scene sets its own' });
    fitList(row);
    return row;
  }

  /* ----- the panels ----- */

  els.sceneHead = ui.header(left, 'Map', { count: '' });
  const sceneTitle = ui.header(right, 'Map');
  ui.onRefresh(() => {
    const on = (v.background || 'none') !== 'none';
    sceneTitle.setTitle(!on ? 'No map' : SCENES.find((sc) => v.scene === sc.id && v.background === sc.map)?.name || 'Custom scene');
  });
  const mapNote = ui.note(right, '');
  ui.onRefresh(() => {
    const none = (v.background || 'none') === 'none', mov = v.format === 'mov';
    mapNote.textContent = !none ? 'MOV is transparent: the map is left out.' : mov ? 'The video will be transparent.' : 'MP4 without a map has a black background.';
    mapNote.hidden = !none && !mov;
  });
  // the scenes in groups by where they are (one game's groups show at a time), each card with its time of day; the
  // card being loaded carries a spinner until its map is up
  const GROUPS = [['deadlock/', 'Places'], ['studio/', 'Studios'], ['map11/', "Summoner's Rift"], ['map12/', 'Howling Abyss'], ['map30/', 'Arena']];
  const groupOf = (sc) => GROUPS.find(([pre]) => sc.map.startsWith(pre))?.[1] || 'Maps';
  const groups = new Map();
  const grid = ui.el('div', { class: 'vscenes' });
  for (const sc of SCENES) {
    const name = groupOf(sc);
    if (!groups.has(name)) {
      const tiles = ui.el('div', { class: 'tiles scenes' });
      const head = ui.el('h3', { class: 'vgroup', text: name });
      groups.set(name, { head, tiles });
      grid.append(head, tiles);
    }
    sc.tile = ui.el('button', { class: 'tile', type: 'button', title: sc.name + ' · ' + moodLabel(sc.mood) }, [
      ui.el('span', { class: 'img' }, [ui.el('img', { src: 'scenes/' + sc.id + '.png', alt: '', loading: 'lazy' }), ui.el('span', { class: 'vload' }, [ui.el('span', { class: 'spin' })])]),
      ui.el('span', { class: 'n' }, [ui.el('span', { text: sc.name })]),
      ui.el('span', { class: 'desc', text: moodLabel(sc.mood) }),
    ]);
    sc.tile.addEventListener('click', () => applyScene(sc));
    groups.get(name).tiles.append(sc.tile);
  }
  ui.onRefresh(() => {
    for (const sc of SCENES) {
      const on = v.scene === sc.id && v.background === sc.map;
      sc.tile.classList.toggle('on', on);
      sc.tile.classList.toggle('loading', on && st.loading);
      sc.tile.setAttribute('aria-pressed', String(on));
    }
    // a group shows while one of its cards does
    for (const { head, tiles } of groups.values()) head.hidden = tiles.hidden = ![...tiles.children].some((t) => !t.hidden);
  });
  left.append(ui.el('div', { class: 'grid' }, [grid]));
  els.gameNote = ui.el('div', { class: 'note empty-note', hidden: true }, ['League of Legends was not found on this PC, so its maps cannot be shown.']);
  left.append(els.gameNote);

  const hasMap = () => (v.background || 'none') !== 'none';

  // 1. the mood (the sky, its light and haze) and where the sun stands; the same dropdown as the thumbnail's map dialog
  const moodBox = ui.group(right, 'Sky and sun');
  moodSelect(moodBox, () => { v.scene = ''; ui.refreshAll(); changed(); });
  ui.slider(moodBox, 'Sun', v, 'sun', { min: -180, max: 180, step: 1, unit: '°', onChange: () => changed(), title: 'Where the sun stands. 0 shines from the camera, 180 from behind the character' });
  ui.showWhen(moodBox, hasMap);

  // 2. which map, where on it the character stands, and what is behind them
  const placeBox = ui.group(right, 'Place');
  els.background = ui.el('div', { class: 'mapsel', title: 'Which map. None gives a transparent background' });
  placeBox.append(els.background);
  els.placeBox = ui.el('div', { class: 'place' });
  els.minimap = ui.el('canvas', { class: 'minimap', title: 'Place on the map\nClick where the character should stand. The point shows where they face, the light area what the camera sees behind them' });
  els.minimap.addEventListener('click', placeFromMinimap);
  // drawn again when it opens, or its size or the screen's scale changes
  new ResizeObserver(() => { if (els.minimap.clientWidth) drawMinimap(); }).observe(els.minimap, { box: 'device-pixel-content-box' });
  els.miniText = ui.el('span', { text: 'Loading the map' });
  els.miniState = ui.el('span', { class: 'vmini-state', role: 'status' }, [ui.el('span', { class: 'spin' }), els.miniText]);
  els.miniBox = ui.el('div', { class: 'vmini' }, [els.minimap, els.miniState]);
  // how to use it, under the map rather than on it
  els.mapNote = ui.el('p', { class: 'vmini-tip', text: 'Click the map to move the character there.' });
  els.placeBox.append(els.miniBox, els.mapNote);
  ui.slider(els.placeBox, 'Turn the view', v, 'turn', { min: -180, max: 180, step: 1, unit: '°', onChange: () => { v.scene = ''; changed(); }, title: 'Turns the map around the character to choose what is behind them' });
  placeBox.append(els.placeBox);

  // 3. how the scene lights the character
  const lightBox = ui.group(right, 'Character light');
  ui.toggle(lightBox, 'Light from the scene', v, 'sceneLight', { onChange: () => { changed(); ui.refreshAll(); } }).title = 'Light the character from the scene\nOff uses the lights under Lighting instead';
  ui.slider(lightBox, 'Edge blending', v, 'blend', { min: 0, max: 1.5, step: 0.01, ...ui.pct, onChange: () => changed(), title: 'Lets the light of the surroundings spill a little over the outline' });
  ui.showWhen(lightBox, hasMap);

  // 4. how far out of focus the map is and how much of it is loaded
  const lens = ui.group(right, 'Background');
  ui.slider(lens, 'Background blur', v, 'bgBlur', { min: 0, max: 2.5, step: 0.01, ...ui.pct, onChange: () => changed(), title: 'Background blur\nHow far out of focus the map behind the character is. 0 keeps it sharp' });
  ui.select(lens, 'Map detail', v, 'mapDetail', [['light', 'Light'], ['balanced', 'Balanced'], ['full', 'Full']], {
    onChange: () => {
      ctx.changed();
      // a Deadlock map is read again with the new texture and lightmap sizes
      if (st.loaded.startsWith('deadlock/') && !st.loading) { ctx.engine.clearScene(); st.loaded = ''; apply(); }
    },
  }).title = 'Map detail\nLight uses the least memory, for when the game or After Effects runs too. Balanced keeps sharp colours. Full loads every texture at its own size';
  ui.showWhen(lens, hasMap);
  function fillBackgrounds() {
    const have = new Set((st.maps || []).map((x) => x.id)), game = gameNow();
    for (const sc of SCENES) sc.tile.hidden = sceneGame(sc) !== game || (game === 'league' && st.maps !== null && !have.has(sc.map));
    const count = els.sceneHead?.el?.querySelector('small');
    if (count) count.textContent = SCENES.filter((sc) => !sc.tile.hidden).length;
    // a map from the other game (picked with another skin) is swapped for this game's first scene
    const bg = v.background || 'none';
    const dlMap = bg.startsWith('deadlock/') || bg.startsWith('studio/');
    if (bg !== 'none' && dlMap !== (game === 'deadlock')) {
      const first = SCENES.find((sc) => !sc.tile.hidden);
      if (first) { applyScene(first); return; }
      v.background = 'none'; v.scene = '';
    }
    els.background.replaceChildren();
    backdropSelect(els.background, () => { v.scene = ''; changed(); });
    els.gameNote.hidden = st.gameFound !== false || game === 'deadlock';
    ui.refreshAll();
  }

  async function findGame() {
    try {
      const j = await ctx.invoke('league_game', { hint: v.gameDir || null });
      st.gameFound = !!j.found;
      st.maps = j.maps || [];
    } catch { st.gameFound = false; st.maps = []; }
    fillBackgrounds();
  }

  // the scene's colour is for Video only: Picture and Thumbnail get the user's own back
  ctx.on('mode', () => { if (gradeFor(currentScene())) ctx.changed(); apply(); });
  ctx.on('model', () => { fillBackgrounds(); apply(); });
  // the character's light follows the pose (its height) and the camera side
  ctx.on('pose', () => { if (S.mode === 'video') apply(); });
  let lastKey = '';
  ctx.on('settings', () => {
    const key = ['background', 'mood', 'sun', 'side', 'face', 'spotX', 'spotZ', 'turn', 'bgBlur', 'vignette', 'blend', 'sceneLight'].map((k) => v[k]).join('|');
    if (key !== lastKey) { lastKey = key; apply(); }
  });

  /** The thumbnail editor's map background: RGBA, top row first, straight alpha, at the size asked. */
  ctx.renderMapScene = async (w, h) => {
    if ((v.background || 'none') === 'none' || st.loaded !== v.background) return null;
    const was = S.mode;
    await ctx.engine.setBackground(JSON.stringify({ ...v, on: true }));
    const pic = await ctx.engine.renderBackground(w, h, 16);
    if (was !== 'video') await ctx.engine.setBackground(JSON.stringify({ ...v, on: false }));
    return pic;
  };
  ctx.scene = {
    SCENES, applyScene, showBackground, gameSpot, currentScene, fillBackgrounds,
    get loading() { return st.loading; }, get loaded() { return st.loaded; }, get maps() { return st.maps; },
    /** The thumbnail's map picker: the map loads and shows outside Video while `on`. */
    borrow(on) { st.borrowed = !!on; return showBackground(); },
    isMap, changed, moodLabel,
    /** The Backdrop and Mood dropdowns, for the thumbnail's map dialog: (host, onChange) -> the box. */
    backdropSelect: (host, onChange) => backdropSelect(host, onChange, { none: false }), moodSelect,
  };
  let found = null;

  fillBackgrounds(); // first, so a map of the other game is never loaded
  // mounted on the way into Video: its scene's colour comes up now (the mode event went by before this)
  if (gradeFor(currentScene())) ctx.changed();
  found = findGame();
  ctx.scene.ready = found;
  apply();
}
