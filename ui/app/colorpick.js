// Huss's own colour picker, in place of the browser's. Every <input type="color"> keeps working as before:
// a click opens this popover instead, and picks are written back to the input with real 'input' / 'change'
// events, so the code that listens to the input never knows the difference.
import { icon } from './icons.js';

const EDGE = 8, GAP = 6, R = 7; // R: handle radius
let cur = null; // { input, pop, close }

const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

function hexToHsv(hex) {
  let h = String(hex || '').replace('#', '');
  if (h.length === 3) h = [...h].map((c) => c + c).join('');
  const n = parseInt(h, 16);
  if (h.length !== 6 || Number.isNaN(n)) return { h: 0, s: 0, v: 1 };
  const r = (n >> 16 & 255) / 255, g = (n >> 8 & 255) / 255, b = (n & 255) / 255;
  const mx = Math.max(r, g, b), d = mx - Math.min(r, g, b);
  let hu = 0;
  if (d) hu = mx === r ? ((g - b) / d + 6) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return { h: hu * 60, s: mx ? d / mx : 0, v: mx };
}

function hsvToHex({ h, s, v }) {
  const f = (k) => { const x = (k + h / 60) % 6; return v - v * s * Math.max(0, Math.min(x, 4 - x, 1)); };
  return '#' + [f(5), f(3), f(1)].map((c) => Math.round(c * 255).toString(16).padStart(2, '0')).join('');
}

const parseHex = (t) => { const m = String(t).trim().replace(/^#/, ''); return /^([0-9a-f]{3}|[0-9a-f]{6})$/i.test(m) ? '#' + (m.length === 3 ? [...m].map((c) => c + c).join('') : m).toLowerCase() : null; };

/** Drag on el: fn(x 0..1, y 0..1) on press and while moving. */
function drag(el, fn, done) {
  el.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    // handles travel inside the track (R from each end), so 0 and 1 sit flush with its edges
    const at = (ev) => { const r = el.getBoundingClientRect(); fn(clamp((ev.clientX - r.left - R) / (r.width - 2 * R), 0, 1), clamp((ev.clientY - r.top - R) / (r.height - 2 * R), 0, 1)); };
    at(e);
    const move = (ev) => at(ev);
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up); el.removeEventListener('pointercancel', up); done(); };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
  });
}

function close() {
  if (!cur) return;
  const c = cur; cur = null;
  c.cleanup();
  c.pop.remove();
}

/** Under the colour's row (over it without room there), ending where the row ends, like the dropdown lists. */
function place(anchor, pop) {
  const a = (anchor.closest('.ctl.box') || anchor).getBoundingClientRect(), w = pop.offsetWidth, h = pop.offsetHeight;
  pop.style.left = clamp(a.right - w, EDGE, innerWidth - w - EDGE) + 'px';
  const below = innerHeight - a.bottom - GAP - EDGE;
  const up = below < h && a.top - GAP - EDGE > below;
  pop.style.top = (up ? Math.max(EDGE, a.top - GAP - h) : Math.min(a.bottom + GAP, innerHeight - h - EDGE)) + 'px';
  pop.classList.toggle('pop-above', up);
}

function open(input) {
  if (cur?.input === input) { close(); return; }
  close();
  let hsv = hexToHsv(input.value), changed = false;
  const el = (tag, cls, kids = []) => { const n = document.createElement(tag); if (cls) n.className = cls; n.append(...kids); return n; };

  const svDot = el('i'), sv = el('div', 'cp-sv', [svDot]);
  const hueDot = el('i'), hue = el('div', 'cp-hue', [hueDot]);
  const hex = el('input', 'cp-hex-in'); hex.spellcheck = false; hex.maxLength = 7; hex.setAttribute('aria-label', 'Hex colour');
  const hexBox = el('label', 'cp-hex', [el('span', 'cp-hex-lbl', ['Hex']), hex]);
  const row = el('div', 'cp-row', [hexBox]);
  if (window.EyeDropper) {
    const pip = el('button', 'cp-pip', [icon('pipette', 16)]);
    pip.type = 'button'; pip.setAttribute('aria-label', 'Pick a colour from the screen');
    pip.addEventListener('click', async () => {
      try { const r = await new window.EyeDropper().open(); hsv = hexToHsv(r.sRGBHex); paint(true); commit(); } catch { /* cancelled */ }
    });
    row.append(pip);
  }
  const pop = el('div', 'pop cpick', [sv, hue, row]);
  pop.setAttribute('role', 'dialog'); pop.setAttribute('aria-label', 'Colour');

  function paint(emit) {
    const col = hsvToHex(hsv);
    sv.style.setProperty('--hue', `hsl(${hsv.h} 100% 50%)`);
    svDot.style.left = `calc(${R}px + ${hsv.s} * (100% - ${2 * R}px))`; svDot.style.top = `calc(${R}px + ${1 - hsv.v} * (100% - ${2 * R}px))`; svDot.style.background = col;
    hueDot.style.left = `calc(${R}px + ${hsv.h / 360} * (100% - ${2 * R}px))`; hueDot.style.background = `hsl(${hsv.h} 100% 50%)`;
    if (document.activeElement !== hex) hex.value = col.slice(1).toUpperCase();
    if (emit && input.value !== col) { input.value = col; changed = true; input.dispatchEvent(new Event('input', { bubbles: true })); }
  }
  const commit = () => { if (changed) { changed = false; input.dispatchEvent(new Event('change', { bubbles: true })); } };

  // the keyboard works too: arrows move the handle a step, Shift a big step
  sv.tabIndex = 0; sv.setAttribute('role', 'slider'); sv.setAttribute('aria-label', 'Saturation and brightness');
  hue.tabIndex = 0; hue.setAttribute('role', 'slider'); hue.setAttribute('aria-label', 'Hue');
  const nudge = (e, fn) => {
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
    if (!d) return;
    e.preventDefault(); e.stopPropagation();
    fn(d[0] * (e.shiftKey ? 0.1 : 0.01), d[1] * (e.shiftKey ? 0.1 : 0.01));
    paint(true); commit();
  };
  sv.addEventListener('keydown', (e) => nudge(e, (dx, dy) => { hsv = { ...hsv, s: clamp(hsv.s + dx, 0, 1), v: clamp(hsv.v + dy, 0, 1) }; }));
  hue.addEventListener('keydown', (e) => nudge(e, (dx, dy) => { hsv = { ...hsv, h: clamp(hsv.h + (dx || dy) * 360, 0, 359.9) }; }));
  drag(sv, (x, y) => { hsv = { ...hsv, s: x, v: 1 - y }; paint(true); }, commit);
  drag(hue, (x) => { hsv = { ...hsv, h: Math.min(x * 360, 359.9) }; paint(true); }, commit);
  hex.addEventListener('input', () => { const c = parseHex(hex.value); if (c) { const k = hexToHsv(c); hsv = k.s === 0 ? { ...k, h: hsv.h } : k; paint(true); } });
  hex.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') { hex.blur(); } if (e.key === 'Escape') close(); });
  hex.addEventListener('blur', () => { hex.value = hsvToHex(hsv).slice(1).toUpperCase(); commit(); });

  document.body.append(pop);
  paint(false);
  place(input, pop);

  const host = input.closest('label') || input; // clicking the row again toggles it, not close-then-reopen
  const onPress = (e) => { if (!pop.contains(e.target) && !host.contains(e.target)) close(); };
  const onKey = (e) => { if (e.key === 'Escape') { e.stopPropagation(); close(); input.focus(); } };
  const onScroll = (e) => {
    if (pop.contains(e.target)) return;
    const a = input.getBoundingClientRect();
    if (!a.width || a.bottom < 0 || a.top > innerHeight) { close(); return; } // its row scrolled away
    place(input, pop);
  };
  document.addEventListener('pointerdown', onPress, true);
  document.addEventListener('keydown', onKey, true);
  addEventListener('scroll', onScroll, true);
  addEventListener('resize', onScroll);
  cur = { input, pop, cleanup: () => {
    commit();
    document.removeEventListener('pointerdown', onPress, true);
    document.removeEventListener('keydown', onKey, true);
    removeEventListener('scroll', onScroll, true);
    removeEventListener('resize', onScroll);
  } };
}

/** Once, at start: every colour input opens this picker instead of the browser's. */
export function initColorPicker() {
  document.addEventListener('click', (e) => {
    const t = e.target;
    if (!(t instanceof HTMLInputElement) || t.type !== 'color') return;
    e.preventDefault();
    if (!t.disabled) open(t);
  }, true);
}
