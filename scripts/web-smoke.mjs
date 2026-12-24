#!/usr/bin/env node
// Plays the start of a campaign in the browser version with a real browser (Q329, docs/web.md):
//   scripts/build-web.sh && node scripts/web-smoke.mjs [webgpu] [webgl2] [touch] [embedded]
// Serves dist/web, clicks Start in a headless Chrome of its own, opens the campaign, enters the dive and
// pings. Fails on an exception, a panic, an error in the log, a frozen page or a dive that never starts.
// `touch` is WebGL 2 on a phone's screen on its side, played with taps (Q332). `embedded` is the page as
// itch.io shows it: in a frame of a page of another site, from a subfolder.
// Needs Node 22 and Chrome (CHROME=path to use another one). About 15 seconds. SHOT=out/web writes a picture.
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize } from 'node:path';

const root = new URL('../dist/web/', import.meta.url).pathname;
const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json' };
const server = createServer((req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)).replace(/^\/html\/1\//, '/');
  if (path === '/embed') { // `localhost`, so another site than the frame's 127.0.0.1
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html><body style="margin:0"><iframe src="${site}html/1/index.html" width="1280" height="640"
      style="border:0" allow="autoplay; fullscreen *; gamepad *; screen-wake-lock *"></iframe>`);
    return;
  }
  try {
    const body = readFileSync(join(root, path.endsWith('/') ? `${path}index.html` : path));
    res.writeHead(200, { 'content-type': types[extname(path)] ?? (path.endsWith('/') ? 'text/html' : 'application/octet-stream') });
    res.end(body);
  } catch { res.writeHead(404).end(); }
});
await new Promise(ok => server.listen(0, '127.0.0.1', ok));
const site = `http://127.0.0.1:${server.address().port}/`;
const sleep = ms => new Promise(ok => setTimeout(ok, ms));

async function play(run) {
  const touch = run === 'touch';
  const embedded = run === 'embedded';
  const build = touch ? 'webgl2' : run;
  const dir = mkdtempSync(join(tmpdir(), 'pinger-web-'));
  const chrome = spawn(process.env.CHROME ?? 'google-chrome', [
    '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${dir}`, '--no-first-run', '--mute-audio',
    '--enable-unsafe-webgpu', '--enable-features=Vulkan', '--use-angle=vulkan', '--ignore-gpu-blocklist',
    '--window-size=1280,720', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'], detached: true });
  try {
    const port = await new Promise((ok, no) => {
      let log = '';
      chrome.on('error', no);
      chrome.on('exit', () => no(new Error(`Chrome stopped: ${log.slice(-400)}`)));
      chrome.stderr.on('data', d => { log += d; const m = /ws:\/\/127\.0\.0\.1:(\d+)/.exec(log); if (m) ok(m[1]); });
    });
    const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(t => t.type === 'page');
    const ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
    const log = [];
    const problems = [];
    const waiting = new Map();
    let last = 0;
    let frame; // the game's own session when it runs in a frame
    ws.onmessage = ({ data }) => {
      const m = JSON.parse(data);
      if (m.id) { waiting.get(m.id)(m.result); waiting.delete(m.id); return; }
      if (m.method === 'Target.attachedToTarget' && m.params.targetInfo.type === 'iframe') {
        frame = m.params.sessionId;
      } else if (m.method === 'Runtime.exceptionThrown') {
        const d = m.params.exceptionDetails;
        const text = d.exception?.description ?? d.text;
        if (!text.includes('Using exceptions for control flow')) problems.push(text);
      } else if (m.method === 'Runtime.consoleAPICalled') {
        const text = m.params.args.map(a => a.value ?? a.description ?? '').join(' ');
        log.push(text);
        if (m.params.type === 'error') problems.push(text);
      }
    };
    const send = (method, params = {}, sessionId = undefined) => new Promise(ok => { waiting.set(++last, ok); ws.send(JSON.stringify({ id: last, method, params, sessionId })); });
    const js = async expression => (await send('Runtime.evaluate', { expression, returnByValue: true }, frame)).result?.value;
    const until = async (what, seconds, test) => {
      for (let i = 0; i < seconds * 10; i++) {
        if (problems.length) throw new Error(problems.join('\n'));
        if (await test()) return;
        await sleep(100);
      }
      throw new Error(`waited ${seconds} s for ${what}; last lines:\n${log.slice(-5).join('\n')}`);
    };
    const said = text => () => log.some(l => l.includes(text));
    const key = async (k, code, vk) => {
      for (const type of ['keyDown', 'keyUp']) {
        await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk });
        await sleep(100);
      }
    };
    // Where the buttons are on this screen: `touch::layout` and `hud::screens::touch_card`.
    const phone = { width: 844, height: 334 };
    const tap = async (x, y) => {
      await send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
      await sleep(100);
      await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    };
    await send('Runtime.enable');
    if (touch) {
      await send('Emulation.setDeviceMetricsOverride', { ...phone, deviceScaleFactor: 1, mobile: false });
      await send('Emulation.setTouchEmulationEnabled', { enabled: true });
    }
    if (embedded) {
      await send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
      await send('Page.navigate', { url: `${site.replace('127.0.0.1', 'localhost')}embed` });
      await until('the frame', 10, () => frame);
      await send('Runtime.enable', {}, frame);
    } else {
      await send('Page.navigate', { url: `${site}?build=${build}${touch ? '&touch=1' : ''}` });
    }
    await until('the Start button', 60, () => js(`document.querySelector('#start')?.hidden === false`));
    await js('delete Element.prototype.requestFullscreen'); // it would undo the screen's size
    const [x, y] = await js(`(() => { const r = document.querySelector('#start').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
    for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
    await until('the sound output', 30, said('audio: output device running'));
    await sleep(3000); // the first frames
    await js(`window.gaps = []; { let was = performance.now(); requestAnimationFrame(function f(t) { gaps.push(t - was); was = t; requestAnimationFrame(f); }); }`);
    await (touch ? tap(303, 213) : key('Enter', 'Enter', 13)); // THE FIRST DIVE
    await until('the campaign', 5, said('campaign: begun'));
    await sleep(500);
    await (touch ? tap(293, 309) : key('Enter', 'Enter', 13)); // BEGIN DESCENT
    await until('the dive', 60, said('dive: entered generated sector'));
    if (log.some(l => l.includes('no sector from the worker'))) throw new Error('the sector worker failed');
    await sleep(3000);
    await (touch ? tap(801, 300) : key('1', 'Digit1', 49)); // PING
    await sleep(2000);
    const gaps = await js('gaps');
    const longest = Math.max(...gaps);
    const mean = gaps.reduce((a, b) => a + b, 0) / gaps.length;
    if (process.env.SHOT) writeFileSync(`${process.env.SHOT}-${run}.png`, Buffer.from((await send('Page.captureScreenshot')).data, 'base64'));
    if (problems.length) throw new Error(problems.join('\n'));
    // Before the worker, generating a sector froze the page for 3 to 6 s.
    if (longest > 1000) throw new Error(`the page froze for ${Math.round(longest)} ms`);
    if (!(await js(`localStorage.getItem('pinger/campaign.ron')`))) throw new Error('the campaign was not saved');
    console.log(`${run}: ok, ${Math.round(1000 / mean)} fps, longest frame ${Math.round(longest)} ms`);
  } finally {
    const gone = new Promise(ok => chrome.on('exit', ok));
    if (chrome.pid && chrome.exitCode === null) { process.kill(-chrome.pid); await gone; } // with its helper processes
    try { rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* a leftover in /tmp */ }
  }
}

let failed = false;
const runs = process.argv.slice(2);
await Promise.all((runs.length ? runs : ['webgpu', 'webgl2', 'touch', 'embedded']).map(run =>
  play(run).catch(e => { failed = true; console.error(`${run}: FAILED\n${e.message ?? e}`); })));
server.close();
server.closeAllConnections();
process.exitCode = failed ? 1 : 0;
