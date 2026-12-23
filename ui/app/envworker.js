// Builds the room reflections lit models use (engine envData, about a second of CPU) away from the page's thread.
import init, { envData } from '../pkg/huss_engine.js';

self.onmessage = async () => {
  try {
    await init();
    const data = envData();
    self.postMessage({ data }, [data.buffer]);
  } catch (e) {
    self.postMessage({ error: String(e?.message || e) });
  }
};
