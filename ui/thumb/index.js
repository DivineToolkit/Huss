// The app's mount point for the thumbnail editor (ui/app/panels.js loads this in Thumbnail mode):
//   openThumbnailEditor(host, ctx, { left, right, bar }) -> { leave(), exportPng(), saveToFootages(), undo(dir), redo(), canUndo(dir), rerender(), editor }
// host: where the 3D view was; left / right: the app's Layers panes. ctx: ui/app/core.js.
// The styles are picked from cards at the top of the Layers pane (STYLES below: add a style there). Template
// (editor.js, the PSD template drawn in Rust, usable on its own, see test.html) and Showcase (showcase.js, drawn
// here, for any game). Each card shows the style as you last left it (kept as a small picture), else a sketch.
import { openThumbnailEditor as open } from './editor.js';
import { openShowcase } from './showcase.js';
import { skinTitle } from '../app/core.js';
import * as ui from '../app/ui.js';

/* ---------- the styles ---------- */
// sketch(g, w, h): what the card shows before the style was ever opened
const STYLES = [
  { id: 'template', label: 'Template', title: 'Template\nYour thumbnail template, with its own layers, text and colours', sketch: sketchTemplate },
  { id: 'showcase', label: 'Showcase', title: 'Showcase\nA close-up and a second shot of the character on a warm gradient, with a glowing script title. Works for any game', sketch: sketchShowcase },
];
const PV_W = 256, PV_H = 144;

function sketchTemplate(g, w, h) {
  g.fillStyle = '#17171a'; g.fillRect(0, 0, w, h);
  const gr = g.createRadialGradient(w * 0.7, h * 0.55, 0, w * 0.7, h * 0.55, w * 0.5);
  gr.addColorStop(0, '#3a3a40'); gr.addColorStop(1, 'rgba(58,58,64,0)');
  g.fillStyle = gr; g.fillRect(0, 0, w, h);
  g.fillStyle = '#4a4a52';
  g.beginPath(); g.ellipse(w * 0.7, h * 0.42, w * 0.07, w * 0.07, 0, 0, Math.PI * 2); g.fill();
  g.beginPath(); g.ellipse(w * 0.7, h * 0.95, w * 0.16, h * 0.32, 0, 0, Math.PI * 2); g.fill();
  g.fillStyle = '#fcfcfc'; g.fillRect(w * 0.08, h * 0.3, w * 0.36, h * 0.12);
  g.fillStyle = '#9f9fa9'; g.fillRect(w * 0.08, h * 0.5, w * 0.24, h * 0.07);
  g.fillStyle = '#71717a'; g.fillRect(w * 0.08, h * 0.63, w * 0.16, h * 0.06);
}
function sketchShowcase(g, w, h) {
  // warm at the top, black at the bottom
  const bg = g.createLinearGradient(0, 0, 0, h);
  bg.addColorStop(0, '#5a4a31'); bg.addColorStop(0.62, '#0a0806'); bg.addColorStop(1, '#010101');
  g.fillStyle = bg; g.fillRect(0, 0, w, h);
  // the second shot on the right, fading into the dark, then the close-up on the left
  g.fillStyle = '#4a443d';
  g.beginPath(); g.ellipse(w * 0.69, h * 0.3, w * 0.075, w * 0.075, 0, 0, Math.PI * 2); g.fill();
  g.beginPath(); g.ellipse(w * 0.69, h * 0.86, w * 0.2, h * 0.38, 0, 0, Math.PI * 2); g.fill();
  const fade = g.createLinearGradient(0, h * 0.49, 0, h);
  fade.addColorStop(0, 'rgba(1,1,1,0)'); fade.addColorStop(1, 'rgba(1,1,1,1)');
  g.fillStyle = fade; g.fillRect(w * 0.4, 0, w * 0.6, h);
  g.fillStyle = '#6b655d';
  g.beginPath(); g.ellipse(w * 0.22, h * 0.36, w * 0.13, w * 0.13, 0, 0, Math.PI * 2); g.fill();
  g.beginPath(); g.ellipse(w * 0.24, h * 1.12, w * 0.28, h * 0.5, 0, 0, Math.PI * 2); g.fill();
  // soft light streaks
  g.save(); g.globalCompositeOperation = 'lighter'; g.translate(w * 0.4, h * 0.32); g.rotate(0.4); g.scale(1, 0.16);
  const st = g.createRadialGradient(0, 0, 0, 0, 0, w * 0.32);
  st.addColorStop(0, 'rgba(255,255,255,.1)'); st.addColorStop(1, 'rgba(255,255,255,0)');
  g.fillStyle = st; g.fillRect(-w, -w, 2 * w, 2 * w); g.restore();
  // the script title, gold to white, with a warm glow, and the line under it
  g.save();
  g.font = `italic ${Math.round(h * 0.25)}px "Segoe Script", "Brush Script MT", cursive`;
  g.textAlign = 'right'; g.textBaseline = 'alphabetic';
  const tg = g.createLinearGradient(0, h * 0.6, 0, h * 0.82);
  tg.addColorStop(0, '#e6b567'); tg.addColorStop(1, '#f3f9ff');
  g.shadowColor = 'rgba(172,85,15,.8)'; g.shadowBlur = h * 0.08;
  g.fillStyle = tg; g.fillText('Title', w * 0.93, h * 0.8);
  g.restore();
  g.fillStyle = '#e9eeff'; g.fillRect(w * 0.73, h * 0.84, w * 0.2, h * 0.05);
}

/* ---------- the cards ---------- */
const snaps = new Map(); // game.style -> data URL, for the session (also kept in the settings)

export async function openThumbnailEditor(host, ctx, panes = {}) {
  const S = ctx.state;
  // what Send to After Effects was given for this skin (its names and accent), as 1.2.7's restore() used
  let ae = null;
  try { ae = S.root ? await ctx.invoke('settings_get', { key: 'ae.' + S.root }) : null; } catch { /* none */ }
  const champion = ae?.hero || ae?.champion || String(S.modelLabel || '').split(/[\s(]/)[0] || '';
  // the skin's own words: its title without the champion's name ("Gojo Ezreal" -> "Gojo")
  const own = new Set(champion.toLowerCase().split(/\s+/));
  const skin = ae?.skin || skinTitle(S.root).split(' ').filter((w) => !own.has(w.toLowerCase())).join(' ') || skinTitle(S.root);
  let samples;
  try { samples = Number(ctx.settings?.export?.samples) || undefined; } catch { samples = undefined; }

  const game = S.game === 'deadlock' ? 'deadlock' : 'league';
  const sk = (id) => game + '.' + id;
  let style = 'template';
  try { style = (await ctx.invoke('settings_get', { key: 'thumb.style' })) || 'template'; } catch { /* default */ }
  if (!STYLES.some((s) => s.id === style)) style = 'template';
  if (ctx.showcasePending) style = 'showcase';
  for (const s of STYLES) {
    if (snaps.has(sk(s.id))) continue;
    try { const u = await ctx.invoke('settings_get', { key: 'thumb.snap.' + game + '.' + s.id }); if (typeof u === 'string' && u.startsWith('data:image/')) snaps.set(sk(s.id), u); } catch { /* none yet */ }
  }

  // the style cards, over the Layers title
  const cards = new Map();
  const head = panes.left?.querySelector(':scope > h2');
  const pick = ui.el('div', { class: 'ts-cards', role: 'radiogroup', 'aria-label': 'Style' });
  const styleHead = ui.el('h2', { class: 'ts-head' }, [ui.el('span', { text: 'Style' })]);
  for (const st of STYLES) {
    const img = ui.el('img', { alt: '', draggable: 'false' });
    const card = ui.el('button', { type: 'button', class: 'ts-card', role: 'radio', title: st.title, 'aria-label': st.label },
      [ui.el('span', { class: 'ts-pv' }, [img]), ui.el('span', { class: 'ts-name', text: st.label })]);
    card.addEventListener('click', () => { if (st.id !== style) { ctx.invoke('settings_set', { key: 'thumb.style', value: st.id }).catch(() => {}); start(st.id); } });
    cards.set(st.id, { card, img, st });
  }
  pick.append(...[...cards.values()].map((c) => c.card));
  if (head) head.before(styleHead, pick); else panes.left?.prepend(styleHead, pick);
  function paintCards() {
    for (const [id, { card, img, st }] of cards) {
      card.classList.toggle('on', id === style);
      card.setAttribute('aria-checked', String(id === style));
      let src = snaps.get(sk(id));
      if (!src) {
        const c = ui.el('canvas', { width: PV_W, height: PV_H });
        st.sketch(c.getContext('2d'), PV_W, PV_H);
        src = c.toDataURL();
        card.classList.add('sketch');
      } else card.classList.remove('sketch');
      if (img.getAttribute('src') !== src) img.src = src;
    }
  }
  /** The style as it looks now, into its card (and kept for next time). */
  function snap(which, ed) {
    const c = ed?.snapshot?.(PV_W, PV_H);
    if (!c) return;
    const url = c.toDataURL('image/jpeg', 0.82);
    snaps.set(sk(which), url);
    ctx.invoke('settings_set', { key: 'thumb.snap.' + game + '.' + which, value: url }).catch(() => {});
    paintCards();
  }

  let cur = null, closed = false, snapTimer = 0;
  const onDrawn = (which) => () => { clearTimeout(snapTimer); snapTimer = setTimeout(() => { if (cur && style === which) snap(which, cur); }, 1200); };
  async function start(which) {
    if (cur) { clearTimeout(snapTimer); snap(style, cur); cur.close(); }
    style = which;
    paintCards();
    if (which === 'showcase') cur = await openShowcase(host, ctx, panes, { champion, skin, onDrawn: onDrawn(which) });
    else {
      const ed = await open(host, {
        engine: ctx.engine, invoke: ctx.invoke, game: S.game, root: S.root || '', champion, skin,
        championKey: ae?.champId || undefined, accent: ae?.accent || null, samples, ctx,
        toast: (text, kind, action) => ctx.toast(text, kind, action),
        pickMap: ctx.scene ? (w, h) => import('../app/mapbg.js').then((m) => m.pickMapBackground(ctx, w, h)) : null, panes, onHistory: () => ctx.syncUndo?.(),
        onDrawn: onDrawn(which),
      });
      cur = Object.assign(ed, { savePngAs: ed.exportPng });
    }
    if (closed) cur.close();
    ctx.syncUndo?.();
    return cur;
  }
  paintCards();
  await start(style);

  return {
    get editor() { return cur; },
    get ready() { return cur?.ready; },
    leave: () => { closed = true; clearTimeout(snapTimer); if (cur) snap(style, cur); cur?.close(); pick.remove(); styleHead.remove(); },
    // the app's Export button / Ctrl E: into the skin's Footages folder (a save dialog without the template), as 1.2.7
    exportPng: () => cur?.saveToFootages(),
    saveToFootages: () => cur?.saveToFootages(),
    savePngAs: () => cur?.exportPng(),
    undo: (dir = -1) => cur?.undo(dir),
    redo: () => cur?.redo(),
    canUndo: (dir = -1) => cur?.canUndo(dir),
    rerender: () => cur?.rerender(),
  };
}
