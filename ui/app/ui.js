// Small DOM helpers for the panels (a plain port of 1.2.7's ui.js controls). Every control reads its value from
// an object key and is redrawn by refreshAll(), so changing settings anywhere keeps the panels right.

import { icon } from './icons.js';

const refreshers = new Set();
let into = refreshers;
export const onRefresh = (fn) => { into.add(fn); return fn; };
export function refreshAll() { for (const f of refreshers) { try { f(); } catch (e) { console.error(e); } } }
/** Builds controls whose refreshers go into `set` instead of the app's list: for a panel that is rebuilt often
 *  (the thumbnail editor's), so the old controls are let go with it. Refresh them with set.forEach(f => f()). */
export function collect(set, build) {
  const was = into;
  into = set;
  try { return build(); } finally { into = was; }
}

export function el(tag, attrs = {}, children = []) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'text') e.textContent = v;
    else if (k === 'class') e.className = v;
    else if (k.startsWith('on') && typeof v === 'function') e.addEventListener(k.slice(2), v);
    else if (k === 'hidden') e.hidden = !!v;
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const c of [].concat(children)) if (c != null) e.append(c);
  return e;
}

export function header(host, title, { count, action } = {}) {
  const t = el('span', { text: title });
  const h = el('h2', {}, [t, count != null ? el('small', { text: String(count) }) : null, action || null]);
  host.append(h);
  return { el: h, setTitle: (s) => { t.textContent = s; } };
}

export function group(host, title) {
  const g = el('div', { class: 'group' }, title ? [el('h3', { text: title })] : []);
  host.append(g);
  g.section = g;
  return g;
}

export function more(host, title) {
  const d = el('details', {}, [el('summary', { text: title })]);
  host.append(d);
  return d;
}

export function note(host, text) {
  const n = el('div', { class: 'note', text });
  host.append(n);
  return n;
}

/** Shows `node` only while `test()` is true (checked on every refresh). */
export function showWhen(node, test) {
  onRefresh(() => { node.hidden = !test(); });
  return node;
}

const fmt = (v, o) => String(o.format ? o.format(v) : (Math.round(v * 100) / 100) + (o.unit || '')).replace(/^-/, '\u2212'); // a real minus sign
export const pct = { format: (v) => Math.round(v * 100) + '%' };
const perUnit = (o) => (o.format === pct.format ? 100 : 1); // what is typed into a slider: percent as shown, else the number

/** A slider bound to obj[key], drawn as a box: the label on the left, the value on the right, the part up to the
 *  value filled, a thin handle at its edge and faint ticks. The real range input lies over it, invisible, so
 *  dragging, clicking and the keyboard work as usual. Options: min, max, step, unit, format, log, onChange, title. */
export function slider(host, label, obj, key, o = {}) {
  const input = el('input', { type: 'range', 'aria-label': label });
  const val = el('span', { class: 'val' });
  const fill = el('span', { class: 'fill' });
  const toPos = (v) => (o.log ? Math.log(v / o.min) / Math.log(o.max / o.min) : v);
  const fromPos = (p) => (o.log ? Math.round(o.min * Math.pow(o.max / o.min, p)) : p);
  if (o.log) { input.min = 0; input.max = 1; input.step = 0.001; } else { input.min = o.min; input.max = o.max; input.step = o.step ?? 0.01; }
  const name = el('span', { text: label });
  const row = el('label', { class: 'ctl box slide', title: o.title || null }, [fill, el('span', { class: 'lbl' }, [name]), val, input]);
  // One position drives everything: the value sits at x on a track from 12 to width - 12 (the same span the
  // invisible input's 24px thumb gives the pointer). A slider that runs both ways fills out from its zero.
  // Ticks sit on whole pixels and leave the text alone; the handle hides while it would cross text.
  const PAD = 12;
  const draw = () => {
    const lo = Number(input.min), hi = Number(input.max);
    const f = hi > lo ? Math.min(1, Math.max(0, (Number(input.value) - lo) / (hi - lo))) : 0;
    const w = row.clientWidth;
    if (!w) return;
    const span = w - 2 * PAD, x = Math.round(PAD + f * span);
    const z = lo < 0 && hi > 0 ? Math.round(PAD + (-lo / (hi - lo)) * span) : null;
    const from = z ?? 0, l = Math.min(from, x), fw = Math.abs(x - from);
    row.style.setProperty('--x', x + 'px');
    row.style.setProperty('--l', l + 'px');
    row.style.setProperty('--w', fw + 'px');
    row.classList.toggle('mid', z != null);
    row.classList.toggle('empty', f === 0 || (z != null && fw < 1));
    const rl = row.getBoundingClientRect().left, n = name.getBoundingClientRect(), v = val.getBoundingClientRect();
    const nR = n.right - rl, vL = v.left - rl;
    const ticks = [];
    for (let k = 1; k < 10; k++) {
      const t = Math.round(PAD + (k * span) / 10);
      if (t > nR + 8 && t < vL - 8) ticks.push(`linear-gradient(#ffffff17, #ffffff17) ${t}px 50% / 1px 6px no-repeat`);
    }
    row.style.setProperty('--ticks', ticks.join(', ') || 'none');
    // The handle always shows; text near it steps aside so it never sits on a letter. Positions without the
    // shift come from offsetLeft (a transform does not change it).
    const GAP = 8, lblEl = name.parentElement;
    const nL0 = lblEl.offsetLeft, nR0 = nL0 + Math.min(name.offsetWidth, lblEl.offsetWidth);
    const vL0 = val.offsetLeft, vR0 = vL0 + val.offsetWidth;
    const hidden = z == null && f === 0;
    const dl = !hidden && x > nL0 - GAP && x < nR0 + GAP ? x + GAP - nL0 : 0;
    const dv = !hidden && x > vL0 - GAP && x < vR0 + GAP ? Math.min(0, x - GAP - vR0) : 0;
    lblEl.style.transform = dl ? `translateX(${dl}px)` : '';
    val.style.transform = dv ? `translateX(${dv}px)` : '';
  };
  // refreshAll() runs often and every paint measures text (a layout each): a slider is only painted again when its
  // value, its width or the fonts changed since it was last painted (a hidden one waits until it shows).
  let seenW = -1, painted = null;
  const paint = () => { painted = null; draw(); };
  const repaint = () => {
    if (seenW === 0) return;
    const now = `${input.value}|${input.min}|${input.max}|${val.textContent}|${seenW}|${fontGen}`;
    if (now === painted) return;
    draw();
    painted = now;
  };
  new ResizeObserver(([e]) => { seenW = e.contentRect.width; painted = null; repaint(); }).observe(row);
  input.addEventListener('input', () => {
    obj[key] = Number(fromPos(Number(input.value)));
    val.textContent = fmt(obj[key], o);
    paint();
    o.onChange?.(obj[key]);
  });
  // double-click: type a number where the value stands. Enter or a click elsewhere keeps it, Esc does not.
  // The first click of the two already moved the handle: the value from before it is the one to edit.
  let before = null;
  const set = (v) => { obj[key] = v; input.value = toPos(v); val.textContent = fmt(v, o); paint(); o.onChange?.(v); };
  row.addEventListener('mousedown', (e) => { if (e.detail === 1) before = obj[key]; }, true);
  row.addEventListener('dblclick', (e) => {
    if (input.disabled || row.classList.contains('typing')) return;
    e.preventDefault();
    if (before != null && before !== obj[key]) set(before);
    const k = perUnit(o);
    const box = el('input', { type: 'text', class: 'val-in', 'aria-label': label, spellcheck: 'false', value: String(Math.round(obj[key] * k * 100) / 100) });
    let open = true;
    const done = (keep) => {
      if (!open) return;
      open = false;
      const n = Number(box.value.trim().replace(',', '.').replace('\u2212', '-'));
      box.remove(); row.classList.remove('typing');
      if (keep && box.value.trim() !== '' && Number.isFinite(n)) { const v = Math.min(o.max, Math.max(o.min, n / k)); if (v !== obj[key]) set(v); }
      paint();
    };
    box.addEventListener('keydown', (ev) => { ev.stopPropagation(); if (ev.key === 'Enter') done(true); else if (ev.key === 'Escape') done(false); });
    box.addEventListener('blur', () => done(true));
    row.classList.add('typing');
    row.append(box);
    box.focus(); box.select();
  });
  onRefresh(() => { if (document.activeElement !== input) input.value = toPos(obj[key]); val.textContent = fmt(obj[key], o); repaint(); });
  input.value = toPos(obj[key]); val.textContent = fmt(obj[key], o); paint();
  host.append(row);
  return row;
}
/** Bumped when web fonts finish loading: text widths change, so every slider paints again. */
let fontGen = 0;
document.fonts?.addEventListener?.('loadingdone', () => { fontGen++; });

/** A switch in a box: the label on the left, the switch on the right; the whole box is clickable. */
export function toggle(host, label, obj, key, o = {}) {
  const cb = el('input', { type: 'checkbox', class: 'switch' });
  cb.checked = !!obj[key];
  cb.addEventListener('change', () => { obj[key] = cb.checked; o.onChange?.(obj[key]); });
  onRefresh(() => { cb.checked = !!obj[key]; });
  const row = el('label', { class: 'ctl box check', title: o.title || null }, [el('span', { class: 'lbl', text: label }), cb]);
  host.append(row);
  return row;
}

/** opts: [[value, label, hint?], ...] or '-' separators. Values keep their type (numbers stay numbers). */
export function select(host, label, obj, key, opts, o = {}) {
  const s = el('select');
  const values = [];
  for (const op of opts) {
    if (op === '-') { s.append(el('option', { disabled: true, text: '──────' })); values.push(undefined); continue; }
    const [v, text, hint] = op;
    s.append(el('option', { value: String(values.length), text: hint ? `${text}  ·  ${hint}` : text }));
    values.push(v);
  }
  const sync = () => { const i = values.findIndex((v) => v === obj[key]); s.value = i >= 0 ? String(i) : ''; };
  s.addEventListener('change', () => { obj[key] = values[Number(s.value)]; o.onChange?.(obj[key]); });
  onRefresh(sync); sync();
  const row = label ? el('div', { class: 'ctl box pick', title: o.title || null }, [el('span', { class: 'lbl', text: label }), s]) : s;
  // the whole box opens the list, as the whole box of a switch flips it
  if (label) row.addEventListener('click', (e) => { if (!s._trigger?.btn.contains(e.target)) s._trigger?.btn.click(); });
  host.append(row);
  return row;
}

export function color(host, label, obj, key, o = {}) {
  const c = el('input', { type: 'color' });
  const hex = el('span', { class: 'hex' });
  c.value = obj[key]; hex.textContent = String(obj[key]).toUpperCase();
  c.addEventListener('input', () => { obj[key] = c.value; hex.textContent = c.value.toUpperCase(); o.onChange?.(obj[key]); });
  onRefresh(() => { c.value = obj[key]; hex.textContent = String(obj[key]).toUpperCase(); });
  const row = el('label', { class: 'ctl box colour', title: o.title || null }, [el('span', { class: 'lbl', text: label }), c, hex]);
  host.append(row);
  return row;
}

/** A row of buttons, edge to edge. With { seg: true } it is a choice of one: a sunken track, the chosen one raised. */
export function buttons(host, list, { seg = false } = {}) {
  const b = el('div', { class: seg ? 'seg full' : 'btns' });
  for (const it of list) {
    const btn = el('button', { type: 'button', class: it.primary ? 'primary' : null, 'data-icon': it.icon || null, text: it.label, title: it.title || null, onclick: it.onClick });
    if (it.ref) it.ref(btn);
    if (it.isOn) onRefresh(() => { const on = !!it.isOn(); btn.classList.toggle('on', on); btn.setAttribute('aria-pressed', String(on)); });
    b.append(btn);
  }
  host.append(b);
  return b;
}

/** A row of buttons where one is "on": items [{ value, label, key? }], get(), set(v). */
export function seg(host, items, { get, set }) {
  host.replaceChildren();
  host.classList.add('seg');
  for (const it of items) {
    const b = el('button', { type: 'button', 'data-v': it.value }, [it.label, it.key ? el('kbd', { text: it.key }) : null]);
    b.addEventListener('click', () => set(it.value));
    onRefresh(() => b.classList.toggle('on', get() === it.value));
    host.append(b);
  }
  refreshAll();
}

/** Picture tiles: items [{ name, desc?, media }], onPick(name), isActive(name). */
export function tiles(host, items, { onPick, isActive, cls = 'wide' }) {
  const grid = el('div', { class: 'tiles' });
  for (const it of items) {
    const t = el('button', { class: 'tile ' + cls, type: 'button', title: it.desc || it.name, onclick: () => onPick(it.name) }, [
      el('span', { class: 'img' }, [it.media]),
      el('span', { class: 'n' }, [el('span', { text: it.name })]),
    ]);
    onRefresh(() => t.classList.toggle('on', !!isActive(it.name)));
    grid.append(t);
  }
  host.append(grid);
  return grid;
}

/* ------------------------------------------------------------ dialogs
   Every dialog in Huss is one frame: a veil over the window, a sheet in the middle with a header (title and a
   close cross), a body that scrolls on its own when tall, and a footer with Cancel and one main action at the
   right. Esc closes the top one, Tab stays inside it, the keyboard comes back to where it was. The classes are
   video.js openSheet's (.vveil / .vsheet / .vhead / .vbody / .vfoot), so both draw the same. */

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled):not([type=hidden]), select:not(:disabled):not(.native-select), textarea:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';
const CLOSE_MS = 120;
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** The dialog on top, if any (ours or video.js's). */
function topModal() {
  const all = [...document.querySelectorAll('[aria-modal="true"]')].filter((m) => m.offsetParent || m.getClientRects().length);
  return all.at(-1) || null;
}

// Tab never leaves the top dialog, whoever opened it (once, for the whole page)
let trapped = false;
function trapTab() {
  if (trapped) return;
  trapped = true;
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Tab' || document.querySelector('.pop')) return;
    const m = topModal();
    if (!m) return;
    const all = [...m.querySelectorAll(FOCUSABLE)].filter((b) => b.offsetParent && !b.closest('[inert]'));
    if (!all.length) { e.preventDefault(); return; }
    const i = all.indexOf(document.activeElement);
    const to = e.shiftKey ? (i <= 0 ? all.length - 1 : -1) : (i < 0 || i === all.length - 1 ? 0 : -1);
    if (to >= 0 || !m.contains(document.activeElement)) { e.preventDefault(); all[Math.max(0, to)]?.focus(); }
  }, true);
}

/** Lets a veil fade out before it goes; `done` runs once it is gone. */
function fadeOut(veil, done) {
  if (reduced() || veil.hidden) { done(); return; }
  veil.classList.add('closing');
  setTimeout(() => { veil.classList.remove('closing'); done(); }, CLOSE_MS);
}

/**
 * A dialog in the app's one frame. Returns { veil, sheet, head, body, foot, close, show, setTitle }.
 *   size     'small' (420), 'medium' (560, the default) or 'wide' (880)
 *   text     a grey line under the title
 *   dismiss  false: a press beside the sheet does not close it (for anything with work in it); Esc still does
 *   cancel   false: Esc and the cross do nothing (while something runs that cannot stop)
 *   onClose  runs once it closed, however that happened
 *   onEnter  Enter anywhere in it (except on a button, a list or a text area) runs this, like pressing the main action
 * Buttons: put them in `foot`; ui.footer(d, ...) lays out Cancel and the main action for you.
 */
export function sheet(title, { text, size = 'medium', cls = '', dismiss = true, onClose, onEnter } = {}) {
  trapTab();
  const was = document.activeElement;
  const titleEl = el('h2', { text: title });
  const cross = el('button', { type: 'button', class: 'icon vclose', 'aria-label': 'Close', title: 'Close (Esc)' }, [icon('x', 16)]);
  const head = el('div', { class: 'vhead' }, [titleEl, cross]);
  const body = el('div', { class: 'vbody' }), foot = el('div', { class: 'vfoot' });
  const s = el('div', { class: `vsheet ${size} ${cls}`.trim(), role: 'dialog', 'aria-modal': 'true', 'aria-label': title, tabindex: '-1' },
    [head, text ? el('p', { class: 'vtext', text }) : null, body, foot]);
  const veil = el('div', { class: 'vveil' }, [s]);
  let closed = false, locked = false;
  const onKey = (e) => {
    if (topModal() !== s) return;
    if (document.querySelector('.pop')) return; // an open list or colour picker takes its own keys
    e.stopPropagation(); // no app shortcuts behind a dialog
    if (e.key === 'Escape') { e.preventDefault(); if (!locked) close(); return; }
    if (e.key === 'Enter' && onEnter && !e.shiftKey && !e.ctrlKey) {
      const t = e.target;
      if (t.closest?.('button, .select-trigger, textarea, a')) return;
      e.preventDefault();
      onEnter();
    }
  };
  function close() {
    if (closed) return;
    closed = true;
    document.removeEventListener('keydown', onKey);
    fadeOut(veil, () => {
      veil.remove();
      if (!topModal()) document.getElementById('main')?.removeAttribute('inert');
      if (was?.isConnected) was.focus?.({ preventScroll: true, focusVisible: false });
      onClose?.();
    });
  }
  cross.addEventListener('click', close);
  if (dismiss) {
    // only a press that starts and ends on the veil (a drag out of a field must not close it)
    let downOnVeil = false;
    veil.addEventListener('pointerdown', (e) => { downOnVeil = e.target === veil; });
    veil.addEventListener('click', (e) => { if (downOnVeil && e.target === veil && !locked) close(); downOnVeil = false; });
  }
  const show = () => {
    document.body.append(veil);
    document.getElementById('main')?.setAttribute('inert', '');
    document.addEventListener('keydown', onKey); // bubbling: the fields inside get their keys first
    // the main action takes the keyboard, unless it destroys something: then Cancel does
    const main = foot.querySelector('button.primary:not(:disabled)');
    const first = s.querySelector('[autofocus]') || (main?.classList.contains('danger') ? main.previousElementSibling : main);
    (first || s).focus({ preventScroll: true, focusVisible: false });
  };
  return {
    veil, sheet: s, head, body, foot, close, show,
    setTitle: (t) => { titleEl.textContent = t; s.setAttribute('aria-label', t); },
    /** While on, nothing closes it (Esc, the cross, a press beside it): for work that cannot stop. */
    lock: (on) => { locked = !!on; cross.disabled = locked; },
  };
}

/** The footer most dialogs want: an optional note at the left, then Cancel and the main action at the right.
 *  Returns { ok, cancel } (the buttons). */
export function footer(d, { ok = 'OK', cancel = 'Cancel', danger = false, icon: okIcon, onOk, note } = {}) {
  const cancelBtn = cancel ? el('button', { type: 'button', text: cancel, onclick: () => d.close() }) : null;
  const okBtn = el('button', { type: 'button', class: danger ? 'primary danger' : 'primary', 'data-icon': okIcon || null, text: ok, onclick: () => onOk?.() });
  d.foot.append(...[note ? el('span', { class: 'vfoot-note', text: note }) : null, el('span', { class: 'grow' }), cancelBtn, okBtn].filter(Boolean));
  return { ok: okBtn, cancel: cancelBtn };
}

/** Asks a yes or no question in the app's dialog; resolves true for the main action. Enter confirms, Esc cancels. */
export function confirm({ title, text, ok = 'OK', cancel = 'Cancel', danger = false, icon: okIcon, detail } = {}) {
  return new Promise((resolve) => {
    let answer = false;
    const d = sheet(title, { size: 'small', text, onClose: () => resolve(answer), onEnter: () => { answer = true; d.close(); } });
    if (detail) d.body.append(detail instanceof Node ? detail : el('div', { class: 'vnote' }, [icon('info', 16), el('span', { text: detail })]));
    else d.body.classList.add('empty');
    footer(d, { ok, cancel, danger, icon: okIcon, onOk: () => { answer = true; d.close(); } });
    d.show();
  });
}

/** A dialog over the window (the older API, What's new): `sheetEl` in the middle, kept in the page between opens;
 *  Esc or a press beside it closes it, Tab stays inside, and the keyboard goes to `first` and back. */
export function dialog(sheetEl, first) {
  trapTab();
  sheetEl.setAttribute('aria-modal', 'true');
  const veil = el('div', { class: 'wn-veil vveil', hidden: true }, [sheetEl]);
  document.body.append(veil);
  let was = null, going = false;
  const open = () => {
    if (!veil.hidden && !going) return;
    going = false;
    was = document.activeElement; veil.hidden = false;
    document.getElementById('main')?.setAttribute('inert', '');
    first.focus({ focusVisible: false });
  };
  const hide = () => {
    if (veil.hidden || going) return;
    going = true;
    fadeOut(veil, () => {
      if (!going) return;
      going = false;
      veil.hidden = true;
      if (!topModal()) document.getElementById('main')?.removeAttribute('inert');
      was?.focus?.({ focusVisible: false });
    });
  };
  let downOnVeil = false;
  veil.addEventListener('pointerdown', (e) => { downOnVeil = e.target === veil; });
  veil.addEventListener('click', (e) => { if (downOnVeil && e.target === veil) hide(); downOnVeil = false; });
  document.addEventListener('keydown', (e) => {
    if (veil.hidden || going || topModal() !== sheetEl) return;
    if (document.querySelector('.pop')) return;
    if (e.key === 'Escape') { e.stopPropagation(); hide(); }
  }, true);
  return { veil, open, hide };
}

/* Toasts, Yaqut's: one stack at the bottom middle, the newest in front and up to two older ones peeking out
   behind it, a little smaller. With the mouse on the stack it opens into a list and every timer waits. */
const STACK = { peek: 10, gap: 6, shown: 3, leave: 240 };
let stackOpen = false;
function toastHost() {
  const host = document.getElementById('toasts');
  if (!host.wired) {
    host.wired = true;
    host.addEventListener('mouseenter', () => { stackOpen = true; host.classList.add('open'); for (const t of host.children) t.pause?.(); layoutToasts(); });
    host.addEventListener('mouseleave', () => { stackOpen = false; host.classList.remove('open'); for (const t of host.children) t.resume?.(); layoutToasts(); });
  }
  // with a dialog open the stack would sit under its veil (and inside the inert #main): it moves over the veil,
  // and back to its place in the window once no dialog is open
  const veil = document.querySelector('.vveil:not([hidden]):not(.closing), .wn-veil:not([hidden])');
  if (veil && !host.anchor) {
    host.anchor = document.createComment('toasts');
    host.before(host.anchor);
    document.body.append(host);
    host.classList.add('over-veil');
  } else if (!veil && host.anchor) {
    host.anchor.replaceWith(host);
    host.anchor = null;
    host.classList.remove('over-veil');
  }
  return host;
}
function layoutToasts() {
  const host = document.getElementById('toasts');
  const order = [...host.children].filter((t) => !t.leaving).reverse(); // newest first
  if (!order.length) { stackOpen = false; host.classList.remove('open'); host.style.height = '0px'; return; }
  for (const t of order) { t.style.height = ''; t.natural = t.offsetHeight; }
  const front = order[0].natural;
  let sum = 0;
  order.forEach((t, i) => {
    const behind = !stackOpen && i > 0, k = Math.min(i, STACK.shown - 1);
    t.classList.toggle('behind', behind);
    t.inert = behind;
    t.style.zIndex = String(100 - i);
    t.style.height = behind ? front + 'px' : '';
    t.style.transform = `translateY(${stackOpen ? -sum : -STACK.peek * k}px) scale(${stackOpen ? 1 : 1 - 0.05 * k})`;
    t.style.opacity = !stackOpen && i >= STACK.shown ? '0' : '1';
    sum += t.natural + STACK.gap;
  });
  host.style.height = (stackOpen ? sum - STACK.gap : front + STACK.peek * Math.min(order.length - 1, STACK.shown - 1)) + 'px';
}
function dropToast(t) {
  if (t.leaving) return;
  t.leaving = true;
  clearTimeout(t.timer);
  const m = /translateY\((-?[\d.]+)px\)(.*)/.exec(t.style.transform);
  if (m) t.style.transform = `translateY(${Number(m[1]) + 12}px)${m[2]}`;
  t.style.opacity = '0';
  layoutToasts();
  setTimeout(() => { t.remove(); layoutToasts(); }, STACK.leave);
}

/** A message over the picture. kind: '' (plain), 'done', 'error' or 'update' (Huss's own update: a blue mark, a
 *  finished bar and a blue button); action: { label, run }; ms 0 keeps it until closed. The first sentence is
 *  the title, the rest a grey line under it. */
export function toast(text, kind = '', action = null, ms = 5000) {
  if (!kind && /^Show/.test(action?.label || '')) kind = 'done'; // "Saved x · Show in folder"
  const host = toastHost();
  text = String(text);
  // saying the same thing again starts it over
  for (const o of [...host.children].filter((x) => x.text === text)) { o.leaving = true; clearTimeout(o.timer); o.remove(); }
  const m = /^(.+?[.!?])\s+(\S[\s\S]*)$/.exec(text.trim());
  const [title, line] = m && m[1].length >= 8 ? [m[1], m[2]] : [text, ''];
  const words = el('div', { class: 'toast-words' }, [el('div', { class: 'toast-title', text: title })]);
  if (line) words.append(el('div', { class: 'toast-line', text: line }));
  if (kind === 'update') words.append(el('div', { class: 'toast-done-bar' }));
  const t = el('div', { class: 'toast ' + kind, role: kind === 'error' ? 'alert' : 'status' },
    [icon({ error: 'alert', done: 'done', update: 'done' }[kind] || 'info', 18), words]);
  t.text = text;
  if (action) {
    t.append(el('button', { type: 'button', class: kind === 'update' ? 'primary toast-btn' : 'toast-btn', text: action.label, onclick: async () => {
      dropToast(t);
      try { await action.run(); } catch (e) { toast(String(e?.message || e), 'error'); }
    } }));
  }
  if (kind !== 'update') t.append(el('button', { type: 'button', class: 'toast-x', 'aria-label': 'Dismiss', onclick: () => dropToast(t) }, [icon('x', 16)]));
  // timers wait while the stack is open
  let left = ms ? (kind === 'error' ? ms * 2 : ms) : 0, started = 0;
  t.pause = () => { if (!left || t.leaving) return; clearTimeout(t.timer); left = Math.max(800, left - (Date.now() - started)); };
  t.resume = () => { if (!left || t.leaving) return; started = Date.now(); t.timer = setTimeout(() => dropToast(t), left); };
  // the ones that wait for an answer stay; past six the oldest others go
  t.keep = !ms;
  const live = [...host.children].filter((x) => !x.leaving && !x.keep);
  for (const o of live.slice(0, Math.max(0, live.length - 5))) dropToast(o);
  t.style.transform = 'translateY(24px)';
  t.style.opacity = '0';
  host.append(t);
  requestAnimationFrame(() => requestAnimationFrame(layoutToasts));
  if (!stackOpen) t.resume();
  return t;
}
