// The Map tool of Video mode (1.2.7 video.js: scenes, fillBackgrounds, showBackground, drawMinimap, updateSceneLight).
// The renderer does the work (web_env.rs, docs/env-api.md); this page picks the map, places the character and keeps
// settings.video in step. Exports mountScenePanel(left, right, ctx) and sets ctx.renderMapScene(w, h) for the
// thumbnail editor.

export const START_SPOTS = {
  map11: { x: -6588, z: 6780, turn: -135 },
  map12: { x: -6400, z: 6400, turn: 45 },
};

const DEADLOCK_GRADE = { tone: 'deadlock', exposure: 0.25, contrast: 1, saturation: 1, temperature: 0, tint: 0, split: 0 };
const STUDIO_LABELS = { select: 'Select', amber: 'Amber', sapphire: 'Sapphire', occult: 'Occult', ember: 'Ember', smoke: 'Smoke' };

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
/** Deadlock scene units per game inch (0.0254 m x 75). Scene x = game y * k, scene z = game x * k. */
const DL_UNIT = 0.0254 * 75;
const gameSpot = (x, z) => [z / DL_UNIT, x / DL_UNIT];

export function mountScenePanel(left, right, ctx) {
  const { ui, settings } = ctx;
  const v = settings.video;
  // Edge blending's old default (35%) glowed around the outline; settings still on it move to the new 15%
  if (v.blend === 0.35) v.blend = 0.15;
  const S = ctx.state;
  const st = { maps: null, gameFound: null, loading: false, loaded: '', near: null, minimap: null, gradeBefore: null, lensBefore: null };
  const els = {};
  const sceneGame = (sc) => sc.game || 'league';
  const gameNow = () => (S.game === 'deadlock' ? 'deadlock' : 'league');
  const isMap = (id) => id && id !== 'none' && !id.startsWith('studio/');

  // progress of map loading
  // (after the textures reach 100% the map is still being built: say so instead of sitting on "100%")
  ctx.listen?.('huss://map-progress', (e) => { if (st.loading) ctx.busy(/100%$/.test(String(e.payload)) ? 'Setting up the map' : String(e.payload)); });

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
    if (S.mode === 'video' && id !== 'none' && st.loaded !== id) {
      st.loading = true;
      ctx.busy('Reading the map');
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
    await e.setBackground(JSON.stringify({ ...v, on: S.mode === 'video' && id !== 'none' && st.loaded === id }));
    drawMinimap();
    ui.refreshAll();
  }
  let pending = null;
  const apply = () => { if (pending) return; pending = requestAnimationFrame(() => { pending = null; showBackground(); }); };

  function changed() { ctx.changed(); apply(); }

  /** A scene that copies a game's own picture sets the grade while it is up; real Deadlock places have no lens blur. */
  function sceneGrade(sc) {
    if (sc?.grade) {
      if (!st.gradeBefore) st.gradeBefore = { ...settings.grade };
      Object.assign(settings.grade, sc.grade);
    } else if (st.gradeBefore) {
      Object.assign(settings.grade, st.gradeBefore);
      st.gradeBefore = null;
    }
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
    sceneGrade(sc);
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
    const show = isMap(id) && st.loaded === id && S.mode === 'video';
    els.placeBox.hidden = !(show || (id.startsWith('studio/') && st.loaded === id));
    cv.hidden = els.mapNote.hidden = !show;
    if (!show) return;
    if (!st.minimap || st.minimap.id !== id) {
      const pic = await e.renderMinimap(256);
      if (!pic) return;
      const c = document.createElement('canvas');
      c.width = pic.width; c.height = pic.height;
      c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height), 0, 0);
      st.minimap = { id, canvas: c };
    }
    const g = cv.getContext('2d'), W = cv.width, H = cv.height;
    g.clearRect(0, 0, W, H);
    g.drawImage(st.minimap.canvas, 0, 0, W, H);
    const p = e.minimapFromSpot(v.spotX, v.spotZ);
    if (!p) return;
    const x = p[0] * W, y = p[1] * H;
    // the direction the camera looks in, turned back into map space
    const a = (v.side || 0) * DEG, c = Math.cos(-v.turn * DEG), s = Math.sin(-v.turn * DEG);
    const dx = -Math.sin(a), dz = -Math.cos(a);
    const ang = Math.atan2(-(-dx * s + dz * c), -(dx * c + dz * s));
    g.beginPath(); g.moveTo(x, y); g.arc(x, y, W * 0.2, ang - 0.42, ang + 0.42); g.closePath();
    g.fillStyle = 'rgba(255,255,255,0.28)'; g.fill();
    g.beginPath(); g.arc(x, y, 5, 0, 2 * Math.PI);
    g.fillStyle = '#fff'; g.fill(); g.lineWidth = 2; g.strokeStyle = '#8f6bff'; g.stroke();
  }

  function placeFromMinimap(ev) {
    const r = els.minimap.getBoundingClientRect();
    const spot = ctx.engine.spotFromMinimap((ev.clientX - r.left) / r.width, (ev.clientY - r.top) / r.height);
    if (!spot) { ctx.toast('There is no ground there.'); return; }
    Object.assign(v, { spotX: spot[0], spotZ: spot[1], placedOn: v.background, scene: '' });
    changed();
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
  const grid = ui.el('div', { class: 'tiles scenes' });
  for (const sc of SCENES) {
    sc.tile = ui.el('button', { class: 'tile', type: 'button', title: sc.name + ' · ' + sc.mood }, [
      ui.el('span', { class: 'img' }, [ui.el('img', { src: 'scenes/' + sc.id + '.png', alt: '', loading: 'lazy' })]),
      ui.el('span', { class: 'n' }, [ui.el('span', { text: sc.name })]),
    ]);
    sc.tile.addEventListener('click', () => applyScene(sc));
    grid.append(sc.tile);
  }
  ui.onRefresh(() => { for (const sc of SCENES) sc.tile.classList.toggle('on', v.scene === sc.id && v.background === sc.map); });
  left.append(ui.el('div', { class: 'grid' }, [grid]));
  els.gameNote = ui.el('div', { class: 'note empty-note', hidden: true }, ['League of Legends was not found on this PC, so its maps cannot be shown.']);
  left.append(els.gameNote);

  const moodBox = ui.group(right, 'Time of day');
  const moods = ctx.engine?.constructor?.backgroundTables?.().moods || SCENES.map((s) => s.mood).filter((m, i, a) => a.indexOf(m) === i);
  ui.buttons(moodBox, moods.map((name) => ({ label: name, isOn: () => v.mood === name, onClick: () => { v.mood = name; v.scene = ''; ui.refreshAll(); changed(); } })));
  ui.showWhen(moodBox, () => (v.background || 'none') !== 'none');

  // how far out of focus the map is and how much of it is loaded: up front whenever a map is on
  const lens = ui.group(right, 'Background');
  ui.slider(lens, 'Background blur', v, 'bgBlur', { min: 0, max: 2.5, step: 0.01, ...ui.pct, onChange: () => changed(), title: 'Background blur\nHow far out of focus the map behind the character is. 0 keeps it sharp' });
  ui.select(lens, 'Map detail', v, 'mapDetail', [['light', 'Light'], ['balanced', 'Balanced'], ['full', 'Full']], {
    onChange: () => {
      ctx.changed();
      // a Deadlock map is read again with the new texture and lightmap sizes
      if (st.loaded.startsWith('deadlock/') && !st.loading) { ctx.engine.clearScene(); st.loaded = ''; apply(); }
    },
  }).title = 'Map detail\nLight uses the least memory, for when the game or After Effects runs too. Balanced keeps sharp colours. Full loads every texture at its own size';
  ui.showWhen(lens, () => (v.background || 'none') !== 'none');

  const m = ui.more(right, 'Build your own scene');
  els.background = ui.el('div', { class: 'mapsel', title: 'Which map. None gives a transparent background' });
  m.append(els.background);
  els.placeBox = ui.el('div', { class: 'place', hidden: true });
  els.minimap = ui.el('canvas', { class: 'minimap', width: 512, height: 512, title: 'Click where the character should stand' });
  els.minimap.style.width = '100%';
  els.minimap.addEventListener('click', placeFromMinimap);
  els.mapNote = ui.el('div', { class: 'note', text: 'Click where the character should stand.' });
  els.placeBox.append(els.minimap, els.mapNote);
  ui.slider(els.placeBox, 'Turn the view', v, 'turn', { min: -180, max: 180, step: 1, unit: '°', onChange: () => { v.scene = ''; changed(); }, title: 'Turns the map around the character to choose what is behind them' });
  ui.slider(els.placeBox, 'Sun', v, 'sun', { min: -180, max: 180, step: 1, unit: '°', onChange: () => changed(), title: 'Where the sun stands. 0 shines from the camera, 180 from behind the character' });
  ui.toggle(els.placeBox, 'Light the character from the scene', v, 'sceneLight', { onChange: () => { changed(); ui.refreshAll(); } }).title = 'Off uses the lights under Light instead';
  ui.slider(els.placeBox, 'Edge blending', v, 'blend', { min: 0, max: 1.5, step: 0.01, ...ui.pct, onChange: () => changed(), title: 'Lets the light of the surroundings spill a little over the outline' });
  m.append(els.placeBox);
  function fillBackgrounds() {
    const have = new Set((st.maps || []).map((x) => x.id)), game = gameNow();
    for (const sc of SCENES) sc.tile.hidden = sceneGame(sc) !== game || (game === 'league' && st.maps !== null && !have.has(sc.map));
    const count = els.sceneHead?.el?.querySelector('small');
    if (count) count.textContent = SCENES.filter((sc) => !sc.tile.hidden).length;
    const options = [['none', 'None (transparent)'], ...(game === 'deadlock'
      ? [['deadlock/new_player_basics', 'Map: Tutorial (Storage street)'], ['deadlock/hero_testing', 'Map: Sandbox'], ...Object.entries(STUDIO_LABELS).map(([key, label]) => ['studio/' + key, 'Studio: ' + label])]
      : (st.maps || []).map((x) => [x.id, x.label]))];
    // a map from the other game (picked with another skin) is swapped for this game's first scene
    const bg = v.background || 'none';
    const dlMap = bg.startsWith('deadlock/') || bg.startsWith('studio/');
    if (bg !== 'none' && dlMap !== (game === 'deadlock')) {
      const first = SCENES.find((sc) => !sc.tile.hidden);
      if (first) { applyScene(first); return; }
      v.background = 'none'; v.scene = '';
    }
    if ((v.background || 'none') !== 'none' && !options.some(([id]) => id === v.background)) options.push([v.background, v.background]);
    els.background.replaceChildren();
    ui.select(els.background, game === 'deadlock' ? 'Backdrop' : 'Map', v, 'background', options, { onChange: () => { v.scene = ''; changed(); } });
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

  ctx.on('mode', () => apply());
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
  ctx.scene = { SCENES, applyScene, showBackground, gameSpot, get loading() { return st.loading; } };

  fillBackgrounds(); // first, so a map of the other game is never loaded
  findGame();
  apply();
}
