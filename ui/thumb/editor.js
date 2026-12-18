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
// toast(message, kind, action) to use the app's toasts, renderMapScene(w, h) -> {width, height, pixels} for the
// background button, onChange({edits, accent}), panes: { left, right } (the app's side panels: the layer list goes
// into left, the settings into right, the picture into host; Ctrl Z is then left to the app, which calls undo(dir)).
//
// Returns { close(), rerender(), undo(), redo(), exportPng(), saveToFootages(), select(id), get edits, get accent,
// get ready (a promise) }.

const FRAME_W = 1920, FRAME_H = 1080;
const PLACED = (kind) => !['group', 'hue', 'levels', 'curves', 'balance', 'adjust-unsupported', 'dark'].includes(kind);
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
const rgbToHex = (c) => '#' + (c || [255, 255, 255]).slice(0, 3).map((v) => Math.round(clamp(v, 0, 255)).toString(16).padStart(2, '0')).join('');

/* ---------- Lucide icons ---------- */
const ICONS = {
  eye: '<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>',
  'eye-off': '<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>',
  undo: '<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>',
  redo: '<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13"/>',
  reset: '<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>',
  trash: '<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/>',
  download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>',
  save: '<path d="M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7"/><path d="M7 3v4a1 1 0 0 0 1 1h7"/>',
  plus: '<path d="M5 12h14"/><path d="M12 5v14"/>',
  refresh: '<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>',
  image: '<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>',
  sliders: '<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>',
  chevron: '<path d="m9 18 6-6-6-6"/>',
  type: '<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>',
  tag: '<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/>',
  user: '<circle cx="12" cy="8" r="5"/><path d="M20 21a8 8 0 0 0-16 0"/>',
  arrow: '<path d="M7 7h10v10"/><path d="M7 17 17 7"/>',
  circle: '<circle cx="12" cy="12" r="10"/>',
  folder: '<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
  map: '<path d="M14.106 5.553a2 2 0 0 0 1.788 0l3.659-1.83A1 1 0 0 1 21 4.619v12.764a1 1 0 0 1-.553.894l-4.553 2.277a2 2 0 0 1-1.788 0l-4.212-2.106a2 2 0 0 0-1.788 0l-3.659 1.83A1 1 0 0 1 3 19.381V6.618a1 1 0 0 1 .553-.894l4.553-2.277a2 2 0 0 1 1.788 0z"/><path d="M15 5.764v15"/><path d="M9 3.236v15"/>',
  shape: '<path d="M12 3c5 0 9 4 9 9s-4 9-9 9-9-4-9-9 4-9 9-9z" stroke-dasharray="3 3"/>',
};
const ADD_ICON = { text: 'type', badge: 'tag', icon: 'user', arrow: 'arrow', circle: 'circle' };

function svg(name) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('fill', 'none');
  s.setAttribute('stroke', 'currentColor');
  s.setAttribute('stroke-width', '2');
  s.setAttribute('stroke-linecap', 'round');
  s.setAttribute('stroke-linejoin', 'round');
  s.setAttribute('class', 'hi');
  s.innerHTML = ICONS[name] || '';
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
  const list = el('div', { class: 'ht-scroll' });
  const addBtn = button('Add', (e) => { e.stopPropagation(); toggleAddMenu(); }, { icon: 'plus', cls: 'quiet', title: 'Add text, a badge, the icon, an arrow or a circle' });
  const left = el('aside', { class: 'ht-left' }, [el('div', { class: 'ht-head' }, [el('h2', { text: docked ? '' : 'Layers' }), addBtn]), list]);
  const pic = el('canvas', { width: FRAME_W, height: FRAME_H });
  const view = el('canvas', { class: 'ht-view' });
  const overlay = el('canvas', { class: 'ht-overlay' });
  const busyBar = el('b');
  const busyText = el('span');
  const busyBox = el('div', { class: 'ht-busy', hidden: true }, [busyText, el('i', {}, [busyBar])]);
  const frame = el('div', { class: 'ht-frame' }, [view, overlay, busyBox]);
  const fit = el('div', { class: 'ht-fit' }, [frame]);
  const undoBtn = iconBtn('undo', 'Undo (Ctrl Z)', () => undo(-1));
  const redoBtn = iconBtn('redo', 'Redo (Ctrl Y)', () => undo(1));
  const bar = el('div', { class: 'ht-bar' }, [
    undoBtn, redoBtn,
    iconBtn('reset', 'Start over: every layer as the template has it', () => resetAll()),
    el('span', { class: 'sep' }),
    button('Render character', () => rerender(), { icon: 'refresh', cls: 'quiet', title: 'Renders the character again with the pose, camera and look of the 3D view' }),
    el('span', { class: 'grow' }),
    button('Export PNG', () => exportPng(), { icon: 'download', title: 'Saves the thumbnail as a 1920x1080 PNG where you pick' }),
    button('Save to Footages', () => saveToFootages(), { icon: 'save', cls: 'main', title: "Saves Thumbnail.png in the skin's Footages folder" }),
  ]);
  const tip = el('div', { class: 'ht-tip' }, [
    el('span', { text: 'Click a title or the character to pick it' }), el('span', { text: 'Drag to move' }), el('span', { text: 'Scroll to resize' }),
    el('span', {}, [el('kbd', { text: 'Ctrl Z' }), ' undo']),
  ]);
  const stage = el('section', { class: 'ht-stage' }, [bar, fit, tip]);
  const props = el('div', { class: 'ht-scroll' });
  const right = el('aside', { class: 'ht-right' }, [props]);
  const toasts = el('div', { class: 'ht-toasts' });
  let root_, parts;
  if (docked) {
    // the app's own panels: list left, settings right, the picture where the 3D view was
    root_ = el('div', { class: 'hthumb ht-app ht-part', tabindex: '-1' }, [stage, toasts]);
    parts = [el('div', { class: 'hthumb ht-app ht-part' }, [left]), el('div', { class: 'hthumb ht-app ht-part' }, [right])];
    opts.panes.left.append(parts[0]);
    opts.panes.right.append(parts[1]);
    host.append(root_);
  } else {
    root_ = el('div', { class: 'hthumb', tabindex: '-1' }, [left, stage, right, toasts]);
    parts = [];
    host.append(root_);
  }
  const menuHost = docked ? parts[0] : root_;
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
  const edit = (id) => (id === '__dark' ? (T.edits.__dark ||= {}) : (T.edits[id] ||= {}));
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
  let inflight = false, again = false, previewTimer = 0;
  async function render() {
    if (!T.tpl || T.closed) return;
    if (inflight) { again = true; return; }
    inflight = true;
    try {
      do {
        again = false;
        const edits = T.edits, accent = T.accent;
        const buf = await invoke('thumb_render', { game, edits, accent, encoding: 'rgba' });
        if (T.closed) return;
        pctx.putImageData(new ImageData(new Uint8ClampedArray(buf), FRAME_W, FRAME_H), 0, 0);
        T.layers = await invoke('thumb_layer_bounds', { game, edits });
        paintView();
        fillList();
      } while (again);
    } catch (err) {
      toast('The thumbnail could not be drawn: ' + (err?.message || err), 'error');
    } finally { inflight = false; }
    clearTimeout(previewTimer);
    previewTimer = setTimeout(previews, drag ? 600 : 250);
  }
  async function previews() {
    if (drag || inflight || T.closed) { clearTimeout(previewTimer); previewTimer = setTimeout(previews, 400); return; }
    try {
      const out = await invoke('thumb_previews', { game, edits: T.edits, accent: T.accent });
      for (const p of out) T.previews.set(p.id, p.png);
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
    step();
    const i = hist.at + dir;
    if (i < 0 || i >= hist.list.length) return;
    hist.at = i;
    hist.restoring = true;
    const s = JSON.parse(hist.list[i]);
    T.edits = s.edits || {};
    T.accent = s.accent || null;
    if (T.selected && T.selected !== '__dark' && !info(T.selected) && !extraDef(T.selected)) T.selected = null;
    fillProps();
    render();
    save();
    hist.restoring = false;
    syncUndo();
  }
  function syncUndo() { undoBtn.disabled = hist.at <= 0; redoBtn.disabled = hist.at >= hist.list.length - 1; }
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
    const L = T.selected && T.selected !== '__dark' ? info(T.selected) : null;
    return L && !L.hidden && L.bounds && PLACED(L.kind) ? L.bounds : null;
  };
  function handleAt(x, y) {
    const b = selBox();
    if (!b) return null;
    const k = overlay.getBoundingClientRect().width / FRAME_W, tol = 9 / k;
    const corners = [[b.x, b.y, 0], [b.x + b.w, b.y, 1], [b.x + b.w, b.y + b.h, 2], [b.x, b.y + b.h, 3]];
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
  const stop = () => { if (drag) { drag = null; step(); fillProps(); } };
  on(overlay, 'pointerup', stop);
  on(overlay, 'pointercancel', stop);
  on(overlay, 'wheel', (ev) => {
    if (!T.selected) return;
    ev.preventDefault();
    const e = edit(T.selected);
    e.scale = Math.round(clamp((e.scale ?? 1) * Math.exp(-ev.deltaY * 0.0012), 0.1, 5) * 1000) / 1000;
    changed();
    clearTimeout(wheelPanel);
    wheelPanel = setTimeout(() => fillProps(), 300);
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
    const x = Math.round(b.x * k) + 0.5, y = Math.round(b.y * k) + 0.5, w = Math.round(b.w * k), h = Math.round(b.h * k);
    octx.strokeStyle = 'rgba(106,166,255,.95)';
    octx.lineWidth = Math.max(1, dpr);
    octx.setLineDash([6 * dpr, 4 * dpr]);
    octx.strokeRect(x, y, w, h);
    octx.setLineDash([]);
    const s = 8 * dpr;
    for (const [cx, cy] of [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]) {
      octx.fillStyle = '#fff';
      octx.fillRect(cx - s / 2, cy - s / 2, s, s);
      octx.strokeStyle = 'rgba(40,90,200,.95)';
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
    if (T.closed || !root_.isConnected) return;
    const t = e.target;
    const typing = (t instanceof HTMLInputElement && !['range', 'checkbox', 'color', 'button'].includes(t.type)) || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement;
    if (typing) return;
    const ctrl = e.ctrlKey || e.metaKey;
    if (!docked && ctrl && (e.code === 'KeyY' || (e.code === 'KeyZ' && e.shiftKey))) { e.preventDefault(); undo(1); return; }
    if (!docked && ctrl && e.code === 'KeyZ') { e.preventDefault(); undo(-1); return; }
    if (ctrl || e.altKey) return;
    if (e.key === 'Escape' && T.selected) { select(null); return; }
    if ((e.key === 'Delete' || e.key === 'Backspace') && extraDef(T.selected)) { e.preventDefault(); removeExtra(T.selected); return; }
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
  function labelOf(L) {
    if (L.id === '__dark') return 'Shape behind the character';
    if (L.section) return L.label;
    return LABELS[L.kind] && /[^\x00-\x7f]/.test(L.name) ? LABELS[L.kind] : L.label || L.name;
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
        const cap = el('div', { class: 'ht-cap' + (s.fold ? ' fold' + (templateOpen ? ' open' : '') : ''), text: '' }, [s.fold ? svg('chevron') : null, s.cap]);
        if (s.fold) cap.addEventListener('click', () => { templateOpen = !templateOpen; listKey = ''; fillList(); });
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
      r.row.classList.toggle('off', !!L.hidden);
      r.eye.replaceChildren(svg(L.hidden ? 'eye-off' : 'eye'));
      r.eye.title = L.hidden ? 'Show' : 'Hide';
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
    const row = el('div', { class: 'ht-row', role: 'button', tabindex: '0', title: labelOf(L) }, [pv, nm, eye]);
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
    const adds = T.cat?.adds || {};
    menu = el('div', { class: 'ht-menu' }, Object.entries(adds).map(([name, a]) =>
      el('button', { type: 'button', onclick: () => { closeMenu(); add(name); } }, [svg(ADD_ICON[a.make.type] || 'plus'), a.label])));
    const r = addBtn.getBoundingClientRect(), hr = menuHost.getBoundingClientRect();
    menu.style.left = Math.max(0, r.right - hr.left - 220) + 'px';
    menu.style.top = (r.bottom - hr.top + 4) + 'px';
    menuHost.append(menu);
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

  /* ---------- controls ---------- */
  function group(host, title, action = null) {
    const g = el('div', { class: 'ht-group' }, [el('h3', {}, [el('span', { text: title }), action])]);
    host.append(g);
    return g;
  }
  function prop(g, label, control, cls = '') {
    const p = el('div', { class: 'ht-prop ' + cls }, [el('span', { text: label, title: label }), control]);
    g.append(p);
    return p;
  }
  /** A slider with a typed value. get() -> number, set(number). fmt: 'pct' | unit string. */
  function slider(g, label, get, set, { min, max, step: inc = 1, fmt = '', title } = {}) {
    const range = el('input', { type: 'range', min, max, step: inc });
    const val = el('input', { class: 'v', type: 'text', spellcheck: 'false' });
    const pct = fmt === 'pct';
    const show = (v) => {
      range.value = v;
      range.style.setProperty('--p', ((v - min) / (max - min)) * 100 + '%');
      if (document.activeElement !== val) val.value = pct ? Math.round(v * 100) + '%' : (Math.round(v * 100) / 100) + (fmt || '');
    };
    show(get());
    range.addEventListener('input', () => { const v = Number(range.value); set(v); show(v); changed(); });
    range.addEventListener('change', () => step());
    const typed = () => {
      let v = parseFloat(val.value);
      if (!Number.isFinite(v)) { show(get()); return; }
      if (pct) v /= 100;
      v = clamp(v, min, max);
      set(v); show(v); changed();
    };
    val.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') val.blur(); if (e.key === 'Escape') { show(get()); val.blur(); } });
    val.addEventListener('blur', typed);
    const p = prop(g, label, el('div', { class: 'ht-slide' }, [range, val]));
    if (title) p.title = title;
    return p;
  }
  function color(g, label, get, set) {
    const pickr = el('input', { type: 'color' });
    const sw = el('label', {}, [pickr]);
    const hex = el('input', { class: 'ht-field', type: 'text', spellcheck: 'false', maxlength: 7 });
    const show = (c) => { pickr.value = c; sw.style.background = c; if (document.activeElement !== hex) hex.value = c.toUpperCase(); };
    show(get());
    pickr.addEventListener('input', () => { set(pickr.value); show(pickr.value); changed(); });
    pickr.addEventListener('change', () => step());
    hex.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') hex.blur(); });
    hex.addEventListener('blur', () => {
      const v = hex.value.trim().replace(/^#?/, '#');
      if (/^#[0-9a-f]{6}$/i.test(v)) { set(v.toLowerCase()); show(v.toLowerCase()); changed(); } else show(get());
    });
    return prop(g, label, el('div', { class: 'ht-color' }, [sw, hex]));
  }
  function select_(g, label, options, get, set) {
    const s = el('select', { class: 'ht-field' }, options.map(([v, l]) => el('option', { value: v, text: l })));
    s.value = get() ?? options[0][0];
    s.addEventListener('change', async () => { await set(s.value); changed(); });
    return prop(g, label, s);
  }
  function toggle(g, label, get, set, title) {
    const b = el('button', { class: 'ht-switch' + (get() ? ' on' : ''), type: 'button', role: 'switch', 'aria-checked': String(!!get()), 'aria-label': label });
    b.addEventListener('click', () => { const v = !get(); set(v); b.classList.toggle('on', v); b.setAttribute('aria-checked', String(v)); changed(); });
    const p = prop(g, label, b, 'sw');
    if (title) p.title = title;
    return p;
  }
  function seg(g, label, options, get, set) {
    const box = el('div', { class: 'ht-seg' });
    const paint = () => { for (const b of box.children) b.classList.toggle('on', b.dataset.v === String(get())); };
    for (const [v, l] of options) box.append(el('button', { type: 'button', 'data-v': v, text: l, onclick: () => { set(v); paint(); changed({ panel: true }); } }));
    paint();
    return label ? prop(g, label, box) : (g.append(box), box);
  }
  function words(g, label, get, set) {
    const input = el('input', { class: 'ht-field', type: 'text', spellcheck: 'false' });
    input.value = get();
    input.addEventListener('input', () => { set(input.value); changed(); });
    input.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') input.blur(); });
    g.append(el('label', { class: 'ht-words' }, [el('span', { text: label }), input]));
    return input;
  }
  const num = (v, d) => (Number.isFinite(v) ? v : d);

  /* ---------- the right panel: the picked layer's settings ---------- */
  function fillProps() {
    if (T.closed) return;
    const keepScroll = props.scrollTop;
    props.replaceChildren();
    const id = T.selected;
    const L = id === '__dark' ? { id, kind: 'dark', label: 'Shape behind the character' } : info(id) || (extraDef(id) ? { id, kind: 'custom', section: 'Added', label: 'Added' } : null);
    if (!L) { globalProps(); props.scrollTop = keepScroll; return; }
    const def = extraDef(id), M = modelOf(id), e = edit(id);
    const head = el('div', { class: 'ht-head' }, [el('h2', { text: labelOf(L) }),
      def ? iconBtn('trash', 'Remove it (Delete)', () => removeExtra(id), 'danger')
        : iconBtn('reset', 'Back to how the template has it', () => {
          if (id === '__dark') delete T.edits.__dark;
          else T.edits[id] = M?.kind === 'text' && e.text != null ? { text: e.text } : {};
          changed({ panel: true });
        })]);
    props.append(head);
    if (id === '__dark') { darkProps(); props.scrollTop = keepScroll; return; }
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
      slider(g, 'Midtones', () => num(e.gamma, M.gamma ?? 1), (v) => { e.gamma = v; }, { min: 0.1, max: 3, step: 0.01, title: 'Lower makes the light glow darker and tighter' });
    }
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
    if (isBg(id)) backgroundProps();
    props.scrollTop = keepScroll;
  }

  // nothing picked: the whole thumbnail (title colour, finish, long names, background, YouTube marks)
  function globalProps() {
    props.append(el('div', { class: 'ht-head' }, [el('h2', { text: 'Thumbnail' })]));
    const n = group(props, 'How it works');
    n.append(el('p', { class: 'ht-note', text: 'Pick a layer in the list, or click a title or the character on the picture. Drag to move it, scroll or pull a corner to make it bigger or smaller.' }));
    accentGroup();
    finishGroup();
    const t = group(props, 'Long names');
    const tx = () => (T.edits.__text ||= {});
    toggle(t, 'Fit into a width', () => (T.edits.__text?.fit ?? true) !== false, (v) => { tx().fit = v; }, 'Long champion and skin names get smaller so they stay inside the width');
    slider(t, 'Width', () => num(T.edits.__text?.maxW, 1150), (v) => { tx().maxW = Math.round(v); }, { min: 500, max: 1900, step: 10, fmt: ' px' });
    backgroundProps('Background');
    const v = group(props, 'View');
    toggle(v, "YouTube's marks", () => T.safe, (val) => { T.safe = val; }, 'Shows where YouTube draws the length, Watch later and Add to queue over a thumbnail (not saved in the picture)');
  }
  function accentGroup() {
    const g = group(props, 'Title colour');
    color(g, 'Accent', () => T.accent || designHex(), (v) => { T.accent = v; });
    const box = el('div', { class: 'ht-swatches' });
    const paint = () => {
      box.replaceChildren(el('span', { class: 'cap', text: T.swatches.length ? 'From the skin' : 'From the skin (render the character first)' }),
        ...T.swatches.map((c) => el('button', { class: 'ht-sw' + (T.accent === c ? ' on' : ''), type: 'button', title: c.toUpperCase(), style: `--c:${c}`, onclick: () => { T.accent = c; changed({ panel: true }); } })),
        el('button', { class: 'ht-sw tpl' + (!T.accent ? ' on' : ''), type: 'button', title: "The template's pink", style: `--c:${designHex()}`, onclick: () => { T.accent = null; changed({ panel: true }); } }));
    };
    paint();
    g.append(box);
  }
  function finishGroup() {
    const g = group(props, 'Finish');
    const F = T.cat?.finishes || {};
    const cur = () => T.edits.__finish || {};
    const same = (v) => Object.keys(v).every((k) => Math.abs((cur()[k] ?? (k === 'vignette' || k === 'warmth' ? 0 : 1)) - v[k]) < 1e-6);
    const chips = el('div', { class: 'ht-chips' }, Object.entries(F).map(([k, f]) =>
      el('button', { type: 'button', class: same(f.v) ? 'on' : '', text: f.label, onclick: () => { T.edits.__finish = k === 'none' ? undefined : { ...f.v }; if (k === 'none') delete T.edits.__finish; changed({ panel: true }); } })));
    g.append(chips);
    const fin = () => (T.edits.__finish ||= { contrast: 1, saturation: 1, brightness: 1, vignette: 0, warmth: 0 });
    slider(g, 'Contrast', () => num(cur().contrast, 1), (v) => { fin().contrast = v; }, { min: 0.5, max: 1.6, step: 0.01, fmt: 'pct' });
    slider(g, 'Saturation', () => num(cur().saturation, 1), (v) => { fin().saturation = v; }, { min: 0, max: 2, step: 0.01, fmt: 'pct' });
    slider(g, 'Brightness', () => num(cur().brightness, 1), (v) => { fin().brightness = v; }, { min: 0.5, max: 1.5, step: 0.01, fmt: 'pct' });
    slider(g, 'Warmth', () => num(cur().warmth, 0), (v) => { fin().warmth = v; }, { min: -1, max: 1, step: 0.01, fmt: 'pct' });
    slider(g, 'Vignette', () => num(cur().vignette, 0), (v) => { fin().vignette = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct' });
  }
  function textProps(M, e) {
    const g = group(props, 'Text');
    words(g, 'Words', () => e.text ?? M.text, (v) => { e.text = v; });
    const styles = (T.cat?.titleStyles || []).map((s) => [s.id, s.label]);
    select_(g, 'Style', styles, () => e.style || 'template', (v) => { e.style = v === 'template' ? undefined : v; fillPropsSoon(); });
    if (M.effects || (e.style && e.style !== 'template')) accentGroup();
    else color(g, 'Colour', () => e.color || rgbToHex(M.color), (v) => { e.color = v; });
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
      toggle(g, 'Follow title colour', isAccent, (v) => { setDef(d.id, { [p]: v ? 'accent' : (T.accent || designHex()) }); fillPropsSoon(); }, 'Takes the accent colour, and changes with it');
    };
    if (d.type === 'text' || d.type === 'badge') words(g, 'Words', () => e.text ?? d.text ?? '', (v) => { e.text = v; });
    if (d.type === 'text') {
      select_(g, 'Font', T.cat?.fonts || [], get('font'), set('font'));
      color(g, 'Colour', () => get('color')() || '#ffffff', set('color'));
      select_(g, 'Style', (T.cat?.titleStyles || []).filter((s) => s.id !== 'template' && s.id !== 'outline').map((s) => [s.id, s.label]), () => get('style')() || 'white', set('style'));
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
    seg(g, null, [['oval', 'Template oval'], ['follow', 'Character outline']], mode, (v) => { e.mode = v; });
    slider(g, 'Darkness', () => num(e.amount, 1), (v) => { e.amount = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'How much of the background it darkens' });
    if (mode() === 'follow') {
      slider(g, 'Softness', () => num(e.soft, 0.85), (v) => { e.soft = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'How gently the dark fades into the background' });
      slider(g, 'Reach', () => num(e.spread, 0.7), (v) => { e.spread = v; }, { min: 0, max: 1, step: 0.01, fmt: 'pct', title: 'How far the dark reaches around the character' });
    }
    const p = group(props, 'Place');
    slider(p, 'Size', () => num(e.scale, 1), (v) => { e.scale = v; }, { min: 0.3, max: 3, step: 0.01, fmt: 'pct' });
    slider(p, 'Move across', () => num(e.x, 0), (v) => { e.x = Math.round(v); }, { min: -1920, max: 1920, fmt: ' px' });
    slider(p, 'Move up/down', () => num(e.y, 0), (v) => { e.y = Math.round(v); }, { min: -1080, max: 1080, fmt: ' px' });
    p.append(el('p', { class: 'ht-note', text: 'While the shape is picked, drag anywhere on the picture to move it and scroll to resize it.' }));
  }
  // the character: render it again, and its shadow, glow and outline
  function characterProps(e) {
    const b = el('div', { class: 'ht-buttons' }, [button('Render again from the 3D view', () => rerender(), { icon: 'refresh', cls: 'wide', title: 'Uses the pose, camera and look set up in the 3D view' })]);
    props.append(b);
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
    const kids = [
      button('Use another picture…', () => pickBackground(), { icon: 'image', cls: 'wide', title: 'A screenshot or any picture: it fills the frame' }),
      opts.renderMapScene ? button('Render a map scene', () => renderScene(), { icon: 'map', cls: 'wide', title: 'The scene set up in Video mode, without the character' }) : null,
      T.hasBg ? button("Back to the template's", () => setBackground(null), { icon: 'reset', cls: 'wide quiet' }) : null,
    ];
    if (title) { const g = group(props, title); for (const k of kids) if (k) g.append(k); g.classList.add('ht-gbtn'); }
    else props.append(el('div', { class: 'ht-buttons' }, kids));
  }

  /* ---------- pictures into the session ---------- */
  const setImage = (kind, pixels, w, h) => invoke('thumb_set_image', pixels || new Uint8Array(0), { headers: { 'x-game': game, 'x-kind': kind, 'x-width': String(w || 0), 'x-height': String(h || 0) } });
  async function setBackground(img) {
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
    busy('Rendering the map scene');
    try { const img = await opts.renderMapScene(FRAME_W, FRAME_H); if (img) await setBackground(img); }
    catch (err) { toast(err?.message || String(err), 'error'); }
    finally { busy(null); }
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
    await loadTemplate();
    await restore();
    if (T.closed) return;
    hist.list = []; hist.at = -1; step();
    if (extras().some((d) => d.type === 'icon')) await ensureIcon();
    // the character as set up in the 3D view, rendered the first time for this skin; another skin's is taken out
    if (renderedFor.get(game) !== root) {
      if (engine) await rerender();
      else { await setImage('character', null); renderedFor.delete(game); }
    } else await swatches();
    await render();
    fillProps();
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
    /** Leaves the editor: what was changed is kept, the host is emptied. */
    close() {
      if (T.closed) return;
      save();
      T.closed = true;
      ro.disconnect();
      for (const off of listeners) off();
      clearTimeout(previewTimer); clearTimeout(stepTimer);
      closeMenu();
      host.replaceChildren();
      for (const p of parts) p.remove();
    },
  };
}
