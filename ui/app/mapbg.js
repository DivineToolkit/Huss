// The thumbnail's map background: one of the scenes, or any spot on the map. The view is the picture's own camera
// (so the character and the map line up); W A S D walks the spot, dragging the view turns the map around it.
// It works on settings.video, the same scene Video uses, and borrows Video's map while it is open.

const DEG = Math.PI / 180;
const DL_MAPS = [['deadlock/new_player_basics', 'Tutorial (Storage street)'], ['deadlock/hero_testing', 'Sandbox']];
const STUDIOS = { select: 'Select', amber: 'Amber', sapphire: 'Sapphire', occult: 'Occult', ember: 'Ember', smoke: 'Smoke' };
const KEEP = ['scene', 'background', 'mood', 'sun', 'turn', 'side', 'face', 'spotX', 'spotZ', 'placedOn'];

/** Resolves with the background picture at W x H ({ width, height, pixels }), or null when it was closed. */
export async function pickMapBackground(ctx, W, H) {
  const sc = ctx.scene, v = ctx.settings.video, e = ctx.engine, ui = ctx.ui, S = ctx.state;
  const { openSheet } = await import('../video.js');
  await sc.ready; // the list of maps
  const game = S.game === 'deadlock' ? 'deadlock' : 'league';
  const before = Object.fromEntries(KEEP.map((k) => [k, v[k]]));
  const scenes = () => sc.SCENES.filter((s) => !s.tile?.hidden && (s.game || 'league') === game);
  // no map yet, or one of the other game: start on the first scene
  const bg = v.background || 'none', dl = bg.startsWith('deadlock/') || bg.startsWith('studio/');
  if (bg === 'none' || dl !== (game === 'deadlock')) { const first = scenes()[0]; if (first) sc.applyScene(first); }
  if ((v.background || 'none') === 'none') { ctx.toast(game === 'league' ? 'League of Legends was not found on this PC, so its maps cannot be shown.' : 'No map could be found.', 'error'); return null; }

  return new Promise((resolve) => {
    let done = false, result = null;
    const finish = (img) => { if (done) return; done = true; result = img; d.close(); };
    const d = openSheet(ctx, 'Map background', {
      cls: 'wide', text: 'Pick a scene, or walk anywhere on the map. The character is left out.',
      onClose: () => {
        stop = true;
        if (!result) Object.assign(v, before);
        sc.borrow(false);
        ctx.changed();
        resolve(result);
      },
    });
    let stop = false;

    /* ----- the view ----- */
    const pw = 640, ph = Math.round(640 * H / W / 2) * 2;
    const view = ui.el('canvas', { width: pw, height: ph });
    const state = ui.el('div', { class: 'state', text: 'Loading the map' });
    const tip = ui.el('div', { class: 'tip', text: 'Drag to look around · W A S D to walk · Shift to run' });
    const box = ui.el('div', { class: 'mapview', tabindex: '0', title: 'Drag to look around. W A S D walks, Shift runs' }, [view, state, tip]);
    box.style.aspectRatio = `${W} / ${H}`;
    const under = ui.el('div', { class: 'group' });
    ui.slider(under, 'Look around', v, 'turn', { min: -180, max: 180, step: 1, unit: '°', onChange: () => { v.scene = ''; moved(); }, title: 'Turns the map around the spot to choose what is behind' });
    ui.slider(under, 'Sun', v, 'sun', { min: -180, max: 180, step: 1, unit: '°', onChange: () => moved(), title: 'Where the sun stands' });
    const left = ui.el('div', { class: 'vcol' }, [box, under]);

    /* ----- the side: scene, map, time of day, minimap ----- */
    const right = ui.el('div', { class: 'vcol' });
    const pick = { scene: v.scene || '' };
    const g1 = ui.group(right, 'Scene');
    const sceneSel = () => { pick.scene = scenes().some((s) => s.id === v.scene && s.map === v.background) ? v.scene : ''; };
    sceneSel();
    ui.select(g1, 'Scene', pick, 'scene', [...scenes().map((s) => [s.id, s.name]), ['', 'Your own spot']], {
      onChange: (id) => { const s = scenes().find((x) => x.id === id); if (s) { sc.applyScene(s); refresh(); moved(); } },
    });
    const maps = game === 'deadlock' ? [...DL_MAPS, ...Object.entries(STUDIOS).map(([k, l]) => ['studio/' + k, 'Studio: ' + l])] : (sc.maps || []).map((m) => [m.id, m.label]);
    if (!maps.some(([id]) => id === v.background)) maps.push([v.background, v.background]);
    ui.select(g1, 'Map', v, 'background', maps, { onChange: () => { v.scene = ''; refresh(); moved(); } });
    const moods = e.constructor?.backgroundTables?.().moods || [];
    ui.select(g1, 'Time of day', v, 'mood', moods.map((m) => [m, m]), { onChange: () => { v.scene = ''; refresh(); moved(); } });
    ui.slider(g1, 'Blur', v, 'bgBlur', { min: 0, max: 2.5, step: 0.01, ...ui.pct, onChange: () => moved(), title: 'How far out of focus the map is. 0 keeps it sharp' });
    const g3 = ui.group(right, 'Where you stand');
    const mini = ui.el('canvas', { class: 'mapmini', width: 512, height: 512, title: 'Click to stand there' });
    g3.append(mini);
    const left2 = ui.el('div', { class: 'vcols mapgrid' }, [left, right]);
    d.body.append(left2);

    const use = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'image-down', text: 'Use this view' });
    const where = ui.el('span', { class: 'vwhere', text: '' });
    d.foot.append(where, ui.el('button', { type: 'button', text: 'Cancel', onclick: () => d.close() }), use);
    function refresh() { sceneSel(); ui.refreshAll(); }

    /* ----- drawing ----- */
    let dirty = true, painting = false, miniFor = '';
    function moved() { dirty = true; paint(); }
    async function paint() {
      if (painting || stop) return;
      painting = true;
      try {
        while (dirty && !stop) {
          dirty = false;
          if (!sc.loaded || sc.loaded !== v.background) { state.hidden = false; state.textContent = 'Loading the map'; }
          await sc.borrow(true);
          if (stop) break;
          if (sc.loaded !== v.background) { state.hidden = false; state.textContent = 'That map could not be loaded'; break; }
          const pic = await e.renderBackground(pw, ph, 2);
          if (stop) break;
          view.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height), 0, 0);
          state.hidden = true;
          await drawMini();
        }
      } catch (err) { console.error(err); state.hidden = false; state.textContent = String(err?.message || err); }
      finally { painting = false; }
      where.textContent = sc.currentScene?.()?.name || 'Your own spot';
    }
    let miniPic = null;
    async function drawMini() {
      const id = v.background;
      g3.hidden = !sc.isMap(id);
      if (g3.hidden) return;
      if (miniFor !== id) { miniPic = await e.renderMinimap(512).catch(() => null); miniFor = id; }
      const g = mini.getContext('2d');
      g.setTransform(1, 0, 0, 1, 0, 0);
      g.clearRect(0, 0, 512, 512);
      if (miniPic) g.putImageData(new ImageData(new Uint8ClampedArray(miniPic.pixels.buffer, miniPic.pixels.byteOffset, miniPic.pixels.byteLength), 512, 512), 0, 0);
      const p = e.minimapFromSpot(v.spotX, v.spotZ);
      if (!p) return;
      // where the camera looks, as a short line from the spot
      const [fx, fz] = forward(), c = Math.cos(v.turn * DEG), s = Math.sin(v.turn * DEG);
      const q = e.minimapFromSpot(v.spotX + (fx * c - fz * s) * 600, v.spotZ + (fx * s + fz * c) * 600);
      const x = p[0] * 512, y = p[1] * 512;
      g.lineCap = 'round';
      if (q) {
        const a = Math.atan2(q[1] * 512 - y, q[0] * 512 - x);
        g.beginPath(); g.moveTo(x, y); g.arc(x, y, 70, a - 0.45, a + 0.45); g.closePath();
        g.fillStyle = 'rgb(255 255 255 / .28)'; g.fill();
        g.lineWidth = 2; g.strokeStyle = 'rgb(255 255 255 / .9)'; g.stroke();
      }
      g.beginPath(); g.arc(x, y, 9, 0, 2 * Math.PI);
      g.lineWidth = 4; g.strokeStyle = 'rgb(6 6 7 / .8)'; g.stroke();
      g.fillStyle = '#fff'; g.fill();
    }
    /** The camera's look along the ground, in the scene (unit x, z). */
    function forward() {
      const cam = e.camera();
      const x = cam.target[0] - cam.eye[0], z = cam.target[2] - cam.eye[2], n = Math.hypot(x, z) || 1;
      return [x / n, z / n];
    }
    function stand(x, z) {
      if (e.groundAt(x, z) == null) return false;
      Object.assign(v, { spotX: x, spotZ: z, placedOn: v.background, scene: '' });
      return true;
    }
    mini.addEventListener('click', (ev) => {
      const r = mini.getBoundingClientRect();
      const spot = e.spotFromMinimap((ev.clientX - r.left) / r.width, (ev.clientY - r.top) / r.height);
      if (!spot || !stand(spot[0], spot[1])) { ctx.toast('There is no ground there.'); return; }
      refresh(); moved();
    });

    /* ----- walking and looking ----- */
    const keys = new Set();
    let last = 0, walking = false;
    function walk(t) {
      if (stop || !keys.size) { walking = false; return; }
      const dt = Math.min(0.1, (t - (last || t)) / 1000); last = t;
      const [fx, fz] = forward(), rx = -fz, rz = fx;
      const ahead = (keys.has('w') ? 1 : 0) - (keys.has('s') ? 1 : 0), side = (keys.has('d') ? 1 : 0) - (keys.has('a') ? 1 : 0);
      const speed = (keys.has('shift') ? 2400 : 800) * dt;
      const dx = (fx * ahead + rx * side) * speed, dz = (fz * ahead + rz * side) * speed;
      const c = Math.cos(v.turn * DEG), s = Math.sin(v.turn * DEG);
      if ((ahead || side) && stand(v.spotX + dx * c - dz * s, v.spotZ + dx * s + dz * c)) { if (pick.scene) refresh(); moved(); }
      requestAnimationFrame(walk);
    }
    box.addEventListener('keydown', (ev) => {
      const k = ev.key.toLowerCase();
      if (k === 'shift') { keys.add('shift'); return; }
      if (!'wasd'.includes(k) || k.length !== 1) return;
      ev.preventDefault();
      keys.add(k);
      if (!walking) { walking = true; last = 0; requestAnimationFrame(walk); }
    });
    box.addEventListener('keyup', (ev) => keys.delete(ev.key.toLowerCase()));
    box.addEventListener('blur', () => keys.clear());
    box.addEventListener('pointerdown', (ev) => {
      box.focus({ preventScroll: true });
      box.setPointerCapture(ev.pointerId);
      box.classList.add('drag');
      let x0 = ev.clientX;
      const onMove = (m) => {
        const dx = m.clientX - x0; x0 = m.clientX;
        if (!dx) return;
        v.turn = ((v.turn + dx * 0.3 + 540) % 360) - 180;
        v.scene = '';
        ui.refreshAll(); moved();
      };
      const onUp = () => { box.classList.remove('drag'); box.removeEventListener('pointermove', onMove); refresh(); };
      box.addEventListener('pointermove', onMove);
      box.addEventListener('pointerup', onUp, { once: true });
      box.addEventListener('pointercancel', onUp, { once: true });
    });

    use.addEventListener('click', async () => {
      use.disabled = true; use.textContent = 'Rendering';
      try {
        await sc.borrow(true);
        finish(await e.renderBackground(W, H, 16));
      } catch (err) {
        ctx.toast(String(err?.message || err), 'error');
        use.disabled = false; use.textContent = 'Use this view';
      }
    });

    refresh();
    d.show();
    box.focus({ preventScroll: true });
    paint();
  });
}
