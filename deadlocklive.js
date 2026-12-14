// Deadlock live: talks to a running Deadlock (Hero Sandbox) through its local console port, to hide the HUD and set
// the camera while you record the game yourself. Ported from Deadlock Shot Studio 1.4.7 (Core.cs, StartupCheck.cs, UI.cs):
// the same console variables, the same echo-marker request, and every change read back to confirm it.
// The game must run with: -dev -insecure -console -condebug -netconport 29090
const net = require('net');
const fs = require('fs');
const path = require('path');
const { execFile } = require('child_process');

const PORT = 29090;
const LAUNCH = `-dev -insecure -console -condebug -netconport ${PORT}`;

const HUD_KEYS = ['r_drawpanorama', 'citadel_hud_visible', 'citadel_hud_hide_own_health', 'citadel_unit_status_enabled', 'citadel_hero_testing_enabled', 'citadel_hide_replay_hud'];
const CAMERA_KEYS = ['cl_lock_camera', 'citadel_camera_inspect_mode', 'citadel_camera_overrides_enabled',
  'citadel_camera_override_x_offset', 'citadel_camera_override_y_offset', 'citadel_camera_override_z_offset',
  'citadel_camera_override_pivot_x_offset', 'citadel_camera_override_pivot_y_offset', 'citadel_camera_override_pivot_z_offset', 'citadel_camera_override_fov',
  'citadel_camera_override_ads_x_offset', 'citadel_camera_override_ads_y_offset', 'citadel_camera_override_ads_z_offset', 'citadel_camera_override_ads_fov'];

/** The HUD all on (visible) or all off: interface, own health, floating health bars, Testing Tools, the corner logo. */
function hud(visible) {
  return {
    r_drawpanorama: visible ? 1 : 0, citadel_hud_visible: visible ? 1 : 0, citadel_hud_hide_own_health: visible ? 0 : 1,
    citadel_unit_status_enabled: visible ? 1 : 0, citadel_hero_testing_enabled: visible ? 1 : 0, citadel_hide_replay_hud: visible ? 0 : 1,
  };
}
/** The third-person camera: distance behind, side offset, pivot height, field of view. inspect: free orbit with the mouse. */
function camera(c, inspect) {
  return {
    cl_lock_camera: 0, citadel_camera_inspect_mode: inspect ? 1 : 0, citadel_camera_overrides_enabled: 1,
    citadel_camera_override_x_offset: -c.distance, citadel_camera_override_y_offset: c.shoulder, citadel_camera_override_z_offset: 0,
    citadel_camera_override_pivot_x_offset: 0, citadel_camera_override_pivot_y_offset: 0, citadel_camera_override_pivot_z_offset: c.height,
    citadel_camera_override_fov: c.fov,
  };
}
const aim = (c) => ({ citadel_camera_override_ads_x_offset: -c.aimDistance, citadel_camera_override_ads_y_offset: -34, citadel_camera_override_ads_z_offset: 0, citadel_camera_override_ads_fov: c.aimFov });
const RESET_CAMERA = { cl_lock_camera: 0, citadel_camera_inspect_mode: 0, citadel_camera_overrides_enabled: 0 };

// Shot Studio's two presets. "Far" is "Gameplay · farther back", the one you use when recording yourself.
const PRESETS = {
  far: { distance: 170, fov: 90, shoulder: -34, height: 86, inspect: false },
  showcase: { distance: 230, fov: 60, shoulder: 0, height: 45, inspect: true },
};
const DEFAULTS = { ...PRESETS.far, aimDistance: 170, aimFov: 75 };

const num = (n) => String(Math.round(n * 1e6) / 1e6);
// The game's network console cuts every line off at 255 characters and silently drops what is past it: the camera's
// ten settings (355 characters) lost the pivot height and the field of view, and reading them back failed on
// citadel_camera_override_pivot_y_offset. Commands are sent in lines that stay well under it.
const MAX_LINE = 200;
function lines(commands) {
  const out = [];
  for (const c of commands) {
    const last = out.length - 1;
    if (last >= 0 && out[last].length + 2 + c.length <= MAX_LINE) out[last] += '; ' + c;
    else out.push(c);
  }
  return out;
}
const build = (values) => lines(Object.entries(values).map(([k, v]) => `${k} ${num(v)}`));
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** The value of a console variable in the game's reply (as Core.cs TryValue), or null. */
function valueIn(output, name) {
  const re = new RegExp(`(?:^|\\n)\\s*(?:\\[[^\\]\\r\\n]+\\]\\s*)?"?${esc(name)}"?\\s*(?:=|:)\\s*"?(true|false|[-+]?(?:\\d+(?:\\.\\d*)?|\\.\\d+)(?:[eE][-+]?\\d+)?)`, 'i');
  const m = re.exec(output);
  if (!m) return null;
  if (/^true$/i.test(m[1])) return 1;
  if (/^false$/i.test(m[1])) return 0;
  const v = Number(m[1]);
  return Number.isFinite(v) ? v : null;
}
const isMarker = (line, marker) => new RegExp(`^(?:\\[[^\\]\\r\\n]+\\]\\s*)?"?${esc(marker)}"?$`).test(line.trim());
const REJECTED = /Unknown command:|Can't use cheat|Cannot change replicated|cheats are not enabled|requires sv_cheats|not allowed to run|Version Mismatch/i;

class Console {
  // onChange: told when the connection drops on its own (the game closed), so the panel stops saying Connected
  constructor(log, onChange) { this.sock = null; this.pending = ''; this.queue = Promise.resolve(); this.log = log; this.onChange = onChange; this.waiters = []; }
  get connected() { return !!this.sock && !this.sock.destroyed; }
  connect(port = PORT) {
    this.close();
    return new Promise((resolve, reject) => {
      const s = net.createConnection({ host: '127.0.0.1', port });
      const fail = (err) => { s.destroy(); reject(new Error(`No console connection at 127.0.0.1:${port}. Start Deadlock with the launch options (${LAUNCH}), then try again. (${err.message})`)); };
      const t = setTimeout(() => fail(new Error('timed out')), 2000);
      s.once('error', (e) => { clearTimeout(t); fail(e); });
      s.once('connect', () => {
        clearTimeout(t);
        s.removeAllListeners('error');
        s.setNoDelay(true);
        s.on('data', (b) => { this.pending += b.toString('utf8'); if (this.pending.length > 131072) this.pending = this.pending.slice(-65536); for (const w of this.waiters) w(); });
        s.on('error', () => { if (this.sock === s) { this.close(); this.onChange?.(); } });
        s.on('close', () => { const was = this.sock === s; if (was) this.sock = null; for (const w of this.waiters) w(); if (was) this.onChange?.(); });
        this.sock = s; this.pending = '';
        resolve();
      });
    });
  }
  close() { if (this.sock) { try { this.sock.destroy(); } catch { /* already gone */ } } this.sock = null; this.pending = ''; }

  /** Runs one console line and returns what the game printed for it (between two echo markers). */
  execute(command) {
    const run = () => new Promise((resolve, reject) => {
      if (!this.connected) return reject(new Error('Not connected to Deadlock.'));
      if (/[\r\n\0]/.test(command)) return reject(new Error('A console request must be one line.'));
      const token = Math.random().toString(16).slice(2) + Date.now().toString(16), begin = 'SS_BEGIN_' + token, end = 'SS_END_' + token;
      const out = []; let inside = false;
      const done = (fn) => { clearTimeout(timer); this.waiters = this.waiters.filter((w) => w !== check); fn(); };
      const check = () => {
        let nl;
        while ((nl = this.pending.indexOf('\n')) >= 0) {
          const line = this.pending.slice(0, nl).replace(/\r$/, ''); this.pending = this.pending.slice(nl + 1);
          if (isMarker(line, begin)) { inside = true; continue; }
          if (isMarker(line, end)) {
            if (!inside) continue;
            const result = out.join('\n');
            this.log?.(`> ${command}\n${result.trim()}`);
            if (REJECTED.test(result)) return done(() => reject(new Error('Deadlock refused a command:\n' + result.trim())));
            return done(() => resolve(result));
          }
          if (inside && out.length < 2000) out.push(line);
        }
        if (!this.connected) done(() => reject(new Error('The game closed the connection.')));
      };
      const timer = setTimeout(() => { this.close(); done(() => reject(new Error('The game did not answer. Connect again.'))); }, 3500);
      this.waiters.push(check);
      this.sock.write(`echo ${begin}\n${command}\necho ${end}\n`);
      check();
    });
    const p = this.queue.then(run, run);
    this.queue = p.catch(() => {});
    return p;
  }
  async read(key) {
    const out = await this.execute(key), v = valueIn(out, key);
    if (v == null) throw new Error(`Could not read ${key}.`);
    return v;
  }
  async readMany(keys) {
    const r = {};
    for (const k of keys) { try { r[k] = await this.read(k); } catch { /* not in this build of the game */ } }
    return r;
  }
  /** Sets the values, then reads them back: a value the game did not take is an error. */
  async apply(values) {
    const keys = Object.keys(values);
    if (!keys.length) return;
    for (const line of build(values)) await this.execute(line);
    let reply = '';
    for (const line of lines(keys)) reply += (await this.execute(line)) + '\n';
    for (const k of keys) {
      const v = valueIn(reply, k);
      if (v == null || Math.abs(v - values[k]) > 0.005) throw new Error(`The game did not confirm ${k} = ${num(values[k])}. You need to be in a Hero Sandbox session.`);
    }
  }
  cheats() { return this.apply({ sv_cheats: 1 }); }
}

/** The running game's command line, or null when Deadlock is not running (Windows only). */
function gameCommandLine() {
  return new Promise((resolve) => {
    if (process.platform !== 'win32') return resolve(undefined);
    execFile('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      "Get-CimInstance Win32_Process -Filter \"Name='deadlock.exe'\" | Select-Object -First 1 ProcessId, CommandLine | ConvertTo-Json -Compress"],
    { windowsHide: true, timeout: 8000 }, (err, stdout) => {
      if (err || !stdout.trim()) return resolve(null);
      try { const j = JSON.parse(stdout); resolve({ pid: j.ProcessId, args: j.CommandLine || '' }); } catch { resolve(null); }
    });
  });
}
/** The filming options the running game was started without. */
function missingOptions(args) {
  const missing = [];
  for (const o of ['-dev', '-insecure']) if (!new RegExp(`(?:^|\\s)${esc(o)}(?:\\s|$)`, 'i').test(args)) missing.push(o);
  const m = /(?:^|\s)-netconport\s+"?(\d+)/i.exec(args);
  if (!m || Number(m[1]) !== PORT) missing.push(`-netconport ${PORT}`);
  return missing;
}

/**
 * The live controller the window talks to. store: a JSON file for the camera numbers and the values read on connect
 * (so "Restore" works across restarts while the same game is running).
 */
function createLive({ store, onState }) {
  const logLines = [];
  const log = (s) => { logLines.push(new Date().toISOString().slice(11, 19) + ' ' + s); if (logLines.length > 200) logLines.splice(0, logLines.length - 200); };
  const con = new Console(log, () => { log('the game closed the connection'); emit(); });
  let saved = {};
  try { saved = JSON.parse(fs.readFileSync(store, 'utf8')); } catch { /* first run */ }
  const cam = { ...DEFAULTS, ...(saved.camera || {}) };
  let original = saved.original || null; // { pid, values }
  let pid = null, busy = false;
  // what the game shows now: hud, bars, testing (true/false), view ('game' | 'far' | 'showcase' | 'custom'),
  // mouse (0 gameplay, 1 orbit, 2 hold); null until read
  const game = { hud: null, bars: null, testing: null, view: null, mouse: null };
  const viewOf = (overrides) => {
    if (!overrides) return 'game';
    for (const [k, p] of Object.entries(PRESETS)) if (p.distance === cam.distance && p.fov === cam.fov && p.shoulder === cam.shoulder && p.height === cam.height) return k;
    return 'custom';
  };
  const save = () => { try { fs.mkdirSync(path.dirname(store), { recursive: true }); fs.writeFileSync(store, JSON.stringify({ camera: cam, original }, null, 2)); } catch { /* not fatal */ } };
  const state = () => ({ connected: con.connected, busy, camera: { ...cam }, game: { ...game }, canRestore: !!(original && original.pid === pid && con.connected), launch: LAUNCH, port: PORT });
  const emit = () => onState?.(state());

  async function run(fn, ok) {
    if (busy) return { ok: false, message: 'Still working on the last action.' };
    if (!con.connected) return { ok: false, message: 'Connect to Deadlock first.', needsConnect: true };
    busy = true; emit();
    try { await fn(); return { ok: true, message: ok }; } catch (e) { log('error: ' + e.message); return { ok: false, message: e.message }; } finally { busy = false; emit(); }
  }

  const actions = {
    state: async () => ({ ok: true, ...state() }),
    log: async () => ({ ok: true, log: logLines.join('\n') }),
    async connect() {
      if (busy) return { ok: false, message: 'Still working on the last action.' };
      busy = true; emit();
      try {
        // (automated checks talk to a stand-in console, with no game process to look at)
        const proc = process.env.SKINSHOT_TEST === '1' && process.env.SKINSHOT_LIVE_NOCHECK ? { pid: 1, args: '' } : await gameCommandLine();
        if (proc === null) return { ok: false, message: 'Deadlock is not running. Start it with the launch options, enter Hero Sandbox, then connect.' };
        if (proc && proc.args) {
          const missing = missingOptions(proc.args);
          if (missing.length) return { ok: false, missing, message: `The game was started without ${missing.join(' ')}. Set the launch options in Steam and restart Deadlock.` };
        }
        await con.connect(PORT);
        const now = await con.readMany(['citadel_hud_visible', 'citadel_unit_status_enabled', 'citadel_hero_testing_enabled', 'citadel_camera_inspect_mode', 'citadel_camera_overrides_enabled']);
        if (now.citadel_hud_visible == null) throw new Error('The game answered, but not as Deadlock. Check the port.');
        Object.assign(game, { hud: !!now.citadel_hud_visible, bars: now.citadel_unit_status_enabled !== 0, testing: now.citadel_hero_testing_enabled !== 0,
          mouse: now.citadel_camera_inspect_mode ?? 0, view: viewOf(!!now.citadel_camera_overrides_enabled) });
        pid = proc?.pid ?? null;
        if (!original || original.pid !== pid) {
          original = { pid, values: await con.readMany([...CAMERA_KEYS, ...HUD_KEYS, 'sv_cheats']) };
          save();
        }
        return { ok: true, message: 'Connected. Your current camera and HUD are saved, so Restore can bring them back.' };
      } catch (e) { con.close(); log('error: ' + e.message); return { ok: false, message: e.message }; } finally { busy = false; emit(); }
    },
    disconnect: async () => { con.close(); emit(); return { ok: true, message: 'Disconnected. The game keeps its current settings.' }; },
    hideHud: () => run(async () => { await con.cheats(); await con.apply(hud(false)); Object.assign(game, { hud: false, bars: false, testing: false }); }, 'HUD hidden. Ctrl+Alt+H brings it back.'),
    showHud: () => run(async () => { await con.cheats(); await con.apply(hud(true)); Object.assign(game, { hud: true, bars: true, testing: true }); }, 'Everything on screen is back.'),
    hideBars: () => run(async () => { await con.cheats(); await con.apply({ citadel_unit_status_enabled: 0, citadel_hud_hide_own_health: 1 }); game.bars = false; }, 'Health bars hidden.'),
    showBars: () => run(async () => { await con.apply({ citadel_unit_status_enabled: 1, citadel_hud_hide_own_health: 0 }); game.bars = true; }, 'Health bars shown.'),
    showTesting: () => run(async () => { await con.apply({ r_drawpanorama: 1, citadel_hero_testing_enabled: 1 }); game.testing = true; }, 'Testing Tools shown.'),
    hideTesting: () => run(async () => { await con.cheats(); await con.apply({ r_drawpanorama: 0, citadel_hero_testing_enabled: 0 }); game.testing = false; }, 'Testing Tools hidden.'),
    removeBots: () => run(async () => { await con.cheats(); await con.execute('bot_kick_all'); }, 'Practice dummies removed. Spawn them again from Testing Tools.'),
    async preset(name) {
      const p = PRESETS[name];
      if (!p) return { ok: false, message: 'Unknown preset.' };
      Object.assign(cam, { distance: p.distance, fov: p.fov, shoulder: p.shoulder, height: p.height }); save(); emit();
      return run(async () => { await con.cheats(); await con.apply(camera(cam, p.inspect)); Object.assign(game, { view: name, mouse: p.inspect ? 1 : 0 }); },
        p.inspect ? 'Showcase camera: move the mouse to orbit around your hero.' : 'Far camera on.');
    },
    async applyCamera(values, inspect) {
      for (const k of ['distance', 'fov', 'shoulder', 'height', 'aimDistance', 'aimFov']) if (Number.isFinite(values?.[k])) cam[k] = values[k];
      save(); emit();
      return run(async () => { await con.cheats(); await con.apply(camera(cam, !!inspect)); Object.assign(game, { view: viewOf(true), mouse: inspect ? 1 : 0 }); }, 'Camera set.');
    },
    async applyAim(values) {
      for (const k of ['aimDistance', 'aimFov']) if (Number.isFinite(values?.[k])) cam[k] = values[k];
      save(); emit();
      return run(() => con.apply(aim(cam)), 'Aiming camera set. It applies while the camera override is on.');
    },
    mode: (m) => run(async () => { await con.cheats(); await con.apply({ cl_lock_camera: 0, citadel_camera_inspect_mode: m }); game.mouse = m; },
      m === 1 ? 'Orbit: move the mouse to frame your hero.' : m === 2 ? 'Camera angle held.' : 'Gameplay camera.'),
    resetCamera: () => run(async () => { await con.apply(RESET_CAMERA); Object.assign(game, { view: 'game', mouse: 0 }); }, "The game's normal camera is back."),
    restore: () => run(async () => {
      if (!original || original.pid !== pid) throw new Error('Nothing saved from this game session.');
      const copy = { ...original.values }, cheats = copy.sv_cheats; delete copy.sv_cheats;
      await con.cheats(); await con.apply(copy);
      if (cheats != null) await con.apply({ sv_cheats: cheats });
      const v = original.values;
      Object.assign(game, { hud: v.citadel_hud_visible !== 0, bars: v.citadel_unit_status_enabled !== 0, testing: v.citadel_hero_testing_enabled !== 0,
        mouse: v.citadel_camera_inspect_mode ?? 0, view: viewOf(!!v.citadel_camera_overrides_enabled) });
    }, 'Camera and HUD are back to how they were when you connected.'),
  };
  return { call: (name, ...args) => (actions[name] ? actions[name](...args) : Promise.resolve({ ok: false, message: 'Unknown action.' })), state, close: () => con.close(), get connected() { return con.connected; } };
}

module.exports = { createLive, LAUNCH, PORT, valueIn, missingOptions, hud, camera, PRESETS, _Console: Console };
