// Opening skins and loading models (app.js openSkin / loadModel): the backend reads the files (League, Deadlock or ZZZ),
// the engine gets the packed model and clips, the skin's own settings come back, and the character opens on its
// calmest idle, framed as a thumbnail, with auto exposure.
import { ctx, $, skinTitle, prettyName, putPixels, nextFrame } from './core.js';
import { settings, useSkinSettings, saveSettings, getKey, setKey, applyLook, clone } from './settings.js';
import * as ui from './ui.js';
import { icon } from './icons.js';
import { buildPoseTiles, selectAnimation, generatePoseThumbs, filterPoseTiles } from './poses.js';
import { buildPartsList } from './panels.js';
import { showChampionIcon, portrait } from './whatsnew.js';

const S = ctx.state;

export async function pickSkin(kind) {
  try {
    const p = await ctx.invoke('pick_skin', { folder: kind === 'folder' });
    if (p) openSkin(p);
  } catch (e) { ctx.toast(String(e), 'error'); }
}
ctx.pickSkin = pickSkin;

let deadlockStep = '';
// a ZZZ mod that only changes some parts loads the original character too, fetched once
ctx.listen('zzz://step', ({ payload }) => { if (payload) ctx.busy(String(payload)); });
// a dropped .rar or .7z is unpacked once before it opens: its progress, cleared at the end unless a skin is opening
ctx.listen('zzz://unpack', ({ payload }) => { if (S.exporting) return; if (payload) ctx.busy(String(payload)); else if (!opening) ctx.busy(null); });
ctx.listen('deadlock://step', ({ payload }) => { deadlockStep = String(payload || ''); if (opening) ctx.busy('Opening skin · ' + deadlockStep); });
let opening = false;

/** What went wrong, in plain words. A skin that is gone from the disk also leaves the recent list. */
function openError(path, err) {
  const text = String(err?.message || err), name = skinTitle(path);
  if (/os error [23]\b/.test(text)) {
    forgetRecent(path);
    return `${name} is not there any more. It was moved or deleted.`;
  }
  if (/^Not a zip/i.test(text)) return `${name} could not be opened. The file is damaged or is not a skin.`;
  return text;
}


/** A ZZZ skin opens the first time in the game's own look (its shading, outlines and rims come from the game's
 *  materials): no cinematic light, rims, blur or film finish on top. The user can change it after.
 *  The key is versioned: a skin opened before the viewer-style shading (look "In game" 2) was left on the Cinematic
 *  look (colour grade, fringe, detail, grain), which is what made Huss's ZZZ characters look unlike skowt.cc's; it gets the
 *  game look once more. */
async function gameLookOnce(root) {
  const done = (await getKey('zzzGameLook2')) || [];
  const key = root.toLowerCase();
  if (done.includes(key)) return;
  applyLook(settings, 'In game');
  settings.dof.enabled = false;
  saveSettings();
  setKey('zzzGameLook2', [...done, key].slice(-500));
}
export async function openSkin(path) {
  if (!ctx.engine) return;
  if (opening || S.exporting) { ctx.toast(S.exporting ? 'Wait for the export to finish, then open the skin.' : 'Wait for the other skin to open first.'); return; }
  opening = true;
  ctx.busy('Opening ' + skinTitle(path));
  cardLoading(skinTitle(path));
  // the first Deadlock skin downloads the decoder (s2v): its progress shows in place of "Opening skin"
  let fetching = false;
  const watch = setInterval(async () => {
    const s = await ctx.invoke('deadlock_decoder_status').catch(() => null);
    if (s?.state === 'downloading') { ctx.busy(`Getting the Deadlock decoder (once) · ${s.percent ?? 0}%`); fetching = true; }
    else if (s?.state === 'installing') ctx.busy('Getting the Deadlock decoder (once) · unpacking');
    else if (s?.state === 'error') ctx.busy('Deadlock decoder: ' + (s.message || 'failed'));
    else if (fetching) { ctx.busy('Opening skin' + (deadlockStep ? ' · ' + deadlockStep : '')); fetching = false; }
  }, 500);
  try {
    clipMemo = null; // a skin opened again may have changed on disk
    const opened = await ctx.invoke('open_skin', { path }).finally(() => { clearInterval(watch); opening = false; });
    if (!opened.models?.length) throw new Error('No champion model was found in there. Open the .modpkg / .fantome file of the skin, or its unpacked folder.');
    const otherSkin = opened.root !== S.root;
    Object.assign(S, { game: opened.game, root: opened.root, name: opened.name, models: opened.models, zzzLook: {} });
    await rememberRecent(opened.root, opened.game, opened.models.find((m) => m.champion)?.champion);
    const restored = otherSkin && await useSkinSettings(settings, opened.root);
    if (otherSkin && opened.game === 'zzz') await gameLookOnce(opened.root);
    buildModelRow();
    await loadModel(opened.models[0].id, { restored, otherSkin });
  } catch (err) {
    console.error(err);
    ctx.toast(openError(path, err), 'error');
  } finally {
    ctx.busy(null);
    cardLoading(null);
  }
}
ctx.openSkin = openSkin;

/** The skin card while a skin opens: a spinner on its picture and "Opening <name>" under the current name. */
let loadingName = null;
function cardLoading(name) {
  loadingName = name;
  const card = $('btn-skin');
  card.classList.toggle('loading', !!name);
  card.setAttribute('aria-busy', String(!!name));
  ctx.refreshSkinCard();
}

function buildModelRow() {
  const row = $('model-row');
  row.replaceChildren();
  row.hidden = S.models.length < 2;
  if (S.models.length > 1) {
    const pick = { id: S.models[0].id };
    ui.select(row, 'Model', pick, 'id', S.models.map((m) => [m.id, m.label, m.duplicates ? `${m.duplicates} more like it` : undefined]), {
      onChange: async (id) => {
        // each model starts in the look its mod starts in
        if (S.game === 'zzz') { S.zzzLook = {}; await ctx.invoke('zzz_set_look', { look: {} }); }
        loadModel(id, {});
      },
    });
  }
  $('skin-name').textContent = skinTitle(S.root);
  $('skin-name').title = $('skin-name').scrollWidth > $('skin-name').clientWidth ? skinTitle(S.root) : '';
  $('skin-icon').parentElement.querySelector('svg')?.replaceWith(icon('user', 16)); // shows while there is no portrait
  ctx.refreshSkinCard();
  $('st-skin').textContent = S.root.split(/[\\/]/).pop(); $('st-skin').title = S.root;
  $('btn-live').hidden = S.game !== 'deadlock';
}

/** League models of one skin mostly share their animations (chromas, skin slots): the last clips sent are kept and
 *  used again while the model's animation list is the same, instead of reading and sending them again. */
let clipMemo = null;
async function clipsOf(id) {
  if (S.game === 'deadlock') return ctx.invokeBig('deadlock_load_animations', { id });
  const list = await ctx.invoke('list_animations', { modelId: id });
  const key = S.root + '\n' + JSON.stringify(list);
  if (clipMemo?.key === key) return clipMemo.bytes;
  const bytes = await ctx.invokeBig('load_animations', { modelId: id });
  clipMemo = { key, bytes };
  return bytes;
}

let loadSeq = 0;
/** Loads one model of the open skin (only the newest of overlapping loads goes on screen). */
export async function loadModel(id, { restored = false, otherSkin = false } = {}) {
  const seq = ++loadSeq;
  const stale = () => seq !== loadSeq;
  const label = S.models.find((m) => m.id === id)?.label || 'model';
  ctx.holdPose?.();
  ctx.busy('Loading ' + label);
  try {
    const clipsFailed = (e) => { ctx.toast('The animations could not be read: ' + e, 'error'); return null; };
    let bytes, clipBytes;
    // the model comes without the large pictures the engine still holds from the models before (a ZZZ look
    // switched shares nearly all of them); the engine takes the rest straight from the reply
    const wire = !!ctx.engine.setModelWire;
    const modelArgs = { id: Number(id), ...(wire ? { have: ctx.engine.textureKeys() } : {}) };
    if (S.game === 'zzz') {
      bytes = await ctx.invokeBig('load_model', modelArgs);
      // a ZZZ mod has no skeleton of its own: Huss fits one (while loading the model) and makes a few standing loops for it
      clipBytes = await ctx.invoke('zzz_load_animations').catch(clipsFailed);
    } else {
      // the model and its clips are read at the same time
      [bytes, clipBytes] = await Promise.all([ctx.invokeBig('load_model', modelArgs), clipsOf(Number(id)).catch(clipsFailed)]);
    }
    if (stale()) return false;
    S.thumbToken++;
    if (S.poseMode) ctx.setPoseMode(false);
    let info;
    if (wire) {
      info = ctx.engine.setModelWire(new Uint8Array(bytes));
      if (info.missing) {
        // a picture held only in the other colour space: the whole model again
        ctx.releaseBig(bytes);
        bytes = await ctx.invokeBig('load_model', { id: Number(id), have: [] });
        if (stale()) return false;
        info = ctx.engine.setModelWire(new Uint8Array(bytes));
      }
    } else info = ctx.engine.setModel(new Uint8Array(bytes));
    ctx.releaseBig(bytes); // the engine has its own copy (the GPU's)
    const clips = clipBytes ? ctx.engine.setClips(new Uint8Array(clipBytes), S.game === 'zzz') : [];
    // a focus point picked on the last character means nothing for this one: every new model starts sharp on its face
    if (settings.dof.focus === 'point') settings.dof.focus = 'face';
    ctx.engine.setSettings(JSON.stringify(settings));
    showChampionIcon(S.models.find((m) => m.id === id)?.champion || (S.game === 'league' ? label : ''));
    Object.assign(S, {
      loaded: true, modelId: id, modelLabel: label, parts: info.parts.map((p) => ({ ...p })), clips: clips.map((c) => ({ ...c })),
      clipIndex: -1, time: 0, playing: false, selectedBone: -1, hoverBone: -1,
      posesRanked: false, poseFilter: 'all', poseFilterTouched: false, angle: null,
    });
    for (const k of Object.keys(S.adjust)) S.adjust[k] = 0;
    document.body.classList.remove('empty');
    for (const id of ['left-body', 'right-body', 'export-bar', 'export-bar-video', 'timeline']) $(id).inert = false;
    ctx.layout();
    buildPartsList();
    buildFormRow();
    buildLookRow(id);
    buildPoseTiles();
    $('st-skin').title = S.root;
    $('st-skin').textContent = `${S.root.split(/[\\/]/).pop()}  ·  ${label}  ·  ${info.vertices.toLocaleString()} vertices, ${info.bones} bones, ${clips.length} animations`;

    // open on the calmest idle frame (a Deadlock hero on the game's own standing idle)
    const first = ctx.engine.openingPose(S.game === 'deadlock');
    selectAnimation(first ? first.index : -1, first ? first.time : null);
    ctx.frameShot('Thumbnail', true);
    await autoExposure();
    if (stale()) return false;
    ctx.restoreSkinPose?.(); // the pose, camera and expression this skin had last time (none for a new skin)
    ctx.syncTimeline(true);
    ctx.updateReadout();
    if (otherSkin) saveSettings(settings); // a skin seen for the first time keeps what it opened with
    ui.refreshAll();
    ctx.emit('model', { restored });
    if (S.game === 'zzz') zzzFace(S.root).then((src) => { if (!stale() && src) showFace(src, S.name || skinTitle(S.root)); });
    generatePoseThumbs();
    if (S.game === 'league') ctx.invoke('league_warm', { modelId: Number(id) }).catch(() => {});
    return true;
  } catch (err) {
    console.error(err);
    ctx.releasePose?.();
    if (!stale()) ctx.toast('Could not load this model: ' + (err.message || err), 'error');
    return false;
  } finally {
    if (!stale()) ctx.busy(null);
  }
}
ctx.loadModel = loadModel;

/**
 * Keeps any skin from washing out: while more than 2% of the character sits at full white, the exposure comes down
 * 0.25 EV (at most 1.5 EV). Picture mode only.
 */
export async function autoExposure() {
  if (!S.loaded) return;
  S.autoEV = await ctx.engine.autoExposure();
  if (S.mode === 'video') ctx.engine.setAutoExposure(0);
  if (S.autoEV < 0) console.info('auto exposure for this skin:', S.autoEV, 'EV');
}
ctx.autoExposure = autoExposure;

/*
 * Forms: some skins keep a second form or a mount in the same mesh, hidden until the game shows it (Rimuru's wolf).
 * Those parts (hidden at start, not effects) are offered: the skin as it starts, with one of them, or that one alone.
 * A Deadlock hero's hidden meshes are ability props, not forms (Parts shows them).
 */
/** A ZZZ mod's looks: one pick per toggle its keys flip in game (outfits, colours, accessories). */
async function buildLookRow(id) {
  const row = $('look-row');
  row.replaceChildren();
  row.hidden = true;
  if (S.game !== 'zzz') return;
  const looks = await ctx.invoke('zzz_looks', { id: Number(id) }).catch(() => []);
  if (S.modelId !== id || !looks.length) return;
  S.zzzLook ||= {};
  for (const t of looks) {
    const pick = { v: t.var in S.zzzLook ? S.zzzLook[t.var] : t.start };
    ui.select(row, t.label, pick, 'v', t.values.map((v, i) => [v, t.names[i] || `Option ${i + 1}`]), {
      onChange: async (v) => {
        S.zzzLook[t.var] = v;
        await ctx.invoke('zzz_set_look', { look: S.zzzLook });
        loadModel(id, {});
      },
    });
  }
  row.hidden = false;
}

function buildFormRow() {
  const row = $('form-row');
  row.replaceChildren();
  const base = S.parts.map((p, i) => ({ ...p, i })).filter((p) => !p.effect && p.visible);
  const alts = S.game === 'deadlock' ? [] : S.parts.map((p, i) => ({ ...p, i })).filter((p) => !p.effect && !p.visible);
  row.hidden = !alts.length || !base.length;
  if (row.hidden) return;
  const name = $('skin-name').textContent || 'Skin';
  const nice = (p) => prettyName(p.name);
  const opts = [['base', name]];
  for (const p of alts) opts.push(['with:' + p.name, name + ' + ' + nice(p)], ['only:' + p.name, nice(p) + ' only']);
  const pick = { form: 'base' };
  const note = ui.el('div', { class: 'note', hidden: true });
  let framingBefore = S.framing;
  const cache = new Map();
  ui.select(row, 'Form', pick, 'form', opts, {
    onChange: async (v) => {
      const [kind, partName] = v.split(':');
      const part = alts.find((p) => p.name === partName);
      let shows = null;
      if (part) {
        if (!cache.has(part.i)) { ctx.busy('Finding the animations with ' + nice(part)); cache.set(part.i, ctx.engine.animationsShowing(part.i)); ctx.busy(null); }
        shows = cache.get(part.i);
      }
      for (const p of base) { S.parts[p.i].visible = kind !== 'only'; ctx.engine.setPartShown(p.i, kind !== 'only'); }
      for (const p of alts) { S.parts[p.i].visible = p === part; ctx.engine.setPartShown(p.i, p === part); }
      buildPartsList();
      note.hidden = !part;
      if (part) {
        const loops = shows.filter((s) => !s.handover), more = shows.length - loops.length;
        note.textContent = !shows.length
          ? `None of this skin's animations show ${nice(part)}; it may stay tiny or out of place.`
          : `${nice(part)} shows in ${(loops.length ? loops : shows).map((s) => prettyName(S.clips[s.index].name)).join(', ')}` + (loops.length && more ? ` and ${more} animation${more > 1 ? 's' : ''} going into or out of it.` : '.');
      }
      const now = shows && shows.find((s) => s.index === S.clipIndex);
      if (shows && shows.length && (!now || (now.handover && !shows[0].handover))) selectAnimation(shows[0].index);
      else ctx.emit('pose');
      if (part) { if (S.framing !== 'Full body') framingBefore = S.framing; ctx.frameShot('Full body'); } else ctx.frameShot(framingBefore || 'Thumbnail');
    },
  });
  row.append(note);
}

/* ------------------------------------------------------------ recent skins and the skin menu */

let recent = [];
/** ZZZ's card and recent-list picture: the agent's round icon from the game when Huss knows the agent, else a
 *  render of the loaded character's own face (head and shoulders, front, as the skin opens).
 *  Lower-case path -> PNG data URL, kept across runs. */
let faces = {};
/** The game's round icon of the agent just loaded, as a 112 px PNG data URL, or null. */
async function zzzIcon() {
  try {
    const buf = await ctx.invoke('zzz_agent_icon');
    const dv = new DataView(buf), w = dv.getUint32(0, true), h = dv.getUint32(4, true);
    const src = document.createElement('canvas'); src.width = w; src.height = h;
    src.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h), 0, 0);
    const c = document.createElement('canvas'); c.width = c.height = 112;
    const g = c.getContext('2d'); g.imageSmoothingQuality = 'high';
    g.drawImage(src, 0, 0, w, h, 0, 0, 112, 112);
    return c.toDataURL('image/png');
  } catch { return null; }
}
function keepFace(key, url) {
  faces[key] = url;
  const keep = new Set(recent.map((r) => r.toLowerCase()).concat(key));
  for (const k of Object.keys(faces)) if (!keep.has(k)) delete faces[k];
  setKey('zzzFaces3', faces);
  buildRecent();
  return url;
}
async function zzzFace(root) {
  const key = root.toLowerCase();
  if (faces[key]) return faces[key];
  const icon = await zzzIcon();
  if (icon) return keepFace(key, icon);
  try {
    // after the opening pose has reached the rig (a render before it frames the bind pose, far too wide)
    await nextFrame(); await nextFrame();
    const temp = clone(settings);
    temp.dof.enabled = false; temp.view.backdrop = 'dark'; temp.quality.samples = 8;
    const pic = await Promise.resolve().then(() => ctx.engine.renderPreview(JSON.stringify(temp), 224, 224, 4, 'Front', 0.5));
    if (!pic) return null;
    const src = document.createElement('canvas'); src.width = pic.width; src.height = pic.height;
    putPixels(src.getContext('2d'), pic);
    const c = document.createElement('canvas'); c.width = c.height = 112;
    const g = c.getContext('2d'); g.imageSmoothingQuality = 'high';
    // the head-and-shoulders view is 224 px; the face sits in its top-centre 136 px square
    const side = Math.round(pic.width * 0.61), x0 = Math.round((pic.width - side) / 2);
    g.drawImage(src, x0, Math.round(pic.height * 0.02), side, side, 0, 0, 112, 112);
    return keepFace(key, c.toDataURL('image/png'));
  } catch (e) { console.warn(e); return null; }
}
function showFace(src, title) {
  const img = $('skin-icon');
  img.src = src; img.title = title; img.hidden = false;
}
/** Per recent skin (lower-case path): its game and champion or hero code, for the portrait in the list. */
let recentWho = {};
async function rememberRecent(root, game, champ) {
  setKey('lastFolder', root);
  if (game && champ) { recentWho[root.toLowerCase()] = { game, champ }; setKey('recentWho', recentWho); }
  recent = [root, ...recent.filter((r) => r.toLowerCase() !== root.toLowerCase())].slice(0, 8);
  setKey('recent', recent);
  buildSkinMenu();
  buildRecent();
}

function forgetRecent(path) {
  const n = recent.length;
  recent = recent.filter((r) => r.toLowerCase() !== String(path).toLowerCase());
  if (recent.length === n) return;
  setKey('recent', recent);
  getKey('lastFolder').then((l) => { if (String(l || '').toLowerCase() === String(path).toLowerCase()) setKey('lastFolder', recent[0] || ''); });
  buildSkinMenu();
  buildRecent();
}

export async function loadRecent() {
  const last = await getKey('lastFolder');
  const list = await getKey('recent');
  recent = Array.isArray(list) ? list.filter((x) => typeof x === 'string') : [];
  const who = await getKey('recentWho');
  recentWho = who && typeof who === 'object' ? who : {};
  const f = await getKey('zzzFaces3');
  faces = f && typeof f === 'object' ? f : {};
  if (last && !recent.some((r) => r.toLowerCase() === String(last).toLowerCase())) recent.unshift(last);
  buildSkinMenu();
  buildRecent();
  return last;
}

const GAME = { league: 'League', deadlock: 'Deadlock', zzz: 'ZZZ' };
/** A recent skin's picture: the champion's or hero's own from the installed game when Huss knows who it is for,
 *  else a file or folder icon. `img` comes back as soon as it is known. */
function recentFace(r, size) {
  const ext = (r.split(/[\\/]/).filter(Boolean).at(-1).match(/\.(modpkg|fantome|zip|rar|7z|vpk|client|wad|ini)$/i)?.[1] || 'folder').toLowerCase();
  const fallback = icon(ext === 'folder' ? 'folder' : 'file', size);
  const who = recentWho[r.toLowerCase()];
  const face = faces[r.toLowerCase()];
  if (face && !who) Promise.resolve(face).then((src) => {
    if (!fallback.isConnected) return;
    fallback.parentElement?.classList.add('has-who');
    fallback.replaceWith(ui.el('img', { class: 'who', src, alt: '' }));
  });
  if (who) portrait(who.game, who.champ).then((src) => {
    if (!src || !fallback.isConnected) return;
    fallback.parentElement?.classList.add('has-who');
    fallback.replaceWith(ui.el('img', { class: 'who', src, alt: '' }));
  });
  return fallback;
}

/** The open prompt with no skin: a drop zone (drop anywhere on the window works), the two open buttons and the
 *  skins opened last. Built once over index.html's plain version; the ids stay. */
function buildEmpty() {
  const host = $('empty');
  if (!host || host.querySelector('.drop-zone')) return;
  const file = $('btn-open-file'), folder = $('btn-open-folder');
  if (!file || !folder) return;
  file.textContent = 'Open skin file…'; file.title = 'Open a skin file (Ctrl O)';
  folder.textContent = 'Open folder…'; folder.title = 'Open an unpacked skin folder';
  const types = ui.el('div', { class: 'ez-types', 'aria-label': 'Files Huss opens' }, ['.fantome', '.modpkg', '.wad.client', '.vpk', '.zip', '.rar', '.7z', '.ini', 'folder'].map((t) => ui.el('span', { text: t })));
  const zone = ui.el('div', { class: 'drop-zone' }, [
    ui.el('div', { class: 'ez-icon' }, [icon('folder-open', 22)]),
    ui.el('h1', { text: 'Open a skin' }),
    ui.el('p', { text: 'Drop a League, Deadlock or ZZZ skin anywhere on the window, or choose one.' }),
    types,
    ui.el('div', { class: 'row' }, [file, folder]),
  ]);
  host.replaceChildren(zone, $('recent') || ui.el('div', { id: 'recent' }));
}
buildEmpty();

/** The card while a file is dragged over the window: what dropping it will do. */
function buildDrop() {
  const card = $('drop')?.firstElementChild;
  if (!card || card.querySelector('.dz-text')) return;
  card.replaceChildren(ui.el('span', { class: 'dz-icon' }, [icon('folder-open', 20)]), ui.el('span', { class: 'dz-text' }, [ui.el('b', { text: 'Drop to open' }), ui.el('small', { id: 'drop-sub' })]));
}
buildDrop();

function buildRecent() {
  const host = $('recent');
  if (!host) return;
  host.replaceChildren();
  if (!recent.length) return;
  host.append(ui.el('h3', { text: 'Recent' }));
  for (const r of recent.slice(0, 5)) {
    const parts = r.split(/[\\/]/).filter(Boolean);
    const where = parts.slice(-3, -1).join(' / ');
    const who = recentWho[r.toLowerCase()];
    const row = ui.el('button', { type: 'button', title: r, onclick: () => openSkin(r) }, [
      recentFace(r, 16),
      ui.el('b', { text: skinTitle(r) }),
      ui.el('span', { text: where }),
      who && GAME[who.game] ? ui.el('small', { class: 'ez-game', text: GAME[who.game] }) : null,
    ]);
    host.append(row);
  }
}


function buildSkinMenu() {
  const menu = $('skin-menu');
  const row = (text, side, run, { title, face, ic } = {}) => {
    const b = ui.el('button', { type: 'button', role: 'menuitem', title: title || null }, [face || (ic ? icon(ic, 16) : null), ui.el('span', { text }), side ? ui.el('small', { text: side }) : null]);
    b.addEventListener('click', (e) => { e.stopPropagation(); showSkinMenu(false); run(); });
    return b;
  };
  menu.replaceChildren(row('Open skin file…', 'Ctrl O', () => pickSkin('file'), { ic: 'folder-open' }), row('Open unpacked folder…', '', () => pickSkin('folder'), { ic: 'folder' }));
  const others = recent.filter((r) => !S.root || r.toLowerCase() !== S.root.toLowerCase());
  if (others.length) {
    menu.append(ui.el('hr'), ui.el('div', { class: 'mh', text: 'Recent' }));
    for (const r of others) menu.append(row(skinTitle(r), GAME[recentWho[r.toLowerCase()]?.game] || '', () => openSkin(r), { title: r, face: recentFace(r, 16) }));
  }
  if (ctx.whatsNew) menu.append(ui.el('hr'), row("What's new", ctx.appVersion ? 'Huss ' + ctx.appVersion.replace(/-.*$/, '') : '', () => ctx.whatsNew.open(), { ic: 'sparkle' }));
}
function showSkinMenu(on, focus = false) {
  if (on) buildSkinMenu();
  $('skin-menu').classList.toggle('open', on);
  $('btn-skin').setAttribute('aria-expanded', String(on)); // also keeps the tooltip away while it is open
  if (on && focus) $('skin-menu').querySelector('button').focus();
}
$('btn-skin').addEventListener('click', (e) => showSkinMenu(!$('skin-menu').classList.contains('open'), e.detail === 0));
$('skin-menu-wrap').addEventListener('keydown', (e) => {
  if (!$('skin-menu').classList.contains('open')) return;
  const rows = [...$('skin-menu').querySelectorAll('button')], at = rows.indexOf(document.activeElement);
  if (e.key === 'Escape') { showSkinMenu(false); $('btn-skin').focus(); }
  else if (e.key === 'ArrowDown') rows[(at + 1) % rows.length].focus();
  else if (e.key === 'ArrowUp') rows[(at <= 0 ? rows.length : at) - 1].focus();
  else if (e.key === 'Tab') { showSkinMenu(false); return; }
  else return;
  e.preventDefault(); e.stopPropagation();
});
/** The skin card's second line: what is open (the game, then the file or folder it came from); with nothing open,
 *  what can be. The app's version is in the title bar. */
ctx.refreshSkinCard = () => {
  const game = S.loaded || S.root ? (GAME[S.game] || '') : '';
  const file = S.root ? S.root.split(/[\\/]/).filter(Boolean).pop() : '';
  $('skin-sub').textContent = loadingName ? 'Opening ' + loadingName : S.root ? [game, file].filter(Boolean).join(' · ') : 'League, Deadlock or ZZZ';
  $('skin-sub').title = S.root && !loadingName ? S.root : '';
  const sub = $('drop-sub');
  if (sub) sub.textContent = S.root ? 'Opens in place of ' + skinTitle(S.root) : 'A League, Deadlock or ZZZ skin, file or folder';
};
ctx.refreshSkinCard();
// a press anywhere else closes it (before the press does its own thing, like a dropdown)
document.addEventListener('pointerdown', (e) => { if (!$('skin-menu-wrap').contains(e.target)) showSkinMenu(false); }, true);
window.addEventListener('blur', () => showSkinMenu(false));
$('btn-open-file').addEventListener('click', () => pickSkin('file'));
$('btn-open-folder').addEventListener('click', () => pickSkin('folder'));
$('btn-live').addEventListener('click', () => ctx.invoke('live_open').catch((e) => ctx.toast('Deadlock live: ' + e, 'error')));
export { filterPoseTiles };
