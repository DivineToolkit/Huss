// "What's new" (1.2.7 whatsnew.js): the version beside the app's name opens a card with this version's notes from
// ui/changelog.json; the card opens by itself once after the app was updated (not on a fresh install).
// lastSeenVersion is kept in the settings store (1.2.7: localStorage skinshot.lastSeenVersion).
import { ctx, $ } from './core.js';
import { getKey, setKey } from './settings.js';
import * as ui from './ui.js';
import { icon } from './icons.js';

const SEEN = 'lastSeenVersion';

/** "2.0.0-alpha.0" -> [2, 0, 0] */
const parts = (v) => String(v || '').split('-')[0].split('.').map((n) => Number(n) || 0);
export const newer = (a, b) => {
  const pa = parts(a), pb = parts(b);
  for (let i = 0; i < 3; i++) if ((pa[i] || 0) !== (pb[i] || 0)) return (pa[i] || 0) > (pb[i] || 0);
  return false;
};
const base = (v) => String(v || '').split('-')[0];
const longDate = (iso) => {
  if (!iso) return '';
  const d = new Date(iso + 'T12:00:00');
  return isNaN(d) ? '' : d.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' });
};

export async function setupWhatsNew(version) {
  let log = [];
  try { log = await (await fetch('changelog.json', { cache: 'no-store' })).json(); } catch { /* no notes: the chip still shows */ }
  version = version || log[0]?.version || '';
  if (!version) return null;
  const rel = log.find((r) => r.version === version) || log.find((r) => r.version === base(version)) || log[0] || { version, items: [] };

  const items = (r) => ui.el('ul', { class: 'wn-items' }, (r.items || []).map((t) => ui.el('li', { text: t })));
  // the versions before this one, from the same notes: read here, no browser needed
  const older = log.filter((r) => r !== rel && newer(rel.version, r.version) && r.items?.length);
  const releases = ui.el('button', { type: 'button', class: 'wn-link', 'data-icon': 'arrow', text: 'All releases on GitHub', title: 'Opens the releases page in your browser' });
  releases.addEventListener('click', () => { const url = 'https://github.com/DivineToolkit/Huss/releases'; Promise.resolve(ctx.tauri?.opener?.openUrl(url)).catch(() => window.open(url, '_blank')); });
  const history = ui.el('div', { class: 'wn-history', hidden: true }, [
    ...older.map((r) => ui.el('section', {}, [
      ui.el('h3', {}, [ui.el('span', { text: 'Huss ' + base(r.version) }), longDate(r.date) ? ui.el('small', { text: longDate(r.date) }) : null]),
      items(r),
    ])),
    releases,
  ]);
  const scroller = ui.el('div', { class: 'wn-body' }, [items(rel), history]);
  const done = ui.el('button', { type: 'button', class: 'primary', text: 'Got it' });
  const earlier = ui.el('button', { type: 'button', text: 'Earlier versions', 'aria-expanded': 'false' });
  earlier.addEventListener('click', () => {
    const on = history.hidden;
    history.hidden = !on;
    earlier.textContent = on ? 'Hide earlier versions' : 'Earlier versions';
    earlier.setAttribute('aria-expanded', String(on));
    if (on) history.scrollIntoView({ block: 'start', behavior: 'smooth' });
    else scroller.scrollTop = 0;
  });
  const cross = ui.el('button', { type: 'button', class: 'icon', 'aria-label': 'Close', title: 'Close (Esc)' }, [icon('x', 16)]);
  const sheet = ui.el('div', { class: 'wn-sheet', role: 'dialog', 'aria-label': "What's new" }, [
    ui.el('div', { class: 'wn-head' }, [
      ui.el('div', { class: 'wn-title' }, [
        ui.el('b', { text: "What's new in Huss " + base(rel.version) }),
        longDate(rel.date) ? ui.el('small', { text: longDate(rel.date) }) : null,
      ]),
      cross,
    ]),
    scroller,
    ui.el('div', { class: 'wn-foot' }, [
      older.length ? earlier : releases, ui.el('span', { class: 'grow' }), done,
    ]),
  ]);
  const { open: show, hide } = ui.dialog(sheet, done);
  const open = () => {
    history.hidden = true; earlier.textContent = 'Earlier versions'; earlier.setAttribute('aria-expanded', 'false');
    show(); scroller.scrollTop = 0; setKey(SEEN, version);
  };
  done.addEventListener('click', hide);
  cross.addEventListener('click', hide);

  // the version shows on the skin card; What's new is in the skin menu
  ctx.appVersion = version;

  // once after an update; a fresh install has nothing to announce
  let seen = await getKey(SEEN);
  if (seen == null && (await getKey('settings.v3')) != null) seen = '1.0.0'; // settings from before this was stored
  if (seen == null) setKey(SEEN, version);
  else if (newer(version, seen) && rel.version && base(rel.version) === base(version)) setTimeout(open, 600);
  ctx.whatsNew = { open, hide };
  ctx.refreshSkinCard?.();
  return ctx.whatsNew;
}

const portraits = new Map();
/** A champion's (League) or hero's (Deadlock) square picture as a data URL, or null when the game is not there. */
export function portrait(game, champ) {
  const key = game + ':' + String(champ).toLowerCase();
  if (!portraits.has(key)) {
    const call = game === 'deadlock'
      ? ctx.invoke('deadlock_hero_icon', { hero: String(champ) })
      : ctx.invoke('champion_icon', { c: String(champ).toLowerCase().replace(/[^a-z0-9]/g, '') });
    portraits.set(key, call.then((buf) => {
      const dv = new DataView(buf), w = dv.getUint32(0, true), h = dv.getUint32(4, true);
      const c = document.createElement('canvas'); c.width = 80; c.height = 80;
      const src = document.createElement('canvas'); src.width = w; src.height = h;
      src.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h), 0, 0);
      // a square from the middle of the picture (Deadlock's are not square)
      const side = Math.min(w, h);
      const g = c.getContext('2d'); g.imageSmoothingQuality = 'high';
      g.drawImage(src, (w - side) / 2, 0, side, side, 0, 0, 80, 80);
      return c.toDataURL('image/png');
    }).catch(() => null));
  }
  return portraits.get(key);
}

/** The champion's (League) or hero's (Deadlock) picture from the installed game on the skin card. */
let iconSeq = 0;
export async function showChampionIcon(champ) {
  const img = $('skin-icon');
  if (!img) return;
  const seq = ++iconSeq;
  img.hidden = true;
  if (!champ || !ctx.state.game) return;
  const src = await portrait(ctx.state.game, champ);
  if (seq !== iconSeq || !src) return; // no game install, or no picture: the name alone is fine
  img.src = src;
  img.title = champ;
  img.hidden = false;
}
