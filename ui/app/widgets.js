// Yaqut's dropdown, tooltip and pop-in motion, for every <select> and title= in Huss.
// Each native <select> stays in the page, hidden, as the source of truth: code keeps reading and setting
// .value and listening for 'change'; the styled trigger mirrors it and writes picks back with a 'change' event.
import { icon } from './icons.js';
import { initColorPicker } from './colorpick.js';

const GAP = 6, EDGE = 8, TIP_GAP = 10, TIP_DELAY = 250;

/* ------------------------------------------------------------ dropdowns */

let open = null; // { sel, trig, pop, rows, active, close }

// "Label  ·  hint" (two spaces each side; option.text would collapse them): the list shows the hint at the right, quieter
const optionsOf = (sel) => [...sel.options].map((o, i) => ({ i, text: o.textContent, value: o.value, disabled: o.disabled, sep: o.disabled && /^[─—-]+$/.test(o.text.trim()) }));

function sync(sel) {
  const t = sel._trigger;
  if (!t) return;
  const o = sel.options[sel.selectedIndex];
  t.value.textContent = o ? o.textContent.split('  ·  ')[0] : '';
  t.btn.disabled = sel.disabled;
  t.btn.hidden = sel.hidden;
  const tip = sel.getAttribute('title');
  if (tip) { t.btn.dataset.tip = tip; sel.removeAttribute('title'); }
}

function place(anchor, pop, matchWidth = true) {
  const a = anchor.getBoundingClientRect();
  // a value in a labelled box: the list ends where the box ends, so it stays inside the panel
  const box = anchor.closest('.ctl.pick:not(.part)')?.getBoundingClientRect();
  const min = matchWidth ? a.width : 0;
  pop.style.minWidth = min + 'px';
  const width = Math.min(Math.max(min, pop.offsetWidth), innerWidth - 2 * EDGE);
  const below = innerHeight - a.bottom - GAP - EDGE, over = a.top - GAP - EDGE;
  pop.style.maxHeight = '280px';
  const flip = below < Math.min(280, pop.scrollHeight) && over > below; // up when the whole list does not fit under it
  pop.style.left = Math.min(Math.max(box ? box.right - width : a.left, EDGE), innerWidth - width - EDGE) + 'px';
  if (flip) { pop.style.top = ''; pop.style.bottom = (innerHeight - (box || a).top + GAP) + 'px'; pop.style.maxHeight = Math.min(280, over) + 'px'; }
  else { pop.style.bottom = ''; pop.style.top = ((box || a).bottom + GAP) + 'px'; pop.style.maxHeight = Math.min(280, below) + 'px'; }
  pop.classList.toggle('pop-above', flip);
}

function closeOpen() {
  if (!open) return;
  const o = open; open = null;
  o.pop.remove();
  o.trig.classList.remove('open');
  o.trig.setAttribute('aria-expanded', 'false');
  removeEventListener('scroll', o.onScroll, true);
  removeEventListener('resize', o.onScroll);
  document.removeEventListener('pointerdown', o.onPress, true);
}

function pick(sel, i) {
  if (sel.selectedIndex !== i) {
    sel.selectedIndex = i;
    sel.dispatchEvent(new Event('input', { bubbles: true }));
    sel.dispatchEvent(new Event('change', { bubbles: true }));
  }
  sync(sel);
}

function openList(sel) {
  if (open?.sel === sel) { closeOpen(); return; }
  closeOpen();
  hideTip();
  const trig = sel._trigger.btn;
  const pop = document.createElement('div');
  pop.className = 'pop';
  pop.setAttribute('role', 'listbox');
  const rows = [];
  for (const o of optionsOf(sel)) {
    if (o.sep) { pop.append(Object.assign(document.createElement('div'), { className: 'pop-sep' })); continue; }
    const [text, hint] = o.text.split('  ·  ');
    const r = document.createElement('div');
    r.className = 'pop-option' + (o.i === sel.selectedIndex ? ' selected' : '') + (o.disabled ? ' disabled' : '');
    r.setAttribute('role', 'option');
    r.append(Object.assign(document.createElement('span'), { className: 'pop-option-label', textContent: text }));
    if (hint) r.append(Object.assign(document.createElement('span'), { className: 'pop-option-hint', textContent: hint }));
    if (o.i === sel.selectedIndex) { const t = icon('check', 15); t.classList.add('pop-option-tick'); r.append(t); }
    if (!o.disabled) {
      r.addEventListener('click', () => { pick(sel, o.i); closeOpen(); trig.focus(); });
      r.addEventListener('mousemove', () => setActive(rows.indexOf(r)));
    }
    r._i = o.i; r._disabled = o.disabled;
    rows.push(r);
    pop.append(r);
  }
  pop.addEventListener('mousedown', (e) => e.preventDefault()); // keep focus on the trigger
  document.body.append(pop);
  const onScroll = (e) => { if (e?.target && pop.contains(e.target)) return; place(trig, pop); };
  const onPress = (e) => { if (!pop.contains(e.target) && !(trig.closest('.ctl.pick:not(.part)') || trig).contains(e.target)) closeOpen(); };
  open = { sel, trig, pop, rows, active: -1, onScroll, onPress };
  place(trig, pop);
  trig.focus({ preventScroll: true }); // the keys go to it however it was opened
  trig.classList.add('open');
  trig.setAttribute('aria-expanded', 'true');
  setActive(Math.max(0, rows.findIndex((r) => r._i === sel.selectedIndex)));
  addEventListener('scroll', onScroll, true);
  addEventListener('resize', onScroll);
  document.addEventListener('pointerdown', onPress, true);
}

function setActive(n) {
  if (!open || n < 0 || n >= open.rows.length) return;
  open.rows[open.active]?.classList.remove('active');
  open.active = n;
  open.rows[n].classList.add('active');
  open.rows[n].scrollIntoView({ block: 'nearest' });
}

function step(dir) {
  const { rows } = open;
  let n = open.active;
  do { n += dir; } while (n >= 0 && n < rows.length && rows[n]._disabled);
  if (n >= 0 && n < rows.length) setActive(n);
}

let typed = '', typedAt = 0;
function onKey(sel, e) {
  const k = e.key;
  if (!open || open.sel !== sel) {
    if (k === 'ArrowDown' || k === 'ArrowUp' || k === 'Enter' || k === ' ') { e.preventDefault(); e.stopPropagation(); openList(sel); }
    return;
  }
  e.stopPropagation();
  if (k === 'Escape' || k === 'Tab') { if (k === 'Escape') e.preventDefault(); closeOpen(); return; }
  e.preventDefault();
  if (k === 'ArrowDown') step(1);
  else if (k === 'ArrowUp') step(-1);
  else if (k === 'Home') { open.active = -1; step(1); }
  else if (k === 'End') { open.active = open.rows.length; step(-1); }
  else if (k === 'Enter' || k === ' ') { const r = open.rows[open.active]; if (r && !r._disabled) pick(sel, r._i); closeOpen(); }
  else if (k.length === 1) {
    typed = (performance.now() - typedAt > 700 ? '' : typed) + k.toLowerCase(); typedAt = performance.now();
    const n = open.rows.findIndex((r) => !r._disabled && r.textContent.toLowerCase().startsWith(typed));
    if (n >= 0) setActive(n);
  }
}

/** Puts a styled trigger in front of a native select (once). */
export function enhanceSelect(sel) {
  if (sel._trigger || sel.multiple || sel.closest('[data-native-select]')) return;
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'select-trigger' + (sel.className ? ' ' + sel.className : '');
  if (sel.id) btn.dataset.for = sel.id;
  btn.setAttribute('aria-haspopup', 'listbox');
  btn.setAttribute('aria-expanded', 'false');
  const value = Object.assign(document.createElement('span'), { className: 'select-value' });
  const chev = icon('chevron-down', 16); chev.classList.add('select-chevron');
  btn.append(value, chev);
  sel._trigger = { btn, value };
  sel.classList.add('native-select');
  sel.tabIndex = -1;
  sel.after(btn);
  btn.addEventListener('click', () => openList(sel));
  btn.addEventListener('keydown', (e) => onKey(sel, e));
  sel.addEventListener('change', () => sync(sel));
  // code that sets .value / .selectedIndex directly fires no event: mirror those too
  for (const prop of ['value', 'selectedIndex']) {
    const d = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, prop);
    Object.defineProperty(sel, prop, { configurable: true, get() { return d.get.call(this); }, set(v) { d.set.call(this, v); sync(this); } });
  }
  new MutationObserver(() => sync(sel)).observe(sel, { childList: true, subtree: true, attributes: true, attributeFilter: ['disabled', 'hidden', 'title', 'selected'] });
  sync(sel);
}

/* ------------------------------------------------------------ tooltips */

let tipEl = null, tipFor = null, tipTimer = 0;

function hideTip() {
  clearTimeout(tipTimer);
  tipEl?.remove(); tipEl = null;
}

function showTip(el) {
  hideTip();
  const text = el.dataset.tip;
  if (!text || !el.isConnected) return;
  const t = document.createElement('div');
  t.className = 'tip';
  t.setAttribute('role', 'tooltip');
  const [first, ...rest] = text.split('\n');
  if (rest.length && first.length < 40) {
    t.append(Object.assign(document.createElement('span'), { className: 'tip-label', textContent: first }));
    t.append(Object.assign(document.createElement('span'), { className: 'tip-text', textContent: rest.join('\n') }));
  } else t.append(Object.assign(document.createElement('span'), { className: 'tip-text', textContent: text }));
  document.body.append(t);
  const a = el.getBoundingClientRect(), w = t.offsetWidth, h = t.offsetHeight;
  const below = a.top - h - TIP_GAP < EDGE;
  const cx = a.left + a.width / 2;
  const left = Math.min(Math.max(cx - w / 2, EDGE), innerWidth - w - EDGE);
  t.style.left = left + 'px';
  t.style.top = (below ? a.bottom + TIP_GAP : a.top - h - TIP_GAP) + 'px';
  t.style.setProperty('--tip-arrow', Math.min(Math.max(cx - left, 14), w - 14) + 'px');
  if (below) t.classList.add('tip-below');
  tipEl = t;
}

/** The innermost item with a tip under the pointer; a title= turns into data-tip so the browser's own box never shows. */
function tipTarget(node) {
  const el = node?.closest?.('[title], [data-tip]');
  if (!el || el.closest('.pop, .tip')) return null;
  if (el.hasAttribute('title')) {
    const t = el.getAttribute('title');
    el.removeAttribute('title');
    if (t) el.dataset.tip = t;
  }
  return el.dataset.tip ? el : null;
}

function watchTips() {
  document.addEventListener('mousemove', (e) => {
    const el = e.buttons ? null : tipTarget(document.elementFromPoint(e.clientX, e.clientY));
    if (el === tipFor) return;
    tipFor = el;
    hideTip();
    if (el && el.getAttribute('aria-expanded') !== 'true') tipTimer = setTimeout(() => { if (tipFor === el) showTip(el); }, TIP_DELAY);
  }, { passive: true });
  const reset = () => { hideTip(); };
  document.addEventListener('pointerdown', reset, true);
  document.addEventListener('wheel', reset, { passive: true, capture: true });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape') hideTip(); }, true);
  document.documentElement.addEventListener('mouseleave', () => { tipFor = null; hideTip(); });
  // keyboard focus shows the tip too
  document.addEventListener('focusin', (e) => { if (e.target.matches?.(':focus-visible')) { const el = tipTarget(e.target); if (el === e.target) { tipFor = el; showTip(el); } } });
  document.addEventListener('focusout', () => { hideTip(); });
}

/* ------------------------------------------------------------ start */

/** Buttons with data-icon="name" get that Hugeicons icon in front of their label. */
function addIcon(el) {
  if (el.querySelector(':scope > svg')) return;
  const ic = icon(el.dataset.icon, 16);
  if (ic) el.prepend(ic);
}

export function initWidgets() {
  initColorPicker();
  document.querySelectorAll('select').forEach(enhanceSelect);
  document.querySelectorAll('[data-icon]').forEach(addIcon);
  new MutationObserver((list) => {
    for (const m of list) for (const n of m.addedNodes) {
      if (n.nodeType !== 1) continue;
      if (n.tagName === 'SELECT') enhanceSelect(n);
      else n.querySelectorAll?.('select').forEach(enhanceSelect);
      if (n.dataset?.icon) addIcon(n);
      n.querySelectorAll?.('[data-icon]').forEach(addIcon);
    }
  }).observe(document.body, { childList: true, subtree: true });
  watchTips();
}

/** A search field in Yaqut's style: magnifier, the input, and an optional shortcut key hint. */
export function searchBox(input, keyHint) {
  const box = document.createElement('label');
  box.className = 'search-box';
  const ic = icon('search', 16);
  box.append(ic, input);
  if (keyHint) box.append(Object.assign(document.createElement('kbd'), { className: 'search-key', textContent: keyHint }));
  return box;
}
