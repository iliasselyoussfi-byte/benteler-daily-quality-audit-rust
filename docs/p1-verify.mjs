// Phase 1 gate driver — real headless Chromium (Playwright chromium-1259)
// over CDP. Serves the local dist/ on 127.0.0.1:8941, signs in as each of
// the 3 test roles BY MATRICULE (001/002/003) against REAL Firebase, and
// asserts each role sees only its permitted modules, plus session restore,
// sign-out fallback, My Account + language switch, and the lazy exports
// chunk load (tech role only).
// Prints only timings/status — never tokens, apiKeys or appIds.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const HOME = process.env.HOME;
const CHROME = `${HOME}/.cache/ms-playwright/chromium-1259/chrome-linux64/chrome`;
const WS = `${HOME}/workspace/benteler-daily-quality-audit-rust`;
const OUT = `${WS}/docs/verification`;
const URL = 'http://127.0.0.1:8941/';
const sleep = (ms) => new Promise(r => setTimeout(r, ms));
const now = () => Date.now();
fs.mkdirSync(OUT, { recursive: true });

const consoleErrors = [];
const exceptions = [];
const failedReqs = [];
let ws; let msgId = 0;
const pending = new Map();
let sessionId = null;

function send(method, params = {}, session = sessionId) {
  return new Promise((resolve, reject) => {
    const id = ++msgId;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params, ...(session ? { sessionId: session } : {}) }));
  });
}
async function evalJs(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error('eval failed: ' + JSON.stringify(r.exceptionDetails.exception?.description || 'eval error'));
  return r.result?.value;
}
async function logText() { return (await evalJs(`document.querySelector('pre.log')?.innerText || ''`)) ?? ''; }
async function bodyText() { return (await evalJs(`document.body.innerText`)) ?? ''; }
async function waitForLog(substr, timeoutMs) {
  const t0 = now();
  while (now() - t0 < timeoutMs) {
    const log = await logText();
    if (log.includes(substr)) return { ok: true, ms: now() - t0, log };
    await sleep(500);
  }
  return { ok: false, ms: now() - t0, log: await logText() };
}
async function waitForText(substr, timeoutMs) {
  const t0 = now();
  while (now() - t0 < timeoutMs) {
    const b = await bodyText();
    if (b.includes(substr)) return { ok: true, ms: now() - t0 };
    await sleep(250);
  }
  return { ok: false, ms: now() - t0 };
}
async function clickButton(text) {
  return evalJs(`(() => { const b=[...document.querySelectorAll('button')].find(x=>x.textContent.trim().includes(${JSON.stringify(text)})); if(!b) return false; b.click(); return true; })()`);
}
async function waitForButton(text, timeoutMs = 15000) {
  const t0 = now();
  while (now() - t0 < timeoutMs) {
    if (await evalJs(`[...document.querySelectorAll('button')].some(x=>x.textContent.includes(${JSON.stringify(text)}))`)) return true;
    await sleep(250);
  }
  return false;
}
async function setInput(selector, value) {
  return evalJs(`(() => { const el=document.querySelector(${JSON.stringify(selector)}); if(!el) return false; const proto=el.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(proto,'value').set.call(el,${JSON.stringify(value)}); el.dispatchEvent(new Event('input',{bubbles:true})); return true; })()`);
}
async function screenshot(name) {
  const r = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(OUT, name), Buffer.from(r.data, 'base64'));
}
async function modulesVisible() {
  return evalJs(`[...document.querySelectorAll('.tile[data-module]')].map(e=>e.dataset.module)`);
}

async function main() {
  const chrome = spawn(CHROME, [
    '--headless=new', '--remote-debugging-port=9557',
    '--user-data-dir=/tmp/p1-profile',
    '--proxy-server=http://127.0.0.1:3129',
    '--proxy-bypass-list=127.0.0.1;localhost',
    '--ignore-certificate-errors', '--no-sandbox', '--disable-dev-shm-usage',
    '--window-size=1280,800', 'about:blank',
  ], { stdio: 'ignore' });
  let version = null;
  for (let i = 0; i < 60; i++) {
    try { const r = await fetch('http://127.0.0.1:9557/json/version'); version = await r.json(); break; }
    catch { await sleep(500); }
  }
  if (!version) throw new Error('DevTools did not come up');
  ws = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.id && pending.has(m.id)) { const { resolve, reject } = pending.get(m.id); pending.delete(m.id); m.error ? reject(new Error(JSON.stringify(m.error))) : resolve(m.result); }
    else if (m.method === 'Runtime.exceptionThrown') exceptions.push(JSON.stringify(m.params.exceptionDetails).slice(0, 500));
    else if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') consoleErrors.push(JSON.stringify(m.params.args).slice(0, 500));
    else if (m.method === 'Network.loadingFailed') failedReqs.push(`${m.params.errorText}`);
    else if (m.method === 'Network.responseReceived' && m.params.response.status >= 400) failedReqs.push(`${m.params.response.status} ${m.params.response.url}`);
  };
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  const att = await send('Target.attachToTarget', { targetId, flatten: true });
  sessionId = att.sessionId;
  await send('Runtime.enable'); await send('Page.enable'); await send('Network.enable');

  const summary = { roles: {}, consoleErrors, exceptions, failedReqs: [] };
  await send('Page.navigate', { url: URL });
  await sleep(3000);
  const banner = await bodyText();
  summary.bannerReal = banner.includes('REAL MODE');
  summary.bannerText = banner.split('\n').find(l => l.includes('MODE')) || '';
  summary.versionBadge = banner.includes('v0.1.0');
  summary.offlineStoreReady = (await logText()).includes('offline store ready');
  console.log('banner REAL MODE:', summary.bannerReal, '|', summary.bannerText, '| version badge v0.1.0:', summary.versionBadge, '| offline store:', summary.offlineStoreReady);

  const roles = [
    { matricule: '003', email: 'tech@test.local', role: 'Technician', expect: ['audit', 'macro', 'history'] },
    { matricule: '001', email: 'admin@test.local', role: 'Admin', expect: ['audit', 'dashboard', 'macro', 'history', 'admin'] },
    { matricule: '002', email: 'manager@test.local', role: 'Manager', expect: ['audit', 'dashboard', 'macro', 'history'] },
  ];
  for (const { matricule, email, role, expect } of roles) {
    const key = email.split('@')[0];
    const R = summary.roles[key] = {};
    console.log(`\n=== ${email} (matricule ${matricule}) ===`);
    // login form visible (fresh profile -> no restored session)
    R.loginForm = await waitForText('Sign In', 15000);
    console.log('login form:', JSON.stringify(R.loginForm));
    await setInput('input[inputmode="numeric"]', matricule);
    await setInput('input[type="password"]', 'Test123456');
    const t0 = now();
    await clickButton('Sign In');
    const r = await waitForLog('sign-in OK', 30000);
    R.signIn = { ok: r.ok, wallMs: now() - t0, line: (r.log.match(/sign-in OK[^\n]*/) || [''])[0] };
    console.log('sign-in:', JSON.stringify(R.signIn));
    // profile line is logged after the role/doc reads that follow sign-in
    await sleep(2500);
    const logAfterSignIn = await logText();
    R.profileLine = (logAfterSignIn.match(/profile: [^\n]*/) || [''])[0];
    // modules visible
    await waitForText('Your modules', 15000);
    const mods = await modulesVisible();
    R.modulesVisible = mods;
    R.modulesMatch = JSON.stringify(mods) === JSON.stringify(expect);
    console.log('modules visible:', JSON.stringify(mods), 'expected:', JSON.stringify(expect), 'match:', R.modulesMatch);
    console.log('profile:', R.profileLine);
    // Switch View button present (>=2 modules for every role)
    R.switchViewShown = await evalJs(`[...document.querySelectorAll('.bottom-nav button')].some(x=>x.textContent.includes('Switch View'))`);
    console.log('Switch View shown:', R.switchViewShown);
    // My Account sheet: open via avatar, check name/matricule/role pill
    await evalJs(`document.querySelector('.avatar-btn')?.click()`);
    await waitForText('My Account', 10000);
    const sheet = await bodyText();
    R.accountSheet = {
      hasRole: sheet.includes(role),
      hasMatricule: sheet.includes(matricule),
      hasVersion: sheet.includes('v0.1.0'),
    };
    console.log('My Account sheet:', JSON.stringify(R.accountSheet));
    await screenshot(`screenshot-${key}-account.png`);
    // Language switch EN -> FR -> EN
    await clickButton('Language');
    await sleep(500);
    await clickButton('Français');
    await sleep(800);
    const frBody = await bodyText();
    R.langFr = { subtitleFr: frBody.includes('Audit Qualité'), modulesFr: frBody.includes('Vos modules') };
    console.log('FR switch:', JSON.stringify(R.langFr));
    await evalJs(`document.querySelector('.avatar-btn')?.click()`);
    await waitForText('Mon compte', 10000);
    await clickButton('Langue');
    await sleep(500);
    await clickButton('English');
    await sleep(800);
    const enBody = await bodyText();
    R.langEnBack = enBody.includes('Your modules');
    console.log('EN switch back:', R.langEnBack);
    await clickButton('✕');
    await sleep(500);
    // Placeholder module view: open first tile, expect "Coming in Phase 2"
    await evalJs(`document.querySelector('.tile[data-module]')?.click()`);
    const ph = await waitForText('Coming in Phase 2', 10000);
    R.placeholder = ph;
    console.log('placeholder module view:', JSON.stringify(ph));
    await clickButton('Back to modules');
    await sleep(500);
    // Exports lazy-load (tech only — proves the chunk loads on demand)
    if (key === 'tech') {
      await clickButton('Generate sample export');
      const er = await waitForLog('export sample OK', 60000);
      R.exportSample = { ok: er.ok, line: (er.log.match(/export (chunk loaded|sample OK)[^\n]*/g) || []).join(' | ') };
      console.log('export sample:', JSON.stringify(R.exportSample));
      await screenshot(`screenshot-${key}-export.png`);
    }
    await screenshot(`screenshot-${key}-home.png`);
    fs.writeFileSync(path.join(OUT, `log-${key}.txt`), await logText());
    fs.writeFileSync(path.join(OUT, `body-${key}.txt`), await bodyText());
    // session restore on reload
    const rt0 = now();
    await send('Page.reload', { ignoreCache: false });
    await sleep(1500);
    const rr = await waitForLog('session restored', 30000);
    R.restore = { ok: rr.ok, wallMs: now() - rt0, line: (rr.log.match(/session restored[^\n]*/) || [''])[0] };
    console.log('restore on reload:', JSON.stringify(R.restore));
    // sign out -> reload -> clean login fallback
    await evalJs(`document.querySelector('.avatar-btn')?.click()`);
    await waitForButton('Sign Out', 10000);
    await clickButton('Sign Out');
    await sleep(1000);
    const st0 = now();
    await send('Page.reload', { ignoreCache: false });
    await sleep(1500);
    const sr = await waitForLog('no restored session', 30000);
    R.noSessionFallback = { ok: sr.ok, wallMs: now() - st0, line: (sr.log.match(/no restored session[^\n]*/) || [''])[0] };
    console.log('no-session fallback:', JSON.stringify(R.noSessionFallback));
    R.loginFormShownAfterSignOut = (await bodyText()).includes('Sign In');
    fs.writeFileSync(path.join(OUT, `log-${key}-restore.txt`), await logText());
  }
  summary.failedReqs = [...new Set(failedReqs)];
  fs.writeFileSync(path.join(OUT, 'summary.json'), JSON.stringify(summary, null, 2));
  console.log('\nSUMMARY:\n' + JSON.stringify(summary, null, 2));
  ws.close();
  chrome.kill();
  process.exit(0);
}
main().catch((e) => { console.error('DRIVER FAILED:', e.message); process.exit(1); });
