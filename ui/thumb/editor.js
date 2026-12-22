// Thumbnail editor (port of 1.2.7's public/src/thumbnail.js). The picture is drawn in Rust (huss-thumb, the thumb_*
// commands); this module is the editor around it: the layer list with previews, click-to-pick and drag/scroll on the
// picture, each layer's settings, the things you can add, the dark shape, the finishing grade, the title colour,
// undo/redo, the character rendered from the 3D view, export, and what you changed kept per skin.
//
//   import { openThumbnailEditor } from './thumb/editor.js';
//   const ed = await openThumbnailEditor(host, { engine, game, root, champion, skin, invoke });
//   ...
//   ed.close();
//
// host      an empty element; the editor fills it (give it a height).
// engine    the wasm Engine of the 3D view (renderStill for the character, renderPreview for the accent swatches).
//           Optional: without it the template is shown with whatever character the session already has.
// game      'league' | 'deadlock'
// root      the open skin's path (edits are kept under settings key `thumb.<root lower>`).
// champion  champion / hero name for the title the first time ("Ezreal"); skin: the skin name ("Gojo").
// invoke    window.__TAURI__.core.invoke (the default).
// Optional: championKey (League internal name for the icon, default from champion), accent ("#rrggbb" the first
// time, e.g. from Send to After Effects), samples (character render samples, default the engine's export samples),
// toast(message, kind, action) to use the app's toasts, pickMap(w, h) -> Promise<{width, height, pixels} | null> for the
// background button, onChange({edits, accent}), onHistory() (what can be undone changed: see canUndo), panes: { left, right } (the app's side panels: the layer list goes
// into left, the settings into right, the picture into host; Ctrl Z is then left to the app, which calls undo(dir)).
//
// Returns { close(), rerender(), undo(), redo(), canUndo(dir), exportPng(), saveToFootages(), select(id), get edits, get accent,
// get ready (a promise) }.

import { icon } from '../app/icons.js';
import * as ui from '../app/ui.js';
import { openPose3D, posing } from './pose3d.js';
import { drawZzz, zzzPreset, PRESETS as ZZZ_PRESETS } from './zzzbg.js';

const FRAME_W = 1920, FRAME_H = 1080;
const PLACED = (kind) => !['group', 'hue', 'levels', 'curves', 'balance', 'adjust-unsupported', 'dark'].includes(kind);
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
const rgbToHex = (c) => '#' + (c || [255, 255, 255]).slice(0, 3).map((v) => Math.round(clamp(v, 0, 255)).toString(16).padStart(2, '0')).join('');

/* ---------- icons: the app's Hugeicons (ui/app/icons.js) ---------- */
const ALIAS = { chevron: 'chevron-right', reset: 'rotate-ccw', download: 'image-down', save: 'folder', undo: 'undo-2', redo: 'redo-2', map: 'scene' };
const ADD_ICON = { text: 'type', badge: 'tag', icon: 'user', arrow: 'arrow', circle: 'circle' };

function svg(name) {
  const s = icon(ALIAS[name] || name, 16) || document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.classList.add('hi');
  return s;
}
function el(tag, attrs = {}, kids = []) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k === 'class') e.className = v;
    else if (k === 'text') e.textContent = v;
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const c of [].concat(kids)) if (c != null && c !== false) e.append(c);
  return e;
}
const iconBtn = (name, title, onclick, cls = '') => el('button', { class: 'ht-ib ' + cls, type: 'button', title, 'aria-label': title, onclick }, [svg(name)]);
const button = (label, onclick, { icon, cls = '', title } = {}) => el('button', { class: 'ht-btn ' + cls, type: 'button', title, onclick }, [icon ? svg(icon) : null, label]);

let cssAdded = false;
function addCss() {
  if (cssAdded || document.querySelector('link[data-hthumb]')) return;
  cssAdded = true;
  document.head.append(el('link', { rel: 'stylesheet', href: new URL('./editor.css', import.meta.url).href, 'data-hthumb': '' }));
}

// which skin's character the Rust session holds, per game (it keeps one between openings)
const renderedFor = new Map();

export async function openThumbnailEditor(host, opts = {}) {
  addCss();
  const invoke = opts.invoke || ((c, a, o) => window.__TAURI__.core.invoke(c, a, o));
  const game = opts.game === 'deadlock' ? 'deadlock' : 'league';
  const root = opts.root || '';
  const engine = opts.engine || null;
  const T = { tpl: null, model: new Map(), cat: null, edits: {}, accent: null, selected: null, layers: [], swatches: [], previews: new Map(), safe: false, closed: false };
  const listeners = [];
  const on = (target, ev, fn, o) => { target.addEventListener(ev, fn, o); listeners.push(() => target.removeEventListener(ev, fn, o)); };

  /* ---------- the frame of the editor ---------- */
  const docked = !!(opts.panes?.left && opts.panes?.right);
  host.replaceChildren();
  const list = el('div', { class: 'ht-list' });
  const addBtn = el('button', { type: 'button', class: 'ht-add', title: 'Add\nText, a badge, the icon, an arrow or a circle', onclick: (e) => { e.stopPropagation(); toggleAddMenu(); } }, [svg('plus'), 'Add']);
  const pic = el('canvas', { width: FRAME_W, height: FRAME_H });
  const view = el('canvas', { class: 'ht-view' });
  const overlay = el('canvas', { class: 'ht-overlay' });
  const busyBar = el('b');
  const busyText = el('span');
  const busyBox = el('div', { class: 'ht-busy', hidden: true }, [busyText, el('i', {}, [busyBar])]);
  const frame = el('div', { class: 'ht-frame' }, [view, overlay, busyBox]);
  const fit = el('div', { class: 'ht-fit' }, [frame]);
  const toasts = el('div', { class: 'ht-toasts' });
  // undo, redo and export live in the app's own floating bar and export bar when docked; on its own the editor
  // has a bar of its own for them
  let undoBtn = null, redoBtn = null, props, root_, exportBar = null;
  const parts = [];
  if (docked) {
    // the app's panels: the layer list and its Add button left, the settings right, export under them, the
    // picture where the 3D view was
    root_ = el('div', { class: 'hthumb ht-app', tabindex: '-1' }, [el('section', { class: 'ht-stage' }, [fit]), toasts]);
    const lh = opts.panes.left.querySelector(':scope > h2:not(.ts-head)');
    (lh || opts.panes.left).append(addBtn);
    opts.panes.left.append(list);
    parts.push(addBtn, list);
    props = opts.panes.right;
    if (opts.panes.bar) {
      exportBar = opts.panes.bar;
      exportBar.replaceChildren();
      ui.buttons(exportBar, [{ label: 'Save to Footages', primary: true, icon: 'folder', onClick: () => saveToFootages(), title: "Save to Footages\nSaves Thumbnail.png in the skin's Footages folder (Ctrl E)" }]);
      // rendering the character again lives with the character (its layer's Pose buttons), not here
      ui.buttons(exportBar, [
        { label: 'Export PNG…', onClick: () => exportPng(), title: 'Export PNG\nSaves the thumbnail as a 1920 × 1080 PNG where you pick' },
      ]);
    }
    host.append(root_);
  } else {
    undoBtn = iconBtn('undo', 'Undo (Ctrl Z)', () => undo(-1));
    redoBtn = iconBtn('redo', 'Redo (Ctrl Y)', () => undo(1));
    const bar = el('div', { class: 'ht-bar' }, [
      undoBtn, redoBtn,
      iconBtn('reset', 'Start over: every layer as the template has it', () => resetAll()),
      el('span', { class: 'grow' }),
      button('Export PNG', () => exportPng(), { icon: 'download' }),
      button('Save to Footages', () => saveToFootages(), { icon: 'save', cls: 'main' }),
    ]);
    props = el('div', { class: 'pane ht-props' });
    const left = el('aside', { class: 'ht-left' }, [el('h2', {}, [el('span', { text: 'Layers' }), addBtn]), list]);
    root_ = el('div', { class: 'hthumb', tabindex: '-1' }, [left, el('section', { class: 'ht-stage' }, [bar, fit]), el('aside', { class: 'ht-right' }, [props]), toasts]);
    host.append(root_);
  }
  const scroller = () => props.closest('.body') || props.parentElement || props;
  const vctx = view.getContext('2d');
  const octx = overlay.getContext('2d');
  const pctx = pic.getContext('2d');

  function toast(message, kind = '', action = null) {
    if (opts.toast) return opts.toast(message, kind, action);
    const t = el('div', { class: 'ht-toast ' + kind }, [el('span', { text: message }), action ? button(action.label, () => { action.run(); t.remove(); }) : null]);
    toasts.append(t);
    setTimeout(() => t.remove(), action ? 7000 : 4500);
  }
  function busy(text, progress = null) {
    busyBox.hidden = !text;
    busyText.textContent = text || '';
    busyBox.classList.toggle('spin', progress == null);
    busyBar.style.width = progress == null ? '' : Math.round(progress * 100) + '%';
  }

  /* ---------- sizing: the picture keeps 16:9 inside the stage ---------- */
  const ro = new ResizeObserver(() => layout());
  ro.observe(fit);
  function layout() {
    const r = fit.getBoundingClientRect(), pad = 48;
    const w = Math.max(160, Math.min(r.width - pad, (r.height - pad) * 16 / 9));
    frame.style.width = Math.round(w) + 'px';
    frame.style.height = Math.round(w * 9 / 16) + 'px';
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    for (const c of [view, overlay]) {
      const cw = Math.round(w * dpr), ch = Math.round(w * 9 / 16 * dpr);
      if (c.width !== cw || c.height !== ch) { c.width = cw; c.height = ch; }
    }
    paintView();
  }
  function paintView() {
    vctx.imageSmoothingQuality = 'high';
    vctx.drawImage(pic, 0, 0, view.width, view.height);
    paintOverlay();
  }

  /* ---------- template and session ---------- */
  const edit = (id) => (id === '__dark' ? (T.edits.__dark ||= {}) : id === '__zzz' ? (T.edits.__zzz ||= {}) : (T.edits[id] ||= {}));
  const extras = () => T.edits.__extras || [];
  const extraDef = (id) => extras().find((d) => d.id === id) || null;
  const setDef = (id, patch) => { T.edits.__extras = extras().map((d) => (d.id === id ? { ...d, ...patch } : d)); };
  const info = (id) => T.layers.find((l) => l.id === id) || null;
  const modelOf = (id) => T.model.get(id) || null;
  const isRender = (id) => id && id === T.tpl?.renderLayer;
  const isBg = (id) => id && id === T.tpl?.bgLayer;
  const designHex = () => rgbToHex(T.cat?.design || [239, 131, 156]);
  const settingsKey = 'thumb.' + root.toLowerCase();

  async function loadTemplate() {
    busy('Reading the thumbnail template');
    try {
      T.tpl = await invoke('thumb_template', { game });
    } finally { busy(null); }
    T.cat = T.tpl.catalog;
    const walk = (ls) => { for (const L of ls || []) { T.model.set(L.id, L); walk(L.children); } };
    walk(T.tpl.model.layers);
    if (T.tpl.missingFonts?.length) toast('Not installed, so shown in a stand-in font: ' + T.tpl.missingFonts.join(', '), 'error');
  }
  async function restore() {
    let s = null;
    try { s = root ? await invoke('settings_get', { key: settingsKey }) : null; } catch { /* none */ }
    if (s && typeof s === 'object' && s.edits) {
      T.edits = s.edits || {};
      T.accent = s.accent || null;
      return;
    }
    // a skin seen the first time: its own names in the titles (and the accent it was sent to After Effects with)
    const names = await invoke('thumb_names', { game, edits: {}, champion: opts.champion || null, skin: opts.skin || null });
    T.edits = names.firstEdits || {};
    T.accent = opts.accent || null;
  }
  let saveTimer = 0;
  function save() {
    clearTimeout(saveTimer);
    if (!root) return;
    invoke('settings_set', { key: settingsKey, value: { edits: T.edits, accent: T.accent } }).catch(() => {});
  }
  const saveSoon = () => { clearTimeout(saveTimer); saveTimer = setTimeout(save, 400); };

  /* ---------- drawing: Rust draws, the newest edits win ---------- */
  // Rust writes the part of the picture that changed into memory it shares with the page; without that (an old
  // WebView2) the pixels come with the answer.
  let shared = null;
  async function shareMemory() {
    const wv = window.chrome?.webview;
    if (!wv?.addEventListener) return;
    const id = 'thumb' + Date.now().toString(36) + Math.random().toString(36).slice(2);
    let stopWaiting;
    const got = new Promise((resolve) => {
      on(wv, 'sharedbufferreceived', (e) => { if (e.additionalData?.huss === 'thumb' && e.additionalData.id === id) resolve(e.getBuffer()); });
      stopWaiting = () => resolve(null);
    });
    try {
      await invoke('thumb_shared', { id });
      setTimeout(stopWaiting, 3000);
      const buf = await got;
      if (buf && !T.closed) shared = { buf, image: new ImageData(new Uint8ClampedArray(buf, 0, FRAME_W * FRAME_H * 4), FRAME_W, FRAME_H) };
      else if (buf) wv.releaseBuffer?.(buf);
    } catch (err) { console.info('shared picture memory unavailable:', err); }
  }
  // the ZZZ menu background (zzzbg.js): drawn here and handed to the compositor as the background picture, again
  // whenever its settings (kept in edits.__zzz) change, so the export has it at full size
  let zzzKey = null;
  async function syncZzz() {
    const z = T.edits.__zzz, key = z?.on ? JSON.stringify(z) : null;
    if (key === zzzKey) return;
    zzzKey = key;
    if (!key) {
      if (T.hasZzz) { T.hasZzz = false; T.hasBg = false; await setImage('background', null); whole = true; }
      return;
    }
    const cv = await drawZzz(z, FRAME_W, FRAME_H);
    const d = cv.getContext('2d').getImageData(0, 0, FRAME_W, FRAME_H);
    await setImage('background', new Uint8Array(d.data.buffer), FRAME_W, FRAME_H);
    T.hasZzz = T.hasBg = true;
  }
  /** Something else is the background now (a picture, a map, the template's): the ZZZ menu is off. */
  function zzzOff() {
    if (T.edits.__zzz) T.edits.__zzz.on = false;
    zzzKey = null; T.hasZzz = false;
  }
  let inflight = false, again = false, whole = true, previewTimer = 0;
  async function render() {
    if (!T.tpl || T.closed) return;
    if (inflight) { again = true; return; }
    inflight = true;
    try {
      do {
        again = false;
        await syncZzz();
        const all = whole;
        whole = false;
        const ans = await invoke('thumb_view', { game, edits: T.edits, accent: T.accent, all, shared: !!shared }).catch((err) => { whole = true; throw err; });
        if (T.closed) return;
        const n = new DataView(ans).getUint32(0, true);
        const { area: [x, y, w, h], layers } = JSON.parse(new TextDecoder().decode(new Uint8Array(ans, 4, n)));
        T.layers = layers;
        if (w > 0 && h > 0) {
          if (shared) pctx.putImageData(shared.image, 0, 0, x, y, w, h);
          else pctx.putImageData(new ImageData(new Uint8ClampedArray(ans, 4 + n, w * h * 4), w, h), x, y);
          paintView();
          if (renderedFor.get(game) === root) opts.onDrawn?.();
        } else paintOverlay();
        fillList();
      } while (again);
    } catch (err) {
      toast('The thumbnail could not be drawn: ' + (err?.message || err), 'error');
    } finally { inflight = false; }
    clearTimeout(previewTimer);
    previewTimer = setTimeout(previews, 250);
  }
  async function previews() {
    if (drag || inflight || T.closed) { clearTimeout(previewTimer); previewTimer = setTimeout(previews, 400); return; }
    try {
      const darkAt = { ...(T.edits.__dark || {}) };
      const out = await invoke('thumb_previews', { game, edits: T.edits, accent: T.accent });
      for (const p of out) T.previews.set(p.id, p.png);
      const dk = out.find((p) => p.id === '__dark');
      if (dk) measureDark(dk.png, darkAt);
      paintPreviews();
    } catch { /* the list keeps its old previews */ }
  }

  let raf = 0;
  /** Something changed: draw again (once per frame at most), keep it, and make it an undo step once it settles. */
  function changed({ picture = true, panel = false } = {}) {
    if (panel) fillProps();
    if (picture) {
      if (!raf) raf = requestAnimationFrame(() => { raf = 0; render(); });
      saveSoon();
      scheduleStep();
      syncUndo();
      opts.onChange?.({ edits: T.edits, accent: T.accent });
    } else paintOverlay();
  }

  /* ---------- undo (Ctrl Z / Ctrl Y): a step once a change settles; one drag or one word is one step ---------- */
  const hist = { list: [], at: -1, restoring: false };
  let stepTimer = 0;
  const snapshot = () => JSON.stringify({ edits: T.edits, accent: T.accent });
  function step() {
    clearTimeout(stepTimer);
    if (hist.restoring || !T.tpl) return;
    const s = snapshot();
    if (hist.list[hist.at] === s) return;
    hist.list.length = hist.at + 1;
    hist.list.push(s);
    if (hist.list.length > 100) hist.list.shift();
    hist.at = hist.list.length - 1;
    syncUndo();
  }
  function scheduleStep() { if (hist.restoring) return; clearTimeout(stepTimer); if (!drag) stepTimer = setTimeout(step, 350); }
  function undo(dir) {
    if (posing()) return;
    step();
    const i = hist.at + dir;
    if (i < 0 || i >= hist.list.length) return;
    hist.at = i;
    hist.restoring = true;
    const s = JSON.parse(hist.list[i]);
    T.edits = s.edits || {};
    T.accent = s.accent || null;
    if (T.selected && T.selected !== '__dark' && T.selected !== '__zzz' && !info(T.selected) && !extraDef(T.selected)) T.selected = null;
    fillProps();
    render();
    save();
    hist.restoring = false;
    syncUndo();
  }
  /** dir -1: something to undo (also a change that is not a step yet), 1: to redo. */
  function canUndo(dir) {
    const open = hist.at >= 0 && hist.list[hist.at] !== snapshot();
    return dir < 0 ? hist.at > 0 || open : !open && hist.at < hist.list.length - 1;
  }
  function syncUndo() {
    if (undoBtn) { undoBtn.disabled = !canUndo(-1); redoBtn.disabled = !canUndo(1); }
    opts.onHistory?.();
  }
  function resetAll() {
    const keep = {};
    // the words stay (they are the skin's names), everything else goes back to the template
    for (const id of [T.tpl?.title, T.tpl?.sub]) if (id && T.edits[id]?.text != null) keep[id] = { text: T.edits[id].text };
    T.edits = keep;
    T.accent = null;
    T.selected = null;
    changed({ panel: true });
    toast('Back to the template. Ctrl Z brings your changes back.');
  }

  /* ---------- picking, dragging, scaling on the picture ---------- */
  function docPoint(ev) {
    const r = overlay.getBoundingClientRect();
    return [((ev.clientX - r.left) / r.width) * FRAME_W, ((ev.clientY - r.top) / r.height) * FRAME_H];
  }
  const selBox = () => {
    if (T.selected === '__dark') return darkBox();
    const L = T.selected ? info(T.selected) : null;
    return L && !L.hidden && L.bounds && PLACED(L.kind) ? L.bounds : null;
  };
  /* The dark shape has no box from Rust: it is measured from its list tile (the whole frame, white where it
     darkens), then moved and sized with its settings as they are now, so it follows a drag at once. */
  let darkSeen = null; // { box, at: the __dark settings the tile was made with }
  function measureDark(png, at) {
    if (darkSeen?.png === png) { darkSeen.at = at; return; }
    const img = new Image();
    img.onload = () => {
      if (T.closed) return;
      const tw = img.width, th = img.height, c = el('canvas', { width: tw, height: th }), g = c.getContext('2d');
      g.drawImage(img, 0, 0);
      const a = g.getImageData(0, 0, tw, th).data;
      // the tile holds the frame letterboxed: only its whole pixels inside the frame are read (the half-covered
      // edge rows stay white)
      const k = Math.min(tw / FRAME_W, th / FRAME_H), ox = (tw - FRAME_W * k) / 2, oy = (th - FRAME_H * k) / 2;
      const [cx0, cy0, cx1, cy1] = [Math.ceil(ox), Math.ceil(oy), Math.floor(tw - ox) - 1, Math.floor(th - oy) - 1];
      const at_ = (x, y) => a[(y * tw + x) * 4 + 3];
      let top = 0;
      for (let y = cy0; y <= cy1; y++) for (let x = cx0; x <= cx1; x++) top = Math.max(top, at_(x, y));
      // where it is at least a third as dark as its darkest
      let x0 = tw, y0 = th, x1 = -1, y1 = -1;
      for (let y = cy0; y <= cy1; y++) for (let x = cx0; x <= cx1; x++) if (top && at_(x, y) >= top / 3) { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); }
      const box = x1 < 0 ? null : { x: (x0 - ox) / k, y: (y0 - oy) / k, w: (x1 + 1 - x0) / k, h: (y1 + 1 - y0) / k };
      darkSeen = { png, box, at };
      paintOverlay();
    };
    img.src = png;
  }
  function darkBox() {
    if (!darkSeen?.box || info('__dark')?.hidden || T.edits.__dark?.hidden) return null;
    // the shape is scaled about the frame's middle, then moved (editor.rs dark_mask)
    const was = darkSeen.at, now = T.edits.__dark || {};
    const s0 = was.scale ?? 1, s1 = now.scale ?? 1;
    const map = (p, off0, off1, half) => (s1 * ((p - off0 - half * (1 - s0)) / s0)) + off1 + half * (1 - s1);
    const b = darkSeen.box;
    const x = map(b.x, was.x || 0, now.x || 0, FRAME_W / 2), y = map(b.y, was.y || 0, now.y || 0, FRAME_H / 2);
    return { x, y, w: b.w * s1 / s0, h: b.h * s1 / s0 };
  }
  function handleAt(x, y) {
    const b = selBox();
    if (!b) return null;
    const k = overlay.getBoundingClientRect().width / FRAME_W, tol = 9 / k;
    // the handles are drawn on the part inside the picture
    const x0 = Math.max(0, b.x), y0 = Math.max(0, b.y), x1 = Math.min(FRAME_W, b.x + b.w), y1 = Math.min(FRAME_H, b.y + b.h);
    const corners = [[x0, y0, 0], [x1, y0, 1], [x1, y1, 2], [x0, y1, 3]];
    return corners.find(([cx, cy]) => Math.abs(x - cx) <= tol && Math.abs(y - cy) <= tol) || null;
  }
  let drag = null;
  on(overlay, 'pointerdown', async (ev) => {
    if (!T.tpl || ev.button !== 0) return;
    root_.focus({ preventScroll: true });
    try { overlay.setPointerCapture(ev.pointerId); } catch { /* a synthetic event */ }
    const [x, y] = docPoint(ev);
    const h = handleAt(x, y);
    if (h) {
      const b = selBox(), cx = b.x + b.w / 2, cy = b.y + b.h / 2, e = edit(T.selected);
      drag = { kind: 'scale', id: T.selected, cx, cy, d0: Math.max(4, Math.hypot(x - cx, y - cy)), s0: e.scale ?? 1 };
      return;
    }
    // with the dark shape picked in the list, dragging anywhere moves it (it sits behind everything you could click)
    const pending = { kind: 'move', id: null, x, y, last: [x, y] };
    drag = pending;
    let id = T.selected === '__dark' ? '__dark' : null;
    if (!id) {
      try { id = await invoke('thumb_pick', { game, edits: T.edits, x, y }); } catch { id = null; }
      id ||= T.selected;
    }
    if (drag !== pending) return; // let go before the pick came back
    if (!id) { drag = null; return; }
    const e = edit(id);
    Object.assign(pending, { id, ox: e.x || 0, oy: e.y || 0 });
    select(id);
    applyDrag();
  });
  function applyDrag() {
    if (!drag?.id) return;
    const [x, y] = drag.last, e = edit(drag.id);
    if (drag.kind === 'move') {
      e.x = Math.round(drag.ox + x - drag.x);
      e.y = Math.round(drag.oy + y - drag.y);
    } else {
      e.scale = Math.round(clamp(drag.s0 * Math.hypot(x - drag.cx, y - drag.cy) / drag.d0, 0.1, 5) * 1000) / 1000;
    }
    changed();
  }
  on(overlay, 'pointermove', (ev) => {
    const [x, y] = docPoint(ev);
    if (drag) { drag.last = [x, y]; applyDrag(); return; }
    // the cursor says what a press would do
    const h = handleAt(x, y);
    overlay.className = 'ht-overlay ' + (h ? (h[2] % 2 ? 'scale2' : 'scale') : T.selected ? 'move' : '');
  });
  const stop = () => { if (drag) { drag = null; step(); refreshPanel(); } };
  // a double-click on the character: pose it in 3D
  on(overlay, 'dblclick', async (ev) => {
    if (!T.tpl || posing()) return;
    const [x, y] = docPoint(ev);
    let id = null;
    try { id = await invoke('thumb_pick', { game, edits: T.edits, x, y }); } catch { /* nothing there */ }
    if (isRender(id)) poseIn3D();
  });
  on(overlay, 'pointerup', stop);
  on(overlay, 'pointercancel', stop);
  on(overlay, 'wheel', (ev) => {
    if (!T.selected) return;
    ev.preventDefault();
    const e = edit(T.selected);
    e.scale = Math.round(clamp((e.scale ?? 1) * Math.exp(-ev.deltaY * 0.0012), 0.1, 5) * 1000) / 1000;
    changed();
    clearTimeout(wheelPanel);
    wheelPanel = setTimeout(() => refreshPanel(), 300);
  }, { passive: false });
  let wheelPanel = 0;

  function paintOverlay() {
    const W = overlay.width, H = overlay.height, k = W / FRAME_W, dpr = W / (overlay.getBoundingClientRect().width || W);
    octx.clearRect(0, 0, W, H);
    if (T.safe) {
      octx.font = `${Math.round(12 * dpr)}px "Segoe UI", system-ui, sans-serif`;
      octx.textAlign = 'center';
      octx.textBaseline = 'middle';
      for (const s of T.cat?.safe || []) {
        octx.fillStyle = 'rgba(229,105,94,.28)'; octx.fillRect(s.x * k, s.y * k, s.w * k, s.h * k);
        octx.strokeStyle = 'rgba(229,105,94,.9)'; octx.lineWidth = dpr; octx.strokeRect(s.x * k + 0.5, s.y * k + 0.5, s.w * k - 1, s.h * k - 1);
        octx.fillStyle = '#fff'; octx.fillText(s.label, (s.x + s.w / 2) * k, (s.y + s.h / 2) * k);
      }
    }
    const b = selBox();
    if (!b) return;
    // the picked layer: a blue outline and four handles (as the Showcase draws them), inside the picture
    const x0 = Math.max(0, b.x), y0 = Math.max(0, b.y), x1 = Math.min(FRAME_W, b.x + b.w), y1 = Math.min(FRAME_H, b.y + b.h);
    if (x1 <= x0 || y1 <= y0) return;
    const x = Math.round(x0 * k) + 0.5, y = Math.round(y0 * k) + 0.5, w = Math.round((x1 - x0) * k) - 1, h = Math.round((y1 - y0) * k) - 1;
    octx.strokeStyle = '#0485f7';
    octx.lineWidth = 1.5 * dpr;
    octx.strokeRect(x, y, w, h);
    const s = 8 * dpr;
    for (let [cx, cy] of [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]) {
      cx = Math.min(W - s / 2, Math.max(s / 2, cx)); cy = Math.min(H - s / 2, Math.max(s / 2, cy)); // kept whole inside the picture
      octx.fillStyle = '#fcfcfc';
      octx.fillRect(cx - s / 2, cy - s / 2, s, s);
      octx.strokeRect(cx - s / 2, cy - s / 2, s, s);
    }
  }

  function select(id) {
    if (T.selected === id) return;
    step();
    T.selected = id;
    fillList();
    fillProps();
    paintOverlay();
  }

  /* ---------- keyboard: undo, nudge, remove, let go ---------- */
  on(document, 'keydown', (e) => {
    if (T.closed || !root_.isConnected || posing()) return;
    const t = e.target;
    const typing = (t instanceof HTMLInputElement && !['range', 'checkbox', 'color', 'button'].includes(t.type)) || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement;
    if (typing) return;
    const ctrl = e.ctrlKey || e.metaKey;
    if (!docked && ctrl && (e.code === 'KeyY' || (e.code === 'KeyZ' && e.shiftKey))) { e.preventDefault(); undo(1); return; }
    if (!docked && ctrl && e.code === 'KeyZ') { e.preventDefault(); undo(-1); return; }
    if (ctrl || e.altKey) return;
    if (e.key === 'Escape' && T.selected) { select(null); return; }
    if ((e.key === 'Delete' || e.key === 'Backspace') && extraDef(T.selected)) { e.preventDefault(); removeExtra(T.selected); return; }
    if (e.code === 'KeyH' && T.selected && T.selected !== '__dark' && info(T.selected)) {
      e.preventDefault();
      const cur = !!info(T.selected).hidden;
      edit(T.selected).hidden = !cur;
      info(T.selected).hidden = !cur;
      fillList(); changed();
      return;
    }
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (d && T.selected && root_.contains(document.activeElement)) {
      e.preventDefault();
      const ed = edit(T.selected), k = e.shiftKey ? 10 : 1;
      ed.x = (ed.x || 0) + d[0] * k; ed.y = (ed.y || 0) + d[1] * k;
      changed();
    }
  });
  on(document, 'pointerdown', (e) => { if (menu && !menu.contains(e.target) && !addBtn.contains(e.target)) closeMenu(); });

  /* ---------- the layer list ---------- */
  const rows = new Map();
  let listKey = '', templateOpen = false;
  const LABELS = { curves: 'Colour curves', balance: 'Colour balance', fill: 'Side fade' };
  // the template's two "BG" layers by what they are: the picture (a map or your own) and the dark one under it,
  // which shows where the dark shape cuts the picture away
  const RENAME = { Background: 'Background picture', Backdrop: 'Dark backdrop' };
  // "Side Fade" -> "Side fade" (names typed in Photoshop); all-caps words stay
  const sentence = (s) => String(s).replace(/(\s)([A-Z])([a-z]+)/g, (m, sp, a, b) => sp + a.toLowerCase() + b);
  function labelOf(L) {
    const base = baseLabel(L);
    if (L.section) return base;
    // the template's own layers with the same name are told apart by number, top to bottom as listed
    const same = T.layers.filter((l) => !l.section && !['group', 'adjust-unsupported'].includes(l.kind) && baseLabel(l) === base).reverse();
    return same.length > 1 ? `${base} ${same.findIndex((l) => l.id === L.id) + 1}` : base;
  }
  function baseLabel(L) {
    if (L.id === '__dark') return 'Dark shape';
    // the template's titles by their part, not their words (both say the champion's name the first time)
    if (L.id === T.tpl?.title) return 'Title';
    if (L.id === T.tpl?.sub) return 'Subtitle';
    if (L.section) return L.label;
    const name = LABELS[L.kind] && /[^\x00-\x7f]/.test(L.name) ? LABELS[L.kind] : L.label || L.name;
    return RENAME[name] || sentence(name);
  }
  function sections() {
    const ls = T.layers;
    const pick = (s) => ls.filter((l) => l.section === s);
    return [
      { cap: 'Added', rows: pick('Added').reverse() },
      { cap: 'Text', rows: pick('Text').reverse() },
      { cap: 'Character', rows: pick('Character') },
      { cap: 'Shape', rows: pick('Shape') },
      { cap: 'Template', fold: true, rows: ls.filter((l) => !l.section && !['group', 'adjust-unsupported'].includes(l.kind)).reverse() },
    ].filter((s) => s.rows.length);
  }
  function fillList() {
    if (!T.layers.length) return;
    const secs = sections();
    const key = secs.map((s) => s.cap + ':' + s.rows.map((r) => r.id).join(',')).join('|') + (templateOpen ? '+' : '');
    if (key !== listKey) {
      listKey = key;
      rows.clear();
      const global = el('div', { class: 'ht-row global', role: 'button', tabindex: '0', onclick: () => select(null) }, [
        el('span', { class: 'ht-pv' }, [svg('sliders')]), el('span', { class: 'ht-nm', text: 'Thumbnail settings' }),
      ]);
      rows.set(null, { row: global });
      list.replaceChildren(el('div', { class: 'ht-sect' }, [global]), ...secs.map((s) => {
        // the count as the app's chips; a folding section has the app's arrow at the right end
        const cap = el('div', { class: 'ht-cap' + (s.fold ? ' fold' + (templateOpen ? ' open' : '') : '') },
          [el('span', { class: 'ht-ct', text: s.cap }), el('span', { class: 'ht-n', text: String(s.rows.length) }), s.fold ? svg('chevron-down') : null]);
        if (s.fold) {
          Object.assign(cap, { role: 'button', tabIndex: 0, title: templateOpen ? 'Hide the template\'s own layers' : 'Show the template\'s own layers' });
          cap.setAttribute('aria-expanded', String(templateOpen));
          const flip = (keys) => { templateOpen = !templateOpen; listKey = ''; fillList(); if (keys) list.querySelector('.ht-cap.fold')?.focus(); };
          cap.addEventListener('click', () => flip(false));
          cap.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); flip(true); } });
        }
        const kids = s.fold && !templateOpen ? [] : s.rows.map(rowOf);
        return el('div', { class: 'ht-sect' }, [cap, ...kids]);
      }));
      paintPreviews();
    }
    for (const [id, r] of rows) {
      r.row.classList.toggle('on', T.selected === id);
      if (!r.L) continue;
      const L = info(id) || r.L;
      r.nm.textContent = labelOf(L);
      if (r.hid !== !!L.hidden) { // only when it changed: this runs after every redraw
        r.hid = !!L.hidden;
        r.row.classList.toggle('off', r.hid);
        r.eye.replaceChildren(svg(r.hid ? 'eye-off' : 'eye'));
        r.eye.title = r.hid ? 'Show' : 'Hide';
      }
    }
  }
  function rowOf(L) {
    const eye = iconBtn(L.hidden ? 'eye-off' : 'eye', L.hidden ? 'Show' : 'Hide', (ev) => {
      ev.stopPropagation();
      const cur = info(L.id)?.hidden ?? L.hidden;
      edit(L.id).hidden = !cur;
      const li = info(L.id); if (li) li.hidden = !cur;
      fillList();
      changed();
    }, 'sm');
    const pv = el('span', { class: 'ht-pv' });
    if (!L.section) pv.append(svg(PLACED(L.kind) ? 'image' : 'sliders'));
    else if (L.id === '__dark') pv.append(svg('shape'));
    const nm = el('span', { class: 'ht-nm', text: labelOf(L) });
    const pose = isRender(L.id) && opts.ctx ? iconBtn('pose', 'Pose in 3D', (ev) => { ev.stopPropagation(); poseIn3D(); }, 'sm') : null;
    const tip = L.id === '__dark' ? 'Dark shape\nDarkens the background behind the character' : labelOf(L);
    const row = el('div', { class: 'ht-row', role: 'button', tabindex: '0', title: tip }, [pv, nm, pose, eye]);
    row.addEventListener('click', () => select(L.id));
    row.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); select(L.id); } });
    rows.set(L.id, { row, nm, eye, pv, L });
    return row;
  }
  function paintPreviews() {
    for (const [id, r] of rows) {
      const png = T.previews.get(id);
      if (!png || !r.pv) continue;
      const img = r.pv.querySelector('img') || el('img', { alt: '' });
      if (img.src !== png) img.src = png;
      if (!img.isConnected) r.pv.replaceChildren(img);
    }
  }

  /* ---------- add menu ---------- */
  let menu = null;
  function closeMenu() { menu?.remove(); menu = null; }
  function toggleAddMenu() {
    if (menu) { closeMenu(); return; }
    // the app's dropdown look: a popover under the button, its right edge on the button's
    const adds = T.cat?.adds || {};
    menu = el('div', { class: 'pop ht-addmenu', role: 'menu' }, Object.entries(adds).map(([name, a]) =>
      el('div', { class: 'pop-option', role: 'menuitem', onclick: () => { closeMenu(); add(name); } }, [svg(ADD_ICON[a.make.type] || 'plus'), el('span', { class: 'pop-option-label', text: a.label })])));
    document.body.append(menu);
    const r = addBtn.getBoundingClientRect();
    menu.style.left = Math.max(8, Math.min(r.right - menu.offsetWidth, innerWidth - menu.offsetWidth - 8)) + 'px';
    menu.style.top = (r.bottom + 6) + 'px';
  }
  async function add(name) {
    const make = T.cat.adds[name]?.make;
    if (!make) return;
    const def = { ...make, id: 'x' + Date.now().toString(36) };
    if (def.type === 'icon') await ensureIcon();
    T.edits.__extras = [...extras(), def];
    step();
    T.selected = def.id;
    changed({ panel: true });
  }
  function removeExtra(id) {
    T.edits.__extras = extras().filter((d) => d.id !== id);
    delete T.edits[id];
    if (T.selected === id) T.selected = null;
    changed({ panel: true });
  }

  /* ---------- controls: the app's own boxes (ui/app/ui.js), bound to get / set ---------- */
  // Their refreshers go into `live`, which is emptied with the panel, never into the app's list.
  const live = new Set();
  const refreshPanel = () => { for (const f of live) f(); };
  const bind = (get, set) => ({ get v() { return get(); }, set v(x) { set(x); } });
  const fmtOf = (fmt) => (fmt === 'pct' ? (v) => Math.round(v * 100) + '%' : (v) => (Math.round(v * 100) / 100) + (fmt || ''));
  const group = (host, title) => ui.group(host, title);
  /** fmt: 'pct' | a unit (' px', '°'). */
  function slider(g, label, get, set, { min, max, step: inc = 1, fmt = '', title } = {}) {
    return ui.slider(g, label, bind(get, set), 'v', { min, max, step: inc, format: fmtOf(fmt), title, onChange: () => changed() });
  }
  const color = (g, label, get, set) => ui.color(g, label, bind(get, set), 'v', { onChange: () => changed() });
  const select_ = (g, label, options, get, set) => ui.select(g, label, bind(() => get() ?? options[0]?.[0], set), 'v', options, { onChange: () => changed() });
  /** picture: false for what only changes the view (the YouTube marks). */
  const toggle = (g, label, get, set, title, { picture = true } = {}) => ui.toggle(g, label, bind(get, set), 'v', { title, onChange: () => changed({ picture }) });
  /** A choice of one, edge to edge. */
  const seg = (g, options, get, set) => ui.buttons(g, options.map(([v, l]) => ({ label: l, isOn: () => String(get()) === String(v), onClick: () => { set(v); changed(); refreshPanel(); } })), { seg: true });
  function words(g, label, get, set) {
    const input = el('input', { type: 'text', spellcheck: 'false', 'aria-label': label });
    input.value = get();
    input.addEventListener('input', () => { set(input.value); changed(); });
    input.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter' || e.key === 'Escape') input.blur(); });
    live.add(() => { if (document.activeElement !== input) input.value = get(); });
    g.append(el('label', { class: 'ctl box text' }, [el('span', { class: 'lbl', text: label }), input]));
    return input;
  }
  const num = (v, d) => (Number.isFinite(v) ? v : d);
  /** The pane's heading, an action on its right (as the app's "Adjust pose  Reset"). */
  function head(title, action) {
    props.append(el('h2', {}, [el('span', { text: title }), action ? el('button', { type: 'button', text: action.label, title: action.title || null, onclick: action.run }) : null]));
  }

  /* ---------- fonts: every installed one, searchable ---------- */
  let fontList = null; // [full name] once read (the first read of a big font folder takes seconds)
  const loadFonts = () => (fontList ||= invoke('thumb_fonts').then((l) => l.map((s) => s.trim()).filter((s) => /^[\p{L}\p{N}]/u.test(s))).catch(() => []));
  /** A dropdown row for a font: get() the name or undefined (the default), set(name or undefined). */
  function fontPick(g, get, set, { none = "Template's font", sample = () => 'Aa' } = {}) {
    const value = el('span', { class: 'select-value' });
    const chev = icon('chevron-down', 16); chev.classList.add('select-chevron');
    const trig = el('button', { type: 'button', class: 'select-trigger', 'aria-haspopup': 'listbox' }, [value, chev]);
    const show = () => { value.textContent = get() || none; };
    show(); live.add(show);
    trig.addEventListener('click', () => openFonts(trig, get, (v) => { set(v); show(); changed(); }, none, (sample() || 'Aa').trim().toUpperCase().slice(0, 12)));
    g.append(el('div', { class: 'ctl box pick' }, [el('span', { class: 'lbl', text: 'Font' }), trig]));
  }
  let fontPop = null;
  // each font shown in itself: an @font-face per font (local() finds an installed font by its full name), made
  // when its row is first drawn
  const faces = new Map();
  let faceSheet = null;
  const faceOf = (name) => {
    if (!faces.has(name)) {
      faceSheet ||= document.head.appendChild(el('style', { 'data-hthumb-fonts': '' })).sheet;
      const fam = 'htf' + faces.size;
      try { faceSheet.insertRule(`@font-face { font-family: "${fam}"; src: local("${name.replace(/["\\]/g, '')}"); }`, faceSheet.cssRules.length); } catch { /* an odd name: no sample */ }
      faces.set(name, fam);
    }
    return faces.get(name);
  };
  function closeFonts() { if (!fontPop) return; fontPop.close(); fontPop = null; }
  function openFonts(trig, get, pick, none, sample = 'Aa') {
    if (fontPop?.trig === trig) { closeFonts(); return; }
    closeFonts();
    const q = el('input', { type: 'text', placeholder: 'Search fonts', spellcheck: 'false', 'aria-label': 'Search fonts' });
    const search = el('label', { class: 'search-box' }, [icon('search', 16), q]);
    const rows = el('div', { class: 'ht-fonts', role: 'listbox' });
    const pop = el('div', { class: 'pop ht-fontpop' }, [search, rows]);
    const suggested = (T.cat?.fonts || []).map(([v, l]) => [v, l]);
    const row = (v, label) => {
      const r = el('div', { class: 'pop-option' + ((get() || undefined) === v ? ' selected' : ''), role: 'option' }, [el('span', { class: 'pop-option-label', text: label })]);
      if (v) r.append(el('span', { class: 'ht-fontsample', text: sample, style: `font-family: "${faceOf(v)}", "Segoe UI", sans-serif` }));
      if ((get() || undefined) === v) { const t = icon('check', 15); t.classList.add('pop-option-tick'); r.append(t); }
      r.addEventListener('click', () => { pick(v); closeFonts(); });
      return r;
    };
    const cap = (t) => el('div', { class: 'ht-fontcap', text: t });
    const MAX = 250; // rows drawn at once; typing narrows the rest
    const fill = (all) => {
      const f = q.value.trim().toLowerCase();
      const hit = (s) => !f || s.toLowerCase().includes(f);
      const kids = [];
      if (!f) kids.push(row(undefined, none));
      const sug = suggested.filter(([, l]) => hit(l));
      if (sug.length) kids.push(cap('Suggested'), ...sug.map(([v, l]) => row(v, l)));
      if (!all) kids.push(cap('Installed'), el('div', { class: 'ht-fontnote', text: 'Reading your fonts…' }));
      else {
        const m = all.filter(hit);
        if (m.length) kids.push(cap('Installed'), ...m.slice(0, MAX).map((n) => row(n, n)));
        if (m.length > MAX) kids.push(el('div', { class: 'ht-fontnote', text: `${m.length - MAX} more. Type to find them.` }));
        if (!m.length && !sug.length) kids.push(el('div', { class: 'ht-fontnote', text: 'No font has that name.' }));
      }
      rows.replaceChildren(...kids);
    };
    let all = null;
    fill(null);
    loadFonts().then((l) => { all = l; if (fontPop?.pop === pop) fill(all); });
    q.addEventListener('input', () => fill(all));
    q.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Escape') { closeFonts(); trig.focus(); }
      if (e.key === 'Enter') rows.querySelector('.pop-option')?.click();
    });
    document.body.append(pop);
    const r = trig.getBoundingClientRect(), w = Math.max(r.width, 260);
    pop.style.width = w + 'px';
    pop.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + 'px';
    const below = innerHeight - r.bottom - 14;
    if (below >= 240) { pop.style.top = (r.bottom + 6) + 'px'; pop.style.maxHeight = Math.min(360, below) + 'px'; }
    else { pop.classList.add('pop-above'); pop.style.bottom = (innerHeight - r.top + 6) + 'px'; pop.style.maxHeight = Math.min(360, r.top - 14) + 'px'; }
    trig.classList.add('open');
    q.focus();
    const onPress = (e) => { if (!pop.contains(e.target) && !trig.contains(e.target)) closeFonts(); };
    document.addEventListener('pointerdown', onPress, true);
    fontPop = { trig, pop, close: () => { pop.remove(); trig.classList.remove('open'); document.removeEventListener('pointerdown', onPress, true); } };
  }

  /** The letters: a plain colour (titles without layer styles) and the user's own gradient over them. */
  function lettersGroup(e, plain) {
    const g = group(props, 'Letters');
    if (plain) color(g, 'Colour', plain.get, plain.set);
    toggle(g, 'Gradient', () => !!e.gradient, (v) => {
      e.gradient = v ? { colors: [T.accent || designHex(), '#ffffff'], angle: 90 } : undefined;
      fillPropsSoon();
    }, 'Gradient\nFills the letters with your own colours, over the style');
    if (!e.gradient) return;
    const cs = () => e.gradient.colors;
    color(g, 'From', () => cs()[0], (v) => { e.gradient.colors = [v, ...cs().slice(1)]; });
    color(g, 'To', () => cs()[cs().length - 1], (v) => { e.gradient.colors = [...cs().slice(0, -1), v]; });
    slider(g, 'Angle', () => num(e.gradient.angle, 90), (v) => { e.gradient.angle = Math.round(v); }, { min: 0, max: 360, fmt: '°', title: 'Angle\n90° runs from the bottom up' });
  }

  /* ---------- the right panel: the picked layer's settings ---------- */
  function fillProps() {
    if (T.closed) return;
    closeFonts();
    const sc = scroller(), keepScroll = sc.scrollTop;
    live.clear();
    props.replaceChildren();
    ui.collect(live, () => build());
    refreshPanel();
    sc.scrollTop = keepScroll;
  }
  function build() {
    const id = T.selected;
    if (id === '__zzz') { zzzProps(); return; }
    const L = id === '__dark' ? { id, kind: 'dark', label: 'Dark shape' } : info(id) || (extraDef(id) ? { id, kind: 'custom', section: 'Added', label: 'Added' } : null);
    if (!L) { globalProps(); return; }
    const def = extraDef(id), M = modelOf(id), e = edit(id);
    head(labelOf(L), def
      ? { label: 'Remove', title: 'Remove (Delete)', run: () => removeExtra(id) }
      : { label: 'Reset', title: 'Reset\nBack to how the template has it', run: () => {
        if (id === '__dark') delete T.edits.__dark;
        else T.edits[id] = M?.kind === 'text' && e.text != null ? { text: e.text } : {};
        changed({ panel: true });
      } });
    if (id === '__dark') { darkProps(); return; }
    if (def) addedProps(def, e);
    else if (M?.kind === 'text') textProps(M, e);
    if (M?.kind === 'hue') {
      const g = group(props, 'Colour');
      slider(g, 'Hue', () => num(e.hue, M.hue ?? 0), (v) => { e.hue = v; }, { min: -180, max: 180, fmt: '°' });
      slider(g, 'Saturation', () => num(e.saturation, M.saturation ?? 0), (v) => { e.saturation = v; }, { min: -100, max: 100 });
      slider(g, 'Lightness', () => num(e.lightness, M.lightness ?? 0), (v) => { e.lightness = v; }, { min: -100, max: 100 });
    }
    if (M?.kind === 'levels') {
      const g = group(props, 'Brightness');
      slider(g, 'Midtones', () => num(e.gamma, M.gamma ?? 1), (v) => { e.gamma = v; }, { min: 0.1, max: 3, step: 0.01, title: 'Midtones\nLower makes the light glow darker and tighter' });
    }
    if (isRender(id)) poseGroup();
    const g = group(props, 'Layer');
    slider(g, 'Opacity', () => num(e.opacity, M?.opacity ?? 1), (v) => { e.opacity = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
    if (PLACED(L.kind)) {
      slider(g, 'Size', () => num(e.scale, 1), (v) => { e.scale = v; }, { min: 0.1, max: 5, step: 0.01, fmt: 'pct' });
      slider(g, 'Move across', () => num(e.x, 0), (v) => { e.x = Math.round(v); }, { min: -1920, max: 1920, fmt: ' px' });
      slider(g, 'Move up/down', () => num(e.y, 0), (v) => { e.y = Math.round(v); }, { min: -1080, max: 1080, fmt: ' px' });
      if (!def && M?.kind !== 'text') toggle(g, 'Mirror', () => !!e.flip, (v) => { e.flip = v || undefined; });
      if (isBg(id) || isRender(id) || (!def && M && M.kind !== 'text')) slider(g, 'Blur', () => num(e.blur, 0), (v) => { e.blur = v; }, { min: 0, max: 40, step: 0.5, fmt: ' px' });
      if (M?.mask && !isBg(id)) toggle(g, 'Use its mask', () => !e.noMask, (v) => { e.noMask = v ? undefined : true; });
    }
    if (isRender(id)) characterProps(e);
    if (isBg(id)) backgroundProps('Picture');
  }

  // nothing picked: the whole thumbnail (title colour, finish, long names, background, YouTube marks)
  function globalProps() {
    head('Thumbnail', { label: 'Start over', title: 'Start over\nEvery layer as the template has it. The words stay', run: () => resetAll() });
    ui.note(props, 'Click the picture to pick, drag to move.');
    accentGroup();
    finishGroup();
    const t = group(props, 'Long names');
    const tx = () => (T.edits.__text ||= {});
    toggle(t, 'Fit into a width', () => (T.edits.__text?.fit ?? true) !== false, (v) => { tx().fit = v; }, 'Fit into a width\nLong champion and skin names get smaller so they stay inside the width');
    slider(t, 'Width', () => num(T.edits.__text?.maxW, 1150), (v) => { tx().maxW = Math.round(v); }, { min: 500, max: 1900, step: 10, fmt: ' px' });
    backgroundProps('Background');
    const v = group(props, 'View');
    toggle(v, "YouTube's marks", () => T.safe, (val) => { T.safe = val; }, "YouTube's marks\nShows where YouTube draws the length and its buttons over a thumbnail. Not saved in the picture", { picture: false });
  }
  function accentGroup() {
    const g = group(props, 'Title colour');
    color(g, 'Accent', () => T.accent || designHex(), (v) => { T.accent = v; });
    const pickC = (c) => { T.accent = c; changed(); refreshPanel(); };
    const dots = el('span', { class: 'ht-dots' }, [
      ...T.swatches.map((c) => el('button', { type: 'button', class: 'ht-dot', style: `--c:${c}`, 'data-c': c, title: c.toUpperCase(), 'aria-label': c.toUpperCase(), onclick: () => pickC(c) })),
      el('button', { type: 'button', class: 'ht-dot tpl', style: `--c:${designHex()}`, title: "The template's pink", 'aria-label': "The template's pink", onclick: () => pickC(null) }),
    ]);
    live.add(() => { for (const b of dots.children) b.classList.toggle('on', b.dataset.c ? T.accent === b.dataset.c : !T.accent); });
    g.append(el('div', { class: 'ctl box ht-swrow', title: T.swatches.length ? 'From the skin\nColours taken from the character, and the template\'s pink' : 'From the skin\nRender the character to get colours from it' }, [el('span', { class: 'lbl', text: 'From the skin' }), dots]));
  }
  function finishGroup() {
    const g = group(props, 'Finish');
    const F = T.cat?.finishes || {};
    const cur = () => T.edits.__finish || {};
    const same = (v) => Object.keys(v).every((k) => Math.abs((cur()[k] ?? (k === 'vignette' || k === 'warmth' ? 0 : 1)) - v[k]) < 1e-6);
    seg(g, Object.entries(F).map(([k, f]) => [k, f.label]), () => Object.entries(F).find(([, f]) => same(f.v))?.[0] ?? '', (k) => {
      if (k === 'none') delete T.edits.__finish; else T.edits.__finish = { ...F[k].v };
    });
    const fin = () => (T.edits.__finish ||= { contrast: 1, saturation: 1, brightness: 1, vignette: 0, warmth: 0 });
    // a slider moved off a preset: the preset row follows (only its buttons, not the whole panel)
    const refreshSeg = () => { const k = Object.keys(F).find((n) => same(F[n].v)); g.querySelectorAll('.seg > button').forEach((b, i) => b.classList.toggle('on', Object.keys(F)[i] === k)); };
    const s = (label, key, d, min, max) => slider(g, label, () => num(cur()[key], d), (v) => { fin()[key] = v; refreshSeg(); }, { min, max, step: 0.01, fmt: 'pct' });
    s('Contrast', 'contrast', 1, 0.5, 1.6);
    s('Saturation', 'saturation', 1, 0, 2);
    s('Brightness', 'brightness', 1, 0.5, 1.5);
    s('Warmth', 'warmth', 0, -1, 1);
    s('Vignette', 'vignette', 0, 0, 1);
  }
  function textProps(M, e) {
    const g = group(props, 'Text');
    words(g, 'Words', () => e.text ?? M.text, (v) => { e.text = v; });
    fontPick(g, () => e.font, (v) => { e.font = v; }, { sample: () => e.text ?? M.text });
    const styles = (T.cat?.titleStyles || []).map((s) => [s.id, s.label]);
    select_(g, 'Style', styles, () => e.style || 'template', (v) => { e.style = v === 'template' ? undefined : v; fillPropsSoon(); });
    const styled = M.effects || (e.style && e.style !== 'template');
    lettersGroup(e, styled ? null : { get: () => e.color || rgbToHex(M.color), set: (v) => { e.color = v; } });
    if (styled) accentGroup();
  }
  const fillPropsSoon = () => setTimeout(fillProps);
  // what was added: its own settings (words, font, colours, angle...)
  function addedProps(d, e) {
    const g = group(props, { text: 'Text', badge: 'Badge', icon: 'Icon', arrow: 'Arrow', circle: 'Circle' }[d.type] || 'Sticker');
    const get = (p) => () => extraDef(d.id)?.[p];
    const set = (p) => (v) => setDef(d.id, { [p]: v });
    const colourPick = (label, p) => {
      const isAccent = () => extraDef(d.id)?.[p] === 'accent';
      color(g, label, () => { const c = extraDef(d.id)?.[p]; return c === 'accent' ? (T.accent || designHex()) : c || '#ffffff'; }, set(p));
      toggle(g, 'Follow title colour', isAccent, (v) => { setDef(d.id, { [p]: v ? 'accent' : (T.accent || designHex()) }); fillPropsSoon(); }, 'Follow title colour\nTakes the accent colour, and changes with it');
    };
    if (d.type === 'text' || d.type === 'badge') words(g, 'Words', () => e.text ?? d.text ?? '', (v) => { e.text = v; });
    if (d.type === 'text') {
      fontPick(g, get('font'), (v) => setDef(d.id, { font: v || 'Goldich-Black' }), { none: 'Goldich Black', sample: () => e.text ?? d.text });
      select_(g, 'Style', (T.cat?.titleStyles || []).filter((s) => s.id !== 'template' && s.id !== 'outline').map((s) => [s.id, s.label]), () => get('style')() || 'white', set('style'));
      lettersGroup(e, { get: () => get('color')() || '#ffffff', set: set('color') });
    }
    if (d.type === 'badge') {
      colourPick('Colour', 'color');
      color(g, 'Letters', () => get('textColor')() || '#ffffff', set('textColor'));
      slider(g, 'Tilt', () => num(get('rot')(), 0), set('rot'), { min: -30, max: 30, fmt: '°' });
    }
    if (d.type === 'icon') { colourPick('Ring', 'ring'); slider(g, 'Size', () => num(get('size')(), 190), set('size'), { min: 60, max: 600, step: 2, fmt: ' px' }); }
    if (d.type === 'arrow') {
      colourPick('Colour', 'color');
      slider(g, 'Angle', () => num(get('angle')(), 0), set('angle'), { min: -180, max: 180, fmt: '°' });
      slider(g, 'Length', () => num(get('len')(), 300), set('len'), { min: 80, max: 900, step: 5, fmt: ' px' });
    }
    if (d.type === 'circle') {
      colourPick('Colour', 'color');
      slider(g, 'Width', () => num(get('w')(), 360), set('w'), { min: 60, max: 1400, step: 5, fmt: ' px' });
      slider(g, 'Height', () => num(get('h')(), 300), set('h'), { min: 60, max: 1000, step: 5, fmt: ' px' });
    }
  }
  // the dark shape: which shape, how dark, how soft and wide, where and how big
  function darkProps() {
    const e = edit('__dark');
    const mode = () => e.mode || (renderedFor.get(game) === root ? 'follow' : 'oval');
    const g = group(props, 'Shape');
    ui.buttons(g, [['oval', 'Template oval'], ['follow', 'Character outline']].map(([v, l]) => ({ label: l, isOn: () => mode() === v, onClick: () => { e.mode = v; changed({ panel: true }); } })), { seg: true });
    slider(g, 'Darkness', () => num(e.amount, 1), (v) => { e.amount = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'Darkness\nHow much of the background it darkens' });
    if (mode() === 'follow') {
      slider(g, 'Softness', () => num(e.soft, 0.85), (v) => { e.soft = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'Softness\nHow gently the dark fades into the background' });
      slider(g, 'Reach', () => num(e.spread, 0.7), (v) => { e.spread = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'Reach\nHow far the dark reaches around the character' });
    }
    const p = group(props, 'Place');
    slider(p, 'Size', () => num(e.scale, 1), (v) => { e.scale = v; }, { min: 0.3, max: 3, step: 0.01, fmt: 'pct' });
    slider(p, 'Move across', () => num(e.x, 0), (v) => { e.x = Math.round(v); }, { min: -1920, max: 1920, fmt: ' px' });
    slider(p, 'Move up/down', () => num(e.y, 0), (v) => { e.y = Math.round(v); }, { min: -1080, max: 1080, fmt: ' px' });
    ui.note(p, 'Drag anywhere on the picture to move it.');
  }
  // the character: render it again, and its shadow, glow and outline
  function poseGroup() {
    const p = group(props, 'Pose');
    ui.buttons(p, [
      opts.ctx ? { label: 'Pose in 3D', icon: 'pose', onClick: () => poseIn3D(), title: 'Pose in 3D\nShows the character in the 3D view, right here. Pick a pose, turn and zoom the camera, then use the view' } : null,
      { label: 'Render again', icon: 'refresh', onClick: () => rerender(), title: 'Render again\nUses the pose, camera and look set up in the 3D view' },
    ].filter(Boolean));
  }
  function characterProps(e) {
    const sh = () => (e.shadow ||= {}), gl = () => (e.glow ||= {}), ol = () => (e.outline ||= {});
    const s = group(props, 'Shadow');
    slider(s, 'Amount', () => num(e.shadow?.amount, 0), (v) => { sh().amount = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
    slider(s, 'Softness', () => num(e.shadow?.size, 30), (v) => { sh().size = v; }, { min: 0, max: 120, fmt: ' px' });
    slider(s, 'Drop', () => num(e.shadow?.drop, 12), (v) => { sh().drop = v; }, { min: 0, max: 80, fmt: ' px' });
    const g = group(props, 'Glow');
    slider(g, 'Amount', () => num(e.glow?.amount, 0), (v) => { gl().amount = v; }, { min: 0, max: 2, step: 0.01, fmt: 'pct' });
    slider(g, 'Size', () => num(e.glow?.size, 40), (v) => { gl().size = v; }, { min: 2, max: 160, fmt: ' px' });
    color(g, 'Colour', () => e.glow?.color || T.accent || '#ffffff', (v) => { gl().color = v; });
    const o = group(props, 'Outline');
    slider(o, 'Width', () => num(e.outline?.size, 0), (v) => { ol().size = v; }, { min: 0, max: 30, step: 0.5, fmt: ' px' });
    color(o, 'Colour', () => e.outline?.color || '#ffffff', (v) => { ol().color = v; });
  }
  function backgroundProps(title) {
    const g = group(props, title);
    ui.buttons(g, [
      { label: 'Use a picture…', onClick: () => pickBackground(), title: 'Use a picture\nA screenshot or any picture. It fills the frame' },
      opts.pickMap ? { label: 'Use a map…', onClick: () => renderScene(), title: 'Use a map\nOne of the scenes, or any spot on the map you walk to' } : null,
    ].filter(Boolean));
    ui.buttons(g, [{ label: T.hasZzz ? 'ZZZ menu settings' : 'ZZZ menu…', icon: 'grid', onClick: () => openZzz(), title: 'ZZZ menu\nGiant striped block letters on black, as the Zenless Zone Zero menu has them, tilted. You change everything' }]);
    if (T.hasBg) ui.buttons(g, [{ label: "Back to the template's", onClick: () => setBackground(null) }]);
  }
  function openZzz() {
    // the name's first word (a mod folder such as phoenix_butterscotch_sweetheart gives PHOENIX)
    const name = String(opts.champion || opts.skin || '').replace(/[_\-.]+/g, ' ').trim().split(/\s+/)[0] || 'BANGBOO';
    const words = [T.cat?.zzzWords?.[0] || 'ZENLESS', 'ZONE ZERO', name.toUpperCase()];
    if (!T.edits.__zzz) T.edits.__zzz = zzzPreset('grey', words);
    T.edits.__zzz.on = true;
    T.selected = '__zzz';
    fillList();
    changed({ panel: true });
  }
  function zzzProps() {
    const z = () => T.edits.__zzz;
    props.append(el('h2', {}, [el('span', { text: 'ZZZ menu' }), el('button', { type: 'button', text: 'Remove', title: 'Remove\nBack to the background it had', onclick: () => { zzzOff(); T.selected = null; changed({ panel: true }); } })]));
    const preset = group(props, 'Look');
    ui.buttons(preset, ZZZ_PRESETS.map(([k, l]) => ({ label: l, isOn: () => z().preset === k, onClick: () => {
      const cur = z();
      T.edits.__zzz = { ...zzzPreset(k, cur.words), seed: cur.seed, small: cur.small, tag: cur.tag };
      changed({ panel: true });
    } })), { seg: true });
    ui.buttons(preset, [{ label: 'Shuffle', icon: 'refresh', onClick: () => { z().seed = 1 + Math.floor(Math.random() * 9999); changed(); }, title: 'Shuffle\nSlides each row of letters to a new place' }]);
    const w = group(props, 'Big words');
    for (let i = 0; i < 3; i++) words(w, 'Line ' + (i + 1), () => z().words[i] ?? '', (v) => { z().words[i] = v; });
    words(w, 'Tag', () => z().tag ?? '', (v) => { z().tag = v; });
    fontPick(w, () => z().wordFont || undefined, (v) => { z().wordFont = v || ''; }, { none: 'Block letters', sample: () => z().words[0] });
    slider(w, 'Size', () => z().wordSize, (v) => { z().wordSize = Math.round(v); }, { min: 80, max: 600, fmt: ' px' });
    slider(w, 'Gap', () => z().gap, (v) => { z().gap = Math.round(v); }, { min: 0, max: 60, fmt: ' px', title: 'Gap\nThe black between letters and rows' });
    slider(w, 'Corner radius', () => z().radius, (v) => { z().radius = Math.round(v); }, { min: 0, max: 60, fmt: ' px' });
    color(w, 'Letter colour', () => z().tileColor, (v) => { z().tileColor = v; });
    color(w, 'Backdrop', () => z().backdrop, (v) => { z().backdrop = v; });
    const sm = group(props, 'Small text');
    for (let i = 0; i < 4; i++) words(sm, 'Line ' + (i + 1), () => z().small[i] ?? '', (v) => { z().small[i] = v; });
    fontPick(sm, () => z().smallFont || undefined, (v) => { z().smallFont = v || ''; }, { none: 'Bahnschrift', sample: () => z().small[0] });
    slider(sm, 'Size', () => z().smallSize, (v) => { z().smallSize = Math.round(v); }, { min: 10, max: 80, fmt: ' px' });
    slider(sm, 'Opacity', () => z().smallOpacity, (v) => { z().smallOpacity = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
    const st = group(props, 'Carbon stripes');
    seg(st, [['lines', 'Lines'], ['cross', 'Cross'], ['dots', 'Dots']], () => z().stripeKind || 'lines', (v) => { z().stripeKind = v; });
    seg(st, [['letters', 'Letters'], ['all', 'Everything']], () => (z().stripeOn === 'all' ? 'all' : 'letters'), (v) => { z().stripeOn = v; });
    slider(st, 'Angle', () => z().stripeAngle, (v) => { z().stripeAngle = Math.round(v); }, { min: -90, max: 90, fmt: '°' });
    slider(st, 'Period', () => z().stripePeriod, (v) => { z().stripePeriod = Math.round(v * 2) / 2; }, { min: 2, max: 40, step: 0.5, fmt: ' px' });
    slider(st, 'Width', () => z().stripeDuty, (v) => { z().stripeDuty = v; }, { min: 0.1, max: 0.9, step: 0.01, fmt: 'pct', title: 'Width\nHow much of each period is the light stripe' });
    slider(st, 'Contrast', () => z().stripeContrast, (v) => { z().stripeContrast = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
    color(st, 'Tint', () => z().stripeTint, (v) => { z().stripeTint = v; });
    toggle(st, 'Dark gaps', () => !!z().stripeTwoTone, (v) => { z().stripeTwoTone = v; }, 'Dark gaps\nThe gaps between stripes are a darker tone of the tint, not clear');
    const sc = group(props, 'Scene');
    slider(sc, 'Tilt', () => z().rotation, (v) => { z().rotation = Math.round(v * 2) / 2; }, { min: -45, max: 45, step: 0.5, fmt: '°' });
    slider(sc, 'Scroll across', () => z().offX, (v) => { z().offX = Math.round(v); }, { min: -1500, max: 1500, fmt: ' px' });
    slider(sc, 'Scroll up/down', () => z().offY, (v) => { z().offY = Math.round(v); }, { min: -1500, max: 1500, fmt: ' px' });
    slider(sc, 'Vignette', () => z().vignette, (v) => { z().vignette = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
    slider(sc, 'Blur', () => z().blur || 0, (v) => { z().blur = Math.round(v * 2) / 2; }, { min: 0, max: 12, step: 0.5, fmt: ' px', title: 'Blur\nSoftens the letters, as if out of focus' });
  }

  /* ---------- pictures into the session ---------- */
  const setImage = (kind, pixels, w, h) => invoke('thumb_set_image', pixels || new Uint8Array(0), { headers: { 'x-game': game, 'x-kind': kind, 'x-width': String(w || 0), 'x-height': String(h || 0) } });
  async function setBackground(img) {
    zzzOff();
    if (!img) { await setImage('background', null); T.hasBg = false; changed({ panel: true }); return; }
    await setImage('background', img.pixels, img.width, img.height);
    T.hasBg = true;
    changed({ panel: true });
  }
  function pickBackground() {
    const input = el('input', { type: 'file', accept: 'image/*' });
    input.addEventListener('change', async () => {
      const f = input.files?.[0];
      if (!f) return;
      try {
        const b = await createImageBitmap(f);
        const c = el('canvas', { width: b.width, height: b.height }), g = c.getContext('2d');
        g.drawImage(b, 0, 0);
        b.close?.();
        const d = g.getImageData(0, 0, c.width, c.height);
        await setBackground({ pixels: new Uint8Array(d.data.buffer), width: c.width, height: c.height });
      } catch { toast('That picture could not be opened.', 'error'); }
    });
    input.click();
  }
  async function renderScene() {
    try { const img = await opts.pickMap(FRAME_W, FRAME_H); if (img) await setBackground(img); }
    catch (err) { toast(err?.message || String(err), 'error'); }
  }
  async function ensureIcon() {
    if (T.iconDone || game !== 'league') return;
    const key = (opts.championKey || opts.champion || '').toLowerCase().replace(/[^a-z0-9]/g, '');
    if (!key) return;
    try {
      const buf = await invoke('champion_icon', { c: key });
      const dv = new DataView(buf), w = dv.getUint32(0, true), h = dv.getUint32(4, true);
      await setImage('icon', new Uint8Array(buf, 8, w * h * 4), w, h);
      T.iconDone = true;
    } catch { /* a dark disc instead */ }
  }

  /** The character in the live 3D view, right here: the 3D view keeps the new pose, the character is rendered again. */
  let pose = null;
  function poseIn3D() {
    if (!engine || !opts.ctx || posing()) return;
    pose = openPose3D(opts.ctx, { size: [FRAME_W, FRAME_H], title: 'Pose the character', keep: true, onUse: () => { pose = null; rerender(); }, onCancel: () => { pose = null; } });
  }

  /** Renders the character from the 3D view (1920x1080, as framed there) into the template's render layer. */
  async function rerender() {
    if (!engine) { toast('Open a skin in the 3D view first: the thumbnail uses its character.'); return; }
    busy('Rendering the character', 0);
    try {
      let samples = opts.samples;
      if (!samples) { try { samples = JSON.parse(engine.getSettings()).export.samples; } catch { samples = 128; } }
      const p = await engine.renderStill(FRAME_W, FRAME_H, samples, (v) => busy('Rendering the character', v), false);
      await setImage('character', p.pixels, p.width, p.height);
      renderedFor.set(game, root);
      await swatches();
      changed({ panel: true });
    } catch (err) {
      toast('The character could not be rendered: ' + (err?.message || err), 'error');
    } finally { busy(null); }
  }
  // accent suggestions from a small render of the skin (as 1.2.7: 160x200, waist up from the 3D view's direction:
  // app.js previewView)
  async function swatches() {
    if (!engine?.renderPreview) return;
    try {
      const p = await engine.renderPreview(engine.getSettings(), 160, 200, 2, undefined, undefined);
      if (!p) return;
      T.swatches = await invoke('thumb_accent_swatches', p.pixels, { headers: { 'x-width': String(p.width), 'x-height': String(p.height) } });
    } catch { T.swatches = []; }
  }

  /* ---------- export ---------- */
  async function finished() {
    step();
    const png = await invoke('thumb_render', { game, edits: T.edits, accent: T.accent, encoding: 'png' });
    const { exportName } = await invoke('thumb_names', { game, edits: T.edits });
    return { png: new Uint8Array(png), name: exportName || 'Thumbnail' };
  }
  const showAction = (file) => ({ label: 'Show', run: () => invoke('show_file', { path: file }) });
  /** Save dialog for a PNG anywhere. → the path, or null when cancelled. */
  async function exportPng() {
    try {
      const { png, name } = await finished();
      const file = await invoke('save_png', png, { headers: { 'x-name': encodeURIComponent(name + ' Thumbnail.png') } });
      if (file) toast('Saved ' + file.split(/[\\/]/).pop(), '', showAction(file));
      return file;
    } catch (err) { toast('The thumbnail could not be saved: ' + (err?.message || err), 'error'); return null; }
  }
  /** Footages\<Skin Champion>\Thumbnail.png (or a save dialog when the template is not on this PC). */
  async function saveToFootages() {
    try {
      const { png, name } = await finished();
      const file = await invoke('ae_save_thumbnail', png, { headers: { 'x-skin': encodeURIComponent(name), 'x-game': game } });
      if (file) toast('Saved ' + file, '', showAction(file));
      return file;
    } catch (err) { toast('The thumbnail could not be saved: ' + (err?.message || err), 'error'); return null; }
  }

  /* ---------- start ---------- */
  const ready = (async () => {
    layout();
    await Promise.all([loadTemplate(), shareMemory()]);
    await restore();
    if (T.closed) return;
    hist.list = []; hist.at = -1; step();
    if (extras().some((d) => d.type === 'icon')) await ensureIcon();
    // the character as set up in the 3D view, rendered the first time for this skin; another skin's is taken out
    if (renderedFor.get(game) !== root || !T.tpl.character) {
      if (engine) await rerender();
      else { await setImage('character', null); renderedFor.delete(game); }
    } else await swatches();
    await render();
    fillProps();
    syncUndo();
    setTimeout(loadFonts, 1500); // the font list read ahead (seconds on a PC with thousands of fonts)
  })().catch((err) => { busy(null); toast(err?.message || String(err), 'error'); });

  return {
    ready,
    get edits() { return T.edits; },
    get accent() { return T.accent; },
    get selected() { return T.selected; },
    select: (id) => select(id ?? null),
    rerender, exportPng, saveToFootages,
    /** undo() / undo(-1) one step back, undo(1) one step forward. */
    undo: (dir = -1) => undo(dir < 0 ? -1 : 1),
    redo: () => undo(1),
    canUndo,
    snapshot(w, h) {
      if (!T.tpl) return null;
      const c = el('canvas', { width: w, height: h }), g = c.getContext('2d');
      g.imageSmoothingQuality = 'high';
      g.drawImage(pic, 0, 0, w, h);
      return c;
    },
    /** Leaves the editor: what was changed is kept, the host is emptied. */
    close() {
      if (T.closed) return;
      pose?.close();
      save();
      T.closed = true;
      if (shared) { window.chrome.webview.releaseBuffer?.(shared.buf); shared = null; }
      invoke('thumb_shared_release').catch(() => {});
      ro.disconnect();
      for (const off of listeners) off();
      clearTimeout(previewTimer); clearTimeout(stepTimer);
      closeMenu();
      closeFonts();
      live.clear();
      host.replaceChildren();
      for (const p of parts) p.remove();
      if (docked) { props.replaceChildren(); exportBar?.replaceChildren(); }
    },
  };
}
