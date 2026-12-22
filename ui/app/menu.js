// A small context / dropdown menu in the Yaqut style. Keyboard navigable, closes on an outside click, Esc, scroll,
// resize or when the window loses focus. While it is open it owns the keyboard (the global shortcuts stay quiet).
//
// API
//   import { openMenu, closeMenu } from './menu.js';
//
//   const m = openMenu({ x, y, items, onClose });          // at a point (a right click): openMenu({ x: e.clientX, y: e.clientY, ... })
//   const m = openMenu({ anchor: buttonEl, items });       // under (or over, when there is no room) an element, left edges aligned
//     placement: 'below' | 'above' (anchor only, default: below if it fits), align: 'start' | 'end' (anchor only)
//   m.close()   m.el (the menu element)   isMenuOpen()   closeMenu()
//
//   items: an array of
//     { label, onSelect, icon, hint, checked, disabled, danger }   a row. `icon` is a Huss icon name, `hint` a key hint
//                                                                  shown on the right ("Ctrl C", "I", "S"); `checked` draws a
//                                                                  tick at the far right; onSelect runs after the menu closed.
//     { separator: true }                                          an inset line
//     { heading: 'Speed' }                                         a small caps title
//   Rows can also be written { label, items: [...] } for nothing (no sub-menus on purpose: keep menus short).
//
//   Keys: Up / Down / Home / End move, Enter or Space picks, Esc closes (focus goes back to what had it), typing a
//   letter jumps to the next row starting with it. Disabled rows are skipped.
import { icon } from './icons.js';

let current = null;

export function isMenuOpen() { return !!current; }
export function closeMenu() { current?.close(); }

const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

export function openMenu({ x = 0, y = 0, anchor = null, items = [], onClose, placement, align = 'start', minWidth = 0 } = {}) {
  closeMenu();
  const back = document.activeElement;
  const root = el('div', 'ymenu');
  root.setAttribute('role', 'menu');
  root.tabIndex = -1;
  if (minWidth) root.style.minWidth = minWidth + 'px';
  const rows = [];
  for (const it of items) {
    if (!it) continue;
    if (it.separator) { root.append(el('div', 'ymenu-sep')); continue; }
    if (it.heading) { root.append(el('div', 'ymenu-head', it.heading)); continue; }
    const row = el('div', 'ymenu-row' + (it.disabled ? ' disabled' : '') + (it.danger ? ' danger' : '') + (it.checked ? ' checked' : ''));
    row.setAttribute('role', it.checked != null ? 'menuitemcheckbox' : 'menuitem');
    if (it.checked != null) row.setAttribute('aria-checked', String(!!it.checked));
    if (it.disabled) row.setAttribute('aria-disabled', 'true');
    const ic = it.icon ? icon(it.icon, 16) : null;
    if (ic) row.append(ic);
    row.append(el('span', 'ymenu-label', it.label));
    if (it.hint) {
      const k = el('kbd', 'ymenu-hint');
      for (const part of String(it.hint).split(' ')) k.append(el('span', '', part));
      row.append(k);
    }
    const tick = el('span', 'ymenu-tick');
    if (it.checked) tick.append(icon('check', 14));
    row.append(tick);
    row._item = it;
    row.addEventListener('pointermove', () => { if (!it.disabled) setActive(rows.indexOf(row)); });
    row.addEventListener('click', (e) => { e.stopPropagation(); pick(row); });
    rows.push(row);
    root.append(row);
  }
  let active = -1;
  function setActive(n) {
    rows[active]?.classList.remove('active');
    active = n;
    if (rows[n]) { rows[n].classList.add('active'); rows[n].scrollIntoView({ block: 'nearest' }); }
  }
  function move(dir) {
    if (!rows.some((r) => !r._item.disabled)) return;
    let n = active;
    do { n = (n + dir + rows.length) % rows.length; } while (rows[n]._item.disabled);
    setActive(n);
  }
  function pick(row) {
    const it = row._item;
    if (it.disabled) return;
    close(false);
    try { it.onSelect?.(); } catch (e) { console.error(e); }
  }
  let typed = '', typedAt = 0;
  const onKey = (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) { if (e.key === 'Escape') close(); return; }
    const k = e.key;
    e.stopPropagation();
    if (k === 'Escape') { e.preventDefault(); close(); return; }
    if (k === 'Tab') { e.preventDefault(); close(); return; }
    if (k === 'ArrowDown') { e.preventDefault(); move(1); }
    else if (k === 'ArrowUp') { e.preventDefault(); move(-1); }
    else if (k === 'Home') { e.preventDefault(); setActive(-1); move(1); }
    else if (k === 'End') { e.preventDefault(); setActive(0); move(-1); }
    else if (k === 'Enter' || k === ' ') { e.preventDefault(); if (rows[active]) pick(rows[active]); }
    else if (k.length === 1) {
      e.preventDefault();
      typed = (performance.now() - typedAt > 700 ? '' : typed) + k.toLowerCase(); typedAt = performance.now();
      const start = Math.max(0, active);
      for (let i = 0; i < rows.length; i++) {
        const r = rows[(start + i + (typed.length === 1 ? 1 : 0)) % rows.length];
        if (!r._item.disabled && r._item.label.toLowerCase().startsWith(typed)) { setActive(rows.indexOf(r)); break; }
      }
    } else e.preventDefault();
  };
  const onDown = (e) => { if (!root.contains(e.target)) close(); };
  const onAway = (e) => { if (e?.target && root.contains(e.target)) return; close(); };
  let closed = false;
  function close(restore = true) {
    if (closed) return;
    closed = true;
    document.removeEventListener('keydown', onKey, true);
    document.removeEventListener('pointerdown', onDown, true);
    document.removeEventListener('contextmenu', onDown, true);
    removeEventListener('blur', onAway);
    removeEventListener('resize', onAway);
    document.removeEventListener('wheel', onAway, true);
    if (current === handle) current = null;
    root.remove();
    if (restore && back?.isConnected && back !== document.body) back.focus?.({ preventScroll: true });
    onClose?.();
  }
  const handle = { el: root, close };
  current = handle;
  document.body.append(root);
  // placement: never past the window's edges
  const w = root.offsetWidth, h = root.offsetHeight, E = 8;
  let left = x, top = y;
  if (anchor) {
    const a = anchor.getBoundingClientRect();
    left = align === 'end' ? a.right - w : a.left;
    const room = { below: innerHeight - a.bottom - E, above: a.top - E };
    const below = placement ? placement === 'below' : room.below >= h || room.below >= room.above;
    top = below ? a.bottom + 6 : a.top - h - 6;
    root.classList.add(below ? 'from-top' : 'from-bottom');
  }
  root.style.left = Math.max(E, Math.min(left, innerWidth - w - E)) + 'px';
  root.style.top = Math.max(E, Math.min(top, innerHeight - h - E)) + 'px';
  document.addEventListener('keydown', onKey, true);
  document.addEventListener('pointerdown', onDown, true);
  document.addEventListener('contextmenu', onDown, true);
  addEventListener('blur', onAway);
  addEventListener('resize', onAway);
  document.addEventListener('wheel', onAway, { passive: true, capture: true });
  root.focus({ preventScroll: true });
  return handle;
}
