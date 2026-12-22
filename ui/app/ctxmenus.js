// Right-click menus: pose tiles, the parts list and the picture. They use the shared menu (menu.js); every row works.
import { ctx, $, prettyName } from './core.js';
import { openMenu } from './menu.js';
import { CAMERA_KEYS } from './keys.js';

const S = ctx.state;
const at = (e) => ({ x: e.clientX, y: e.clientY });

/* ------------------------------------------------------------ pose tiles */

document.addEventListener('contextmenu', (e) => {
  const tile = e.target.closest?.('#pose-grid .tile');
  if (!tile) return;
  const clip = S.clips.find((c) => c.tile === tile);
  if (!clip) return;
  e.preventDefault();
  const fav = ctx.isFav?.(clip.name);
  const video = S.mode === 'video';
  openMenu({
    ...at(e),
    items: [
      { label: video ? 'Use this animation' : 'Show this pose', icon: 'play', onSelect: () => ctx.selectAnimation(clip.index) },
      !video && { label: 'Export this pose', icon: 'image-down', disabled: S.exporting, onSelect: () => { ctx.selectAnimation(clip.index); setTimeout(() => ctx.exportPicture(), 60); } },
      { separator: true },
      { label: fav ? 'Remove from favourites' : 'Add to favourites', icon: 'star', onSelect: () => ctx.toggleFav(clip.name) },
      { label: 'Copy name', icon: 'copy', onSelect: () => { navigator.clipboard?.writeText(clip.name).then(() => ctx.toast('Copied ' + prettyName(clip.name))).catch(() => {}); } },
    ].filter(Boolean),
  });
});

/* ------------------------------------------------------------ parts */

document.addEventListener('contextmenu', (e) => {
  const row = e.target.closest?.('#parts-list .part');
  if (!row) return;
  const rows = [...document.querySelectorAll('#parts-list .part')];
  const i = rows.indexOf(row), p = S.parts[i];
  if (!p) return;
  e.preventDefault();
  const show = (r, on) => { const cb = r.querySelector('input.switch'); if (cb && cb.checked !== on) { cb.checked = on; cb.dispatchEvent(new Event('change')); } };
  const allShown = S.parts.every((x) => x.visible);
  openMenu({
    ...at(e),
    items: [
      { label: p.visible ? 'Hide this part' : 'Show this part', icon: p.visible ? 'eye-off' : 'eye', onSelect: () => show(row, !p.visible) },
      { label: 'Show only this part', icon: 'eye', disabled: S.parts.length < 2 || (p.visible && S.parts.every((x, j) => j === i || !x.visible)), onSelect: () => rows.forEach((r, j) => show(r, j === i)) },
      { separator: true },
      { label: 'Show all parts', icon: 'eye', disabled: allShown, onSelect: () => rows.forEach((r) => show(r, true)) },
    ],
  });
});

/* ------------------------------------------------------------ the picture */

let down = null;
$('overlay').addEventListener('pointerdown', (e) => { if (e.button === 2) down = { x: e.clientX, y: e.clientY }; }, true);
$('overlay').addEventListener('contextmenu', (e) => {
  // a right drag moves the camera: only a right click opens the menu
  const moved = down && Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4;
  down = null;
  if (moved || !S.loaded || S.mode === 'thumbnail' || S.pickFocus) return;
  const picture = S.mode === 'picture';
  const fs = ctx.isFullscreen();
  openMenu({
    ...at(e),
    items: [
      picture && { label: 'Reset view', icon: 'focus-view', hint: 'R', onSelect: () => ctx.resetView() },
      ...(picture ? [{ separator: true }, { heading: 'Camera' }, ...CAMERA_KEYS.filter((c) => c.id !== 'default').map((c) => ({ label: c.label, hint: c.hint.join(' '), onSelect: () => ctx.applyCamera(c.id) }))] : []),
      picture && { separator: true },
      { label: fs ? 'Leave full screen' : 'Full screen', icon: fs ? 'fullscreen-exit' : 'fullscreen', hint: fs ? 'Esc' : 'Shift F', onSelect: () => ctx.toggleFullscreen() },
      picture && { label: 'Copy picture', icon: 'copy', hint: 'Ctrl Shift C', disabled: S.exporting, onSelect: () => ctx.copyPicture() },
    ].filter(Boolean),
  });
}, true);
