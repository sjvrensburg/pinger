// Starts PINGER in a browser (Q329, docs/web.md): picks the build this browser can run, fetches the
// program and the files the game reads while it starts, waits for a click (a browser gives sound only
// after one), and runs the game.
//
//   ?build=webgpu|webgl2   use that build
//   ?touch=1|0             start with the touch controls, or without (they also come with the first touch)
//   ?full=1                the whole game, not only the first dive
//   ?a=--sector&a=test     launch options, one `a` for each argument

const version = new URL(import.meta.url).searchParams.get('v') ?? '';
const query = new URLSearchParams(location.search);
const $ = id => document.getElementById(id);
const versioned = path => `${path}?v=${version}`;

let over = false;
/** Cover the game with what went wrong. Only the first problem counts. */
function stop(text, error) {
  if (over) return;
  over = true;
  $('cover').hidden = false;
  $('bar').hidden = $('start').hidden = $('hint').hidden = true;
  $('say').textContent = text;
  if (error) {
    $('detail').hidden = false;
    $('detail').textContent = String(error.message ?? error);
  }
}

/** winit leaves its start function with this exception; it is not an error. */
const isControlFlow = e => String(e?.message ?? e).includes('Using exceptions for control flow');
const crashed = e => {
  if (!isControlFlow(e)) stop('The game stopped. Reload the page: finished dives are saved.', e);
};
addEventListener('error', e => { if (e.error) crashed(e.error); });
addEventListener('contextmenu', e => { if (e.target === $('game')) e.preventDefault(); }); // a long touch
addEventListener('unhandledrejection', e => crashed(e.reason));

/** WebGPU simulates the water on the graphics card; WebGL 2 runs nearly everywhere, on the processor. */
async function pickBuild() {
  const asked = query.get('build');
  if (asked === 'webgpu' || asked === 'webgl2') return asked;
  try {
    const adapter = await navigator.gpu?.requestAdapter();
    // A software adapter would be slower than the processor's own simulation.
    if (adapter && !(adapter.info?.isFallbackAdapter ?? adapter.isFallbackAdapter)) return 'webgpu';
  } catch { /* no WebGPU here */ }
  return document.createElement('canvas').getContext('webgl2') ? 'webgl2' : null;
}

/**
 * An Android phone's address bar takes a sixth of a low screen: ask to do without it. Never on an iPad
 * or iPhone (a Mac with a touch screen is an iPad): Safari's full screen watches for typing and leaves by
 * itself, and Firefox there answers the call with an exception about a video.
 */
function fillScreen() {
  if (/iPad|iPhone|Mac/.test(navigator.userAgent)) return;
  try {
    document.documentElement.requestFullscreen?.({ navigationUI: 'hide' })?.catch(() => {});
  } catch { /* the game plays without it */ }
}

/**
 * Keep the sound on. Safari's engine lets an audio context start only within a moment of a tap, and the
 * game makes its own a second or more after the one on Start; a call or another app also stops it. So every
 * touch and key asks again. As "playback" it is heard on an iPad in silent mode too.
 */
function keepSoundOn() {
  try { if (navigator.audioSession) navigator.audioSession.type = 'playback'; } catch { /* as it was */ }
  const contexts = [];
  globalThis.AudioContext = class extends AudioContext {
    constructor(...options) {
      super(...options);
      contexts.push(this);
    }
  };
  const wake = () => {
    for (const context of contexts) {
      if (context.state !== 'running' && context.state !== 'closed') context.resume().catch(() => {});
    }
  };
  for (const kind of ['pointerdown', 'pointerup', 'touchend', 'click', 'keydown']) addEventListener(kind, wake, true);
}

/** Fetch `path`, counting its bytes as they come in. */
async function get(path, count) {
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path}: ${response.status}`);
  const reader = response.body.getReader();
  const parts = [];
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    parts.push(value);
    length += value.length;
    count(value.length);
  }
  const bytes = new Uint8Array(length);
  let at = 0;
  for (const part of parts) { bytes.set(part, at); at += part.length; }
  return bytes;
}

/** Run `job` on every item, at most `n` at a time. */
async function each(items, n, job) {
  const queue = items[Symbol.iterator]();
  await Promise.all(Array.from({ length: n }, async () => { for (const item of queue) await job(item); }));
}

/** The worker that generates sectors, so that the page does not freeze; made at the first sector. */
function sectorWorker(program, module) {
  let worker;
  let last = 0;
  const waiting = new Map();
  return request => new Promise((resolve, reject) => {
    if (!worker) {
      worker = new Worker(versioned('worker.js'), { type: 'module' });
      worker.onmessage = ({ data: { id, bytes, error } }) => {
        const [done, failed] = waiting.get(id);
        waiting.delete(id);
        if (error) failed(new Error(error)); else done(bytes);
      };
      worker.onerror = e => {
        for (const [, failed] of waiting.values()) failed(new Error(e.message ?? 'the worker failed'));
        waiting.clear();
        worker = undefined;
      };
      worker.postMessage({ program: new URL(program, location.href).href, module });
    }
    waiting.set(++last, [resolve, reject]);
    worker.postMessage({ id: last, request });
  });
}

async function main() {
  const build = await pickBuild();
  if (!build) {
    stop('This browser cannot run PINGER: it has neither WebGPU nor WebGL 2. Try a current Chrome, Edge, Firefox or Safari.');
    return;
  }
  document.documentElement.dataset.build = build;
  const { files, programs } = await (await fetch(versioned('files.json'))).json();
  const total = programs[build] + files.reduce((sum, [, size]) => sum + size, 0);
  let have = 0;
  const count = n => {
    have += n;
    $('bar').value = have / total;
    $('say').textContent = `Loading ${Math.min(99, Math.floor(100 * have / total))}%`;
  };
  globalThis.pingerFiles = new Map();
  // On a phone or a tablet the pointer is a finger (Q332).
  const touch = query.has('touch') ? query.get('touch') !== '0' : matchMedia('(pointer: coarse)').matches;
  // The browser gets the first dive; the whole game is the download (Q338).
  globalThis.pingerArgs = [...(query.has('full') ? [] : ['--demo']), ...query.getAll('a'), ...(touch ? ['--touch'] : [])];
  keepSoundOn(); // before the program loads: it takes hold of AudioContext then
  const program = versioned(`${build}/pinger.js`);
  const [module, game] = await Promise.all([
    get(versioned(`${build}/pinger_bg.wasm`), count).then(bytes => WebAssembly.compile(bytes)),
    import(new URL(program, location.href).href),
    each(files, 8, async ([path]) => pingerFiles.set(path, await get(versioned(path), count))),
  ]);
  globalThis.pingerSector = sectorWorker(program, module);

  $('bar').hidden = true;
  $('say').textContent = build === 'webgpu' ? 'Ready' : 'Ready. This browser simulates the water on the processor: on a slow device the game may stutter.';
  // Safari's engine (every browser on an iPad or iPhone) runs a page that came over plain http without its
  // fast compilers: starting took 23 s there, and a cave never got finished (Q332).
  if (!isSecureContext) $('say').textContent = 'This page came over http. On an iPad, an iPhone or a Mac the game is then far too slow to play: open it over https.';
  $('start').hidden = false;
  $('start').focus();
  await new Promise(go => $('start').addEventListener('click', go, { once: true }));
  $('cover').hidden = true;
  $('game').focus();
  if (touch) fillScreen();
  await game.default({ module_or_path: module });
}

main().catch(e => { if (!isControlFlow(e)) stop('PINGER could not start.', e); });
