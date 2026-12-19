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
  const paint = () => {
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
  new ResizeObserver(() => paint()).observe(row);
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
  onRefresh(() => { if (document.activeElement !== input) input.value = toPos(obj[key]); val.textContent = fmt(obj[key], o); paint(); });
  input.value = toPos(obj[key]); val.textContent = fmt(obj[key], o); paint();
  host.append(row);
  return row;
}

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
    if (it.isOn) onRefresh(() => btn.classList.toggle('on', !!it.isOn()));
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

/** A dialog over the window: `sheet` in the middle; Esc or a press beside it closes it, Tab stays inside, and the
 *  keyboard goes to `first` and back to where it was. */
export function dialog(sheet, first) {
  sheet.setAttribute('aria-modal', 'true');
  const veil = el('div', { class: 'wn-veil', hidden: true }, [sheet]);
  document.body.append(veil);
  let was = null;
  const open = () => { if (!veil.hidden) return; was = document.activeElement; veil.hidden = false; first.focus({ focusVisible: false }); };
  const hide = () => { if (veil.hidden) return; veil.hidden = true; was?.focus?.({ focusVisible: false }); };
  veil.addEventListener('pointerdown', (e) => { if (e.target === veil) hide(); });
  document.addEventListener('keydown', (e) => {
    if (veil.hidden) return;
    if (e.key === 'Escape') { e.stopPropagation(); hide(); return; }
    if (e.key !== 'Tab') return;
    const all = [...sheet.querySelectorAll('button:not(:disabled), input:not(:disabled)')].filter((b) => b.offsetParent);
    const i = all.indexOf(document.activeElement), to = e.shiftKey ? (i <= 0 ? all.length - 1 : -1) : (i < 0 || i === all.length - 1 ? 0 : -1);
    if (to >= 0) { e.preventDefault(); all[to]?.focus(); }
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
  if (kind !== 'update') t.append(el('button', { type: 'button', class: 'toast-btn', text: 'Dismiss', onclick: () => dropToast(t) }));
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
