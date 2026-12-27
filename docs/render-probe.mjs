// One-off render probe: load the Phase 1 shell, dump layout facts.
import { spawn } from 'node:child_process';
const HOME = process.env.HOME;
const CHROME = `${HOME}/.cache/ms-playwright/chromium-1259/chrome-linux64/chrome`;
const sleep = (ms) => new Promise(r => setTimeout(r, ms));
let ws, msgId = 0; const pending = new Map(); let sessionId = null;
function send(method, params = {}, session = sessionId) {
  return new Promise((resolve, reject) => {
    const id = ++msgId; pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params, ...(session ? { sessionId: session } : {}) }));
  });
}
async function evalJs(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  return r.result?.value;
}
const chrome = spawn(CHROME, ['--headless=new', '--remote-debugging-port=9558',
  '--user-data-dir=/tmp/p1-probe-profile', '--proxy-server=http://127.0.0.1:3129',
  '--proxy-bypass-list=127.0.0.1;localhost', '--ignore-certificate-errors',
  '--no-sandbox', '--disable-dev-shm-usage', '--window-size=1280,800', 'about:blank'], { stdio: 'ignore' });
let version = null;
for (let i = 0; i < 60; i++) {
  try { const r = await fetch('http://127.0.0.1:9558/json/version'); version = await r.json(); break; }
  catch { await sleep(500); }
}
ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.reject(new Error(JSON.stringify(m.error))) : p.resolve(m.result); } };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
sessionId = (await send('Target.attachToTarget', { targetId, flatten: true })).sessionId;
await send('Runtime.enable'); await send('Page.enable');
await send('Page.navigate', { url: 'http://127.0.0.1:8941/' });
await sleep(4000);
console.log(await evalJs(`(() => {
  const q = (s) => { const el = document.querySelector(s); if (!el) return s + ': MISSING';
    const r = el.getBoundingClientRect(); const cs = getComputedStyle(el);
    return s + ': rect=' + JSON.stringify({x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}) + ' display=' + cs.display + ' vis=' + cs.visibility + ' opacity=' + cs.opacity; };
  return JSON.stringify({
    scrollY: Math.round(window.scrollY), innerH: window.innerHeight, docH: document.documentElement.scrollHeight,
    bodyChildren: [...document.body.children].map(e => e.tagName + '.' + (e.className || e.id || '')),
    header: q('.app-header'), main: q('.app-main'), login: q('.login-card'),
    appDivText: (document.querySelector('#app')?.innerText || '').slice(0, 80),
  }, null, 1);
})()`));
const shot = await send('Page.captureScreenshot', { format: 'png' });
import fs from 'node:fs';
fs.writeFileSync('/home/hatch/workspace/benteler-daily-quality-audit-rust/docs/verification/probe-login.png', Buffer.from(shot.data, 'base64'));
ws.close(); chrome.kill(); process.exit(0);
