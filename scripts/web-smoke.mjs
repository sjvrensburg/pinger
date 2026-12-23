#!/usr/bin/env node
// Plays the start of a campaign in the browser version with a real browser (Q329, docs/web.md):
//   scripts/build-web.sh && node scripts/web-smoke.mjs [webgpu] [webgl2]
// Serves dist/web, clicks Start in a headless Chrome of its own, opens the campaign, enters the dive and
// pings. Fails on an exception, a panic, an error in the log, a frozen page or a dive that never starts.
// Needs Node 22 and Chrome (CHROME=path to use another one). About 15 seconds. SHOT=out/web writes a picture.
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize } from 'node:path';

const root = new URL('../dist/web/', import.meta.url).pathname;
const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json' };
const server = createServer((req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname));
  try {
    const body = readFileSync(join(root, path.endsWith('/') ? `${path}index.html` : path));
    res.writeHead(200, { 'content-type': types[extname(path)] ?? (path.endsWith('/') ? 'text/html' : 'application/octet-stream') });
    res.end(body);
  } catch { res.writeHead(404).end(); }
});
await new Promise(ok => server.listen(0, '127.0.0.1', ok));
const site = `http://127.0.0.1:${server.address().port}/`;
const sleep = ms => new Promise(ok => setTimeout(ok, ms));

async function play(build) {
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
    ws.onmessage = ({ data }) => {
      const m = JSON.parse(data);
      if (m.id) { waiting.get(m.id)(m.result); waiting.delete(m.id); return; }
      if (m.method === 'Runtime.exceptionThrown') {
        const d = m.params.exceptionDetails;
        const text = d.exception?.description ?? d.text;
        if (!text.includes('Using exceptions for control flow')) problems.push(text);
      } else if (m.method === 'Runtime.consoleAPICalled') {
        const text = m.params.args.map(a => a.value ?? a.description ?? '').join(' ');
        log.push(text);
        if (m.params.type === 'error') problems.push(text);
      }
    };
    const send = (method, params = {}) => new Promise(ok => { waiting.set(++last, ok); ws.send(JSON.stringify({ id: last, method, params })); });
    const js = async expression => (await send('Runtime.evaluate', { expression, returnByValue: true })).result?.value;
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
    await send('Runtime.enable');
    await send('Page.navigate', { url: `${site}?build=${build}` });
    await until('the Start button', 60, () => js(`document.querySelector('#start')?.hidden === false`));
    const [x, y] = await js(`(() => { const r = document.querySelector('#start').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
    for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
    await until('the sound output', 30, said('audio: output device running'));
    await sleep(3000); // the first frames
    await js(`window.gaps = []; { let was = performance.now(); requestAnimationFrame(function f(t) { gaps.push(t - was); was = t; requestAnimationFrame(f); }); }`);
    await key('Enter', 'Enter', 13); // NEW CAMPAIGN
    await until('the campaign', 5, said('campaign: begun'));
    await sleep(500);
    await key('Enter', 'Enter', 13); // BEGIN DESCENT
    await until('the dive', 60, said('dive: entered generated sector'));
    if (log.some(l => l.includes('no sector from the worker'))) throw new Error('the sector worker failed');
    await sleep(3000);
    await key('1', 'Digit1', 49);
    await sleep(2000);
    const gaps = await js('gaps');
    const longest = Math.max(...gaps);
    const mean = gaps.reduce((a, b) => a + b, 0) / gaps.length;
    if (process.env.SHOT) writeFileSync(`${process.env.SHOT}-${build}.png`, Buffer.from((await send('Page.captureScreenshot')).data, 'base64'));
    if (problems.length) throw new Error(problems.join('\n'));
    // Before the worker, generating a sector froze the page for 3 to 6 s.
    if (longest > 1000) throw new Error(`the page froze for ${Math.round(longest)} ms`);
    if (!(await js(`localStorage.getItem('pinger/campaign.ron')`))) throw new Error('the campaign was not saved');
    console.log(`${build}: ok, ${Math.round(1000 / mean)} fps, longest frame ${Math.round(longest)} ms`);
  } finally {
    const gone = new Promise(ok => chrome.on('exit', ok));
    if (chrome.pid && chrome.exitCode === null) { process.kill(-chrome.pid); await gone; } // with its helper processes
    try { rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* a leftover in /tmp */ }
  }
}

let failed = false;
const builds = process.argv.slice(2);
await Promise.all((builds.length ? builds : ['webgpu', 'webgl2']).map(build =>
  play(build).catch(e => { failed = true; console.error(`${build}: FAILED\n${e.message ?? e}`); })));
server.close();
server.closeAllConnections();
process.exitCode = failed ? 1 : 0;
