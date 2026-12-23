/*
 * Room reflections ahead of time. A lit model (a Deadlock hero) needs the engine's room reflections, which take about a
 * second of CPU to build and froze the window the first time such a model opened. They depend on nothing but the
 * engine, so they are built once in a worker and kept in this page's IndexedDB (about 1 MB), keyed by the engine
 * build, and handed to the engine at start-up. Exactly the bytes the engine would build itself.
 */
const DB = 'huss-cache';
const STORE = 'env';

function db() {
  return new Promise((resolve, reject) => {
    const r = indexedDB.open(DB, 1);
    r.onupgradeneeded = () => r.result.createObjectStore(STORE);
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error);
  });
}

async function get(key) {
  const d = await db();
  return new Promise((resolve) => {
    const r = d.transaction(STORE).objectStore(STORE).get(key);
    r.onsuccess = () => resolve(r.result || null);
    r.onerror = () => resolve(null);
  });
}

async function put(key, value) {
  const d = await db();
  const tx = d.transaction(STORE, 'readwrite');
  const st = tx.objectStore(STORE);
  st.clear(); // only the current engine's copy is kept
  st.put(value, key);
}

/** The engine build: a hash of its WebAssembly. */
async function engineKey() {
  const wasm = await (await fetch(new URL('../pkg/huss_engine_bg.wasm', import.meta.url))).arrayBuffer();
  const h = new Uint8Array(await crypto.subtle.digest('SHA-256', wasm));
  return 'env-' + [...h.slice(0, 16)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

function build() {
  return new Promise((resolve, reject) => {
    const w = new Worker(new URL('./envworker.js', import.meta.url), { type: 'module' });
    w.onmessage = ({ data }) => { w.terminate(); data.error ? reject(new Error(data.error)) : resolve(data.data); };
    w.onerror = (e) => { w.terminate(); reject(new Error(e.message || 'worker failed')); };
    w.postMessage(0);
  });
}

/** Gives `engine` its room reflections (kept, or built in a worker and kept). Never throws. */
export async function prepareEnv(engine) {
  try {
    const key = await engineKey();
    let data = await get(key).catch(() => null);
    if (!(data instanceof Uint8Array)) {
      data = await build();
      put(key, data).catch(() => {});
    }
    engine.setEnvData(data);
  } catch (e) {
    console.warn('room reflections ahead of time:', e);
  }
}
