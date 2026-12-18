// "What's new" (1.2.7 whatsnew.js): the version beside the app's name opens a card with this version's notes from
// ui/changelog.json; the card opens by itself once after the app was updated (not on a fresh install).
// lastSeenVersion is kept in the settings store (1.2.7: localStorage skinshot.lastSeenVersion).
import { ctx, $ } from './core.js';
import { getKey, setKey } from './settings.js';
import * as ui from './ui.js';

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

  const list = ui.el('ul', { class: 'wn-items' }, (rel.items || []).map((t) => ui.el('li', { text: t })));
  const done = ui.el('button', { type: 'button', text: 'Got it' });
  const sheet = ui.el('div', { class: 'wn-sheet', role: 'dialog', 'aria-label': "What's new" }, [
    ui.el('div', { class: 'wn-head' }, [
      ui.el('small', { text: "What's new" }),
      ui.el('b', { text: 'Huss ' + rel.version }),
      ui.el('small', { text: longDate(rel.date) }),
    ]),
    list,
    ui.el('div', { class: 'wn-foot' }, [
      ui.el('a', { href: '#', text: 'Earlier versions', onclick: (e) => { e.preventDefault(); const url = 'https://github.com/oldeeey/Huss/releases'; Promise.resolve(ctx.tauri?.opener?.openUrl(url)).catch(() => window.open(url, '_blank')); } }),
      done,
    ]),
  ]);
  const veil = ui.el('div', { id: 'whatsnew', class: 'wn-veil', hidden: true }, [sheet]);
  document.body.append(veil);
  const open = () => { veil.hidden = false; list.scrollTop = 0; setKey(SEEN, version); };
  const hide = () => { veil.hidden = true; };
  done.addEventListener('click', hide);
  veil.addEventListener('pointerdown', (e) => { if (e.target === veil) hide(); });
  document.addEventListener('keydown', (e) => { if (!veil.hidden && e.key === 'Escape') hide(); });

  const chip = ui.el('button', { id: 'btn-version', class: 'ver', type: 'button', title: "What's new", text: version, onclick: open });
  document.querySelector('#topbar .brand')?.after(chip);

  // once after an update; a fresh install has nothing to announce
  let seen = await getKey(SEEN);
  if (seen == null && (await getKey('settings.v3')) != null) seen = '1.0.0'; // settings from before this was stored
  if (seen == null) setKey(SEEN, version);
  else if (newer(version, seen) && rel.version && base(rel.version) === base(version)) setTimeout(open, 600);
  ctx.whatsNew = { open, hide };
  return ctx.whatsNew;
}

/** The champion's square portrait from the installed game beside the skin name (app.js showChampionIcon). */
let iconSeq = 0;
export async function showChampionIcon(champ) {
  const img = $('skin-icon');
  if (!img) return;
  const seq = ++iconSeq;
  img.hidden = true;
  const key = String(champ || '').toLowerCase().replace(/[^a-z0-9]/g, '');
  if (!key || ctx.state.game !== 'league') return;
  try {
    const buf = await ctx.invoke('champion_icon', { c: key });
    if (seq !== iconSeq) return;
    const dv = new DataView(buf), w = dv.getUint32(0, true), h = dv.getUint32(4, true);
    const c = document.createElement('canvas'); c.width = w; c.height = h;
    c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h), 0, 0);
    img.src = c.toDataURL('image/png');
    img.title = champ;
    img.hidden = false;
  } catch { /* no game install, or no icon: the name alone is fine */ }
}
