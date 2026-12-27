// Fixes verification driver — real headless Chromium (Playwright
// chromium-1259) over CDP. Serves the local dist/ on 127.0.0.1:8941,
// signs in as each of the 3 test roles BY MATRICULE (001/002/003) against
// REAL Firebase, and asserts the 7 fixes from the 2026-12-27 browser check:
//  #1 password cleared after sign-out (+ on sign-in failure)
//  #2 Log panel hidden by default, shown only with ?debug=1
//  #3 no "Test accounts only" text on the login screen
//  #4 tile labelled "Macro Lab" (EN and FR)
//  #5 narrow (500px) header: single-line title, subtitle hidden
//  #6 debug Log panel: white-space pre (no mid-token wrap), no inner scrollbar
//  #7 SVG icons on nav + tiles, avatar initials TA / TM / TT
// The Log panel is hidden by default now, so sign-in/restore are detected
// via the browser CONSOLE (push_log also console.logs every line) instead
// of pre.log. Prints only timings/status — never tokens, apiKeys or appIds.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const HOME = process.env.HOME;
const CHROME = `${HOME}/.cache/ms-playwright/chromium-1259/chrome-linux64/chrome`;
const WS = `${HOME}/workspace/benteler-daily-quality-audit-rust`;
const OUT = `${WS}/docs/verification-fixes`;
const URL = 'http://127.0.0.1:8941/';
const sleep = (ms) => new Promise(r => setTimeout(r, ms));
const now = () => Date.now();
fs.mkdirSync(OUT, { recursive: true });

const consoleLines = [];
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
function consoleText() { return consoleLines.join('\n'); }
async function bodyText() { return (await evalJs(`document.body.innerText`)) ?? ''; }
// Fresh waits only: consoleLines accumulate across roles/reloads, so a
// plain includes() matches STALE lines from a previous role and returns
// instantly (that race made the manager sign-out check run before the
// app had actually restored). Only lines appended after the call count.
async function waitForConsole(substr, timeoutMs) {
  const mark = consoleLines.length;
  const t0 = now();
  while (now() - t0 < timeoutMs) {
    if (consoleLines.slice(mark).join('\n').includes(substr)) return { ok: true, ms: now() - t0 };
    await sleep(250);
  }
  return { ok: false, ms: now() - t0 };
}
async function waitForSelector(selector, timeoutMs = 15000) {
  const t0 = now();
  while (now() - t0 < timeoutMs) {
    if (await evalJs(`!!document.querySelector(${JSON.stringify(selector)})`)) return true;
    await sleep(250);
  }
  return false;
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
async function inputValue(selector) {
  return evalJs(`document.querySelector(${JSON.stringify(selector)})?.value ?? null`);
}
async function screenshot(name) {
  const r = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(OUT, name), Buffer.from(r.data, 'base64'));
}
async function modulesVisible() {
  return evalJs(`[...document.querySelectorAll('.tile[data-module]')].map(e=>e.dataset.module)`);
}
async function tileNames() {
  return evalJs(`[...document.querySelectorAll('.tile-name')].map(e=>e.textContent.trim())`);
}
function check(name, ok, detail = '') {
  console.log(`  [${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? ' — ' + detail : ''}`);
  return ok;
}

async function main() {
  const chrome = spawn(CHROME, [
    '--headless=new', '--remote-debugging-port=9557',
    '--user-data-dir=/tmp/p1-fixes-profile',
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
    else if (m.method === 'Runtime.consoleAPICalled') {
      const text = (m.params.args || []).map(a => a.value ?? a.description ?? '').join(' ');
      if (m.params.type === 'error') consoleErrors.push(text.slice(0, 500));
      else if (m.params.type === 'log') consoleLines.push(text);
    }
    else if (m.method === 'Network.loadingFailed') failedReqs.push(`${m.params.errorText}`);
    else if (m.method === 'Network.responseReceived' && m.params.response.status >= 400) failedReqs.push(`${m.params.response.status} ${m.params.response.url}`);
  };
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  const att = await send('Target.attachToTarget', { targetId, flatten: true });
  sessionId = att.sessionId;
  await send('Runtime.enable'); await send('Page.enable'); await send('Network.enable');

  const summary = { fixes: {}, roles: {}, consoleErrors, exceptions, failedReqs: [] };
  let allOk = true;
  const F = summary.fixes;

  await send('Page.navigate', { url: URL });
  await sleep(3000);
  const banner = await bodyText();
  console.log('banner REAL MODE:', banner.includes('REAL MODE'), '|', banner.split('\n').find(l => l.includes('MODE')) || '');

  // ---- Fix #3 + #2 (login screen, before any sign-in) ----
  F.noTestAccountsText = check('fix#3 no "Test accounts only" text on login', !banner.includes('Test accounts only') && !banner.includes('Comptes de test'));
  F.noLogPanelByDefault = check('fix#2 no Log panel by default', !(await evalJs(`!!document.querySelector('pre.log')`)));
  allOk &&= F.noTestAccountsText && F.noLogPanelByDefault;

  const roles = [
    { matricule: '003', email: 'tech@test.local', role: 'Technician', expect: ['audit', 'macro', 'history'], initials: 'TT' },
    { matricule: '001', email: 'admin@test.local', role: 'Admin', expect: ['audit', 'dashboard', 'macro', 'history', 'admin'], initials: 'TA' },
    { matricule: '002', email: 'manager@test.local', role: 'Manager', expect: ['audit', 'dashboard', 'macro', 'history'], initials: 'TM' },
  ];
  for (const { matricule, email, role, expect, initials } of roles) {
    const key = email.split('@')[0];
    const R = summary.roles[key] = {};
    console.log(`\n=== ${email} (matricule ${matricule}) ===`);

    // Fix #1b: failed sign-in must clear the password (tech only, first attempt)
    if (key === 'tech') {
      await setInput('input[inputmode="numeric"]', matricule);
      await setInput('input[type="password"]', 'wrong-password');
      await clickButton('Sign in');
      const err = await waitForText('Incorrect Matricule or Password', 15000);
      const pwAfterFail = await inputValue('input[type="password"]');
      R.passwordClearedOnFailure = err.ok && pwAfterFail === '';
      allOk &&= check('fix#1 password cleared after failed sign-in', R.passwordClearedOnFailure, `error shown=${err.ok}, password value=${JSON.stringify(pwAfterFail)}`);
    }

    await setInput('input[inputmode="numeric"]', matricule);
    await setInput('input[type="password"]', 'Test123456');
    const t0 = now();
    await clickButton('Sign in');
    const r = await waitForConsole('sign-in OK', 30000);
    R.signIn = { ok: r.ok, wallMs: now() - t0 };
    console.log('sign-in:', JSON.stringify(R.signIn));
    // Wait for the profile line (apply_session done) before asserting
    // modules: until the role is read, the view defaults to Technician.
    await waitForConsole('profile: name=', 15000);
    await waitForText('Welcome back,', 15000);
    const mods = await modulesVisible();
    R.modulesMatch = JSON.stringify(mods) === JSON.stringify(expect);
    console.log('modules visible:', JSON.stringify(mods), 'match:', R.modulesMatch);
    allOk &&= R.signIn.ok && R.modulesMatch;

    // Fix #4: Macro Lab label
    const names = await tileNames();
    R.macroLabLabel = names.includes('Macro Lab') && !names.includes('Macro');
    allOk &&= check('fix#4 tile labelled "Macro Lab"', R.macroLabLabel, JSON.stringify(names));

    // Fix #7: avatar initials + icons
    const avatar = await evalJs(`document.querySelector('.avatar-btn')?.textContent.trim()`);
    R.avatarInitials = avatar === initials;
    allOk &&= check('fix#7 header avatar initials', R.avatarInitials, `got ${JSON.stringify(avatar)}, want ${initials}`);
    const navIcons = await evalJs(`document.querySelectorAll('.bottom-nav svg.icon').length`);
    const tileIcons = await evalJs(`document.querySelectorAll('.tile svg.icon').length`);
    R.icons = { navIcons, tileIcons, tiles: mods.length };
    // v0.2.0-preview: each tile carries TWO svg icons now (icon box +
    // vertically centred chevron), and the bottom nav holds 4 role-aware
    // tabs (Home + 3 module tabs) instead of Home/Switch/Account.
    allOk &&= check('fix#7 SVG icons on nav + tiles', navIcons === 4 && tileIcons === mods.length * 2, `nav=${navIcons} tile=${tileIcons}/${mods.length} (2 per tile)`);

    // Fix #2 again while signed in (log panel must still be absent)
    R.noLogPanelSignedIn = !(await evalJs(`!!document.querySelector('pre.log')`));
    allOk &&= check('fix#2 no Log panel while signed in', R.noLogPanelSignedIn);

    // My Account sheet avatar initials
    await evalJs(`document.querySelector('.avatar-btn')?.click()`);
    await waitForText('My Account', 10000);
    const sheetAvatar = await evalJs(`document.querySelector('.profile-avatar')?.textContent.trim()`);
    R.sheetAvatar = sheetAvatar === initials;
    allOk &&= check('fix#7 My Account avatar initials', R.sheetAvatar, `got ${JSON.stringify(sheetAvatar)}`);
    await screenshot(`screenshot-${key}-account.png`);

    // FR check for Macro Lab (admin only). 2026 overhaul: Language is
    // now a styled neutral <select> in My Account (no expandable row).
    if (key === 'admin') {
      await evalJs(`(() => { const s=document.querySelector('.lang-select'); if(!s) return false; s.value='fr'; s.dispatchEvent(new Event('change',{bubbles:true})); return true; })()`);
      await sleep(800);
      await clickButton('✕');
      await sleep(500);
      const frNames = await tileNames();
      R.macroLabFr = frNames.includes('Macro Lab');
      allOk &&= check('fix#4 "Macro Lab" in FR too', R.macroLabFr, JSON.stringify(frNames));
      await evalJs(`document.querySelector('.avatar-btn')?.click()`);
      await waitForText('Mon compte', 10000);
      await evalJs(`(() => { const s=document.querySelector('.lang-select'); if(!s) return false; s.value='en'; s.dispatchEvent(new Event('change',{bubbles:true})); return true; })()`);
      await sleep(800);
      await clickButton('✕');
      await sleep(500);
    } else {
      await clickButton('✕');
      await sleep(500);
    }

    // Placeholder module view — v0.2.0-preview: the FIRST tile is now
    // the interactive Audit workbench, so open Dashboard (still a
    // placeholder; Macro Lab for Technician, who has no Dashboard) and
    // go back via the header Back chevron.
    await evalJs(`(document.querySelector('.tile[data-module="dashboard"]') || document.querySelector('.tile[data-module="macro"]'))?.click()`);
    R.placeholder = (await waitForText('Coming in Phase 2', 10000)).ok;
    console.log('placeholder module view:', R.placeholder);
    await evalJs(`document.querySelector('.back-btn')?.click()`);
    await waitForText('Welcome back,', 10000);
    await sleep(500);

    // Export sample (admin only now). v0.2.0-preview: Export (sample)
    // lives in My Account > Developer tools, visible only with
    // ?debug=1 or as Admin — a Technician never sees it.
    if (key === 'admin') {
      await evalJs(`document.querySelector('.avatar-btn')?.click()`);
      await waitForText('My Account', 10000);
      await evalJs(`(() => { const d=document.querySelector('.dev-tools'); if(d && !d.open) d.querySelector('.dev-tools-summary')?.click(); return true; })()`);
      await sleep(400);
      await clickButton('Export sample');
      const er = await waitForConsole('export sample OK', 60000);
      R.exportSample = er.ok;
      console.log('export sample:', R.exportSample);
      await screenshot(`screenshot-${key}-export.png`);
      await clickButton('✕');
      await sleep(500);
    }
    await screenshot(`screenshot-${key}-home.png`);

    // Session restore on reload. Wait IMMEDIATELY after the reload:
    // restore can complete during a sleep before the wait starts, and
    // a fresh-mark wait would then miss its line (admin restore "failed"
    // that way in run 3 although the console shows it succeeded in 96ms).
    await send('Page.reload', { ignoreCache: false });
    const rr = await waitForConsole('session restored', 30000);
    R.restore = rr.ok;
    console.log('restore on reload:', R.restore);
    allOk &&= check('session restore on reload', R.restore);

    // Fix #1: sign out -> password field must be EMPTY. Wait for the
    // avatar to actually exist (restore done) before clicking it, and
    // wait for the 'signed out' console line + login form afterwards.
    await waitForSelector('.avatar-btn', 15000);
    await evalJs(`document.querySelector('.avatar-btn')?.click()`);
    await waitForButton('Sign out', 10000);
    // Capture the console mark BEFORE clicking: sign-out completes in
    // milliseconds, so a wait started after the click can miss its line.
    const soMark = consoleLines.length;
    await clickButton('Sign out');
    const soT0 = now();
    let soOk = false;
    while (now() - soT0 < 10000) {
      if (consoleLines.slice(soMark).join('\n').includes('signed out')) { soOk = true; break; }
      await sleep(250);
    }
    await waitForText('Sign in', 10000);
    R.signOutConfirmed = soOk;
    allOk &&= check('sign-out completed (console "signed out" + login form)', soOk);
    const pwAfterSignOut = await inputValue('input[type="password"]');
    const matAfterSignOut = await inputValue('input[inputmode="numeric"]');
    R.passwordEmptyAfterSignOut = pwAfterSignOut === '';
    allOk &&= check('fix#1 password empty after sign-out', R.passwordEmptyAfterSignOut, `password=${JSON.stringify(pwAfterSignOut)}, matricule kept=${JSON.stringify(matAfterSignOut)}`);
    // ... and still empty after a reload (no browser autofill resurrection)
    await send('Page.reload', { ignoreCache: false });
    await waitForText('Sign in', 15000);
    const pwAfterReload = await inputValue('input[type="password"]');
    R.passwordEmptyAfterReload = pwAfterReload === '';
    allOk &&= check('fix#1 password still empty after reload', R.passwordEmptyAfterReload, `password=${JSON.stringify(pwAfterReload)}`);
    R.loginFormShownAfterSignOut = (await bodyText()).includes('Sign in');
    fs.writeFileSync(path.join(OUT, `body-${key}.txt`), await bodyText());
    fs.writeFileSync(path.join(OUT, `console-${key}.txt`), consoleText());
  }

  // ---- Fix #2 with ?debug=1 ----
  console.log('\n=== ?debug=1 ===');
  consoleLines.length = 0;
  await send('Page.navigate', { url: URL + '?debug=1' });
  await sleep(3000);
  await waitForText('Sign in', 15000);
  const logPresent = await evalJs(`!!document.querySelector('pre.log')`);
  F.logPanelWithDebug1 = check('fix#2 Log panel present with ?debug=1', logPresent);
  const logStyle = await evalJs(`(() => { const el=document.querySelector('pre.log'); if(!el) return null; const cs=getComputedStyle(el); return {whiteSpace: cs.whiteSpace, overflowX: cs.overflowX, overflowY: cs.overflowY, maxHeight: cs.maxHeight}; })()`);
  F.logWrapping = logStyle && logStyle.whiteSpace === 'pre' && logStyle.overflowX === 'auto' && logStyle.maxHeight === 'none';
  allOk &&= check('fix#6 log lines: white-space pre, h-scroll, no inner max-height', !!F.logWrapping, JSON.stringify(logStyle));
  allOk &&= F.logPanelWithDebug1;
  await screenshot('screenshot-debug1.png');

  // ---- Fix #5: narrow 500px header (2026 overhaul) ----
  // The authenticated header must stay single-line at 500px: brand name
  // + hairline + triangle mark, no wrapping, no overflow. Sign in as
  // Admin to see the header, measure, then sign out again so the UI
  // section below still starts from the login screen.
  console.log('\n=== 500px viewport ===');
  await send('Emulation.setDeviceMetricsOverride', { width: 500, height: 800, deviceScaleFactor: 1, mobile: true });
  await send('Page.navigate', { url: URL });
  await sleep(3000);
  await waitForText('Sign in', 15000);
  await setInput('input[inputmode="numeric"]', '001');
  await setInput('input[type="password"]', 'Test123456');
  await clickButton('Sign in');
  await waitForConsole('sign-in OK', 30000);
  await waitForText('Welcome back,', 15000);
  const header = await evalJs(`(() => { const b=document.querySelector('.brand-name'); const t=document.querySelector('.brand-triangle'); const h=document.querySelector('.app-header'); if(!b || !h) return null; const r=b.getBoundingClientRect(); const hr=h.getBoundingClientRect(); return {brandHeight: Math.round(r.height), brandTop: Math.round(r.top), headerHeight: Math.round(hr.height), headerTop: Math.round(hr.top), triangleOk: t ? t.naturalWidth > 0 : false, triangleH: t ? Math.round(t.getBoundingClientRect().height) : null, noHOverflow: document.documentElement.scrollWidth <= window.innerWidth}; })()`);
  // Single line at 15px font: rect height is ~19px; two wrapped lines
  // would be ~38px. Header must be flat 56px at top 0.
  F.narrowHeader = header && header.brandHeight <= 22 && header.headerHeight === 56 && header.headerTop === 0 && header.triangleOk && header.noHOverflow;
  allOk &&= check('fix#5 500px: brand single line, triangle renders, flat 56px header, no h-overflow', !!F.narrowHeader, JSON.stringify(header));
  await screenshot('screenshot-500px.png');
  await evalJs(`document.querySelector('.avatar-btn')?.click()`);
  await waitForButton('Sign out', 10000);
  await clickButton('Sign out');
  await waitForText('Sign in', 10000);
  await send('Emulation.clearDeviceMetricsOverride', {});

  // ---- UI upgrade checks (1920 desktop + 390 iPhone-ish, signed in) ----
  // The role loop ends SIGNED OUT, so sign in as Admin first; the width
  // checks then reload (session restore keeps the session).
  summary.ui = {};
  await send('Page.navigate', { url: URL });
  await waitForText('Sign in', 15000);
  await setInput('input[inputmode="numeric"]', '001');
  await setInput('input[type="password"]', 'Test123456');
  await clickButton('Sign in');
  await waitForConsole('sign-in OK', 30000);
  await waitForConsole('profile: name=', 15000);
  await waitForText('Welcome back,', 15000);
  console.log('UI section signed in as Admin');
  for (const [w, h, label] of [[1920, 1080, 'desktop1920'], [390, 844, 'iphone390']]) {
    console.log(`\n=== UI ${label} (${w}x${h}) ===`);
    await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: w < 500 });
    await send('Page.reload', { ignoreCache: false });
    await waitForText('Welcome back,', 20000);
    await sleep(800);
    const ui = await evalJs(`(() => {
      const header = document.querySelector('.app-header');
      const nav = document.querySelector('.bottom-nav');
      const brand = document.querySelector('.brand-name');
      const tri = document.querySelector('.brand-triangle');
      const card = document.querySelector('.action-card');
      const cs = (el, p) => el ? getComputedStyle(el)[p] : null;
      return {
        headerBlur: (cs(header, 'backdropFilter') || 'none') !== 'none',
        navBlur: (cs(nav, 'backdropFilter') || 'none') !== 'none',
        headerBg: cs(header, 'backgroundColor'),
        cardSolid: card ? cs(card, 'backgroundColor') === 'rgb(255, 255, 255)' : false,
        noHOverflow: document.documentElement.scrollWidth <= window.innerWidth,
        brandHeight: brand ? Math.round(brand.getBoundingClientRect().height) : null,
        triangleOk: tri ? tri.naturalWidth > 0 : false,
        navBottom: nav ? Math.round(nav.getBoundingClientRect().bottom) : null,
        viewportH: window.innerHeight,
      };
    })()`);
    const okUi = !ui.headerBlur && !ui.navBlur && ui.headerBg === 'rgb(255, 255, 255)' && ui.cardSolid && ui.noHOverflow
      && ui.brandHeight <= 22 && ui.triangleOk
      && ui.navBottom <= ui.viewportH;
    summary.ui[label] = { ...ui, ok: okUi };
    allOk &&= check(`UI ${label}: flat white header (no blur), solid cards, no h-overflow, single-line brand + triangle, nav inside viewport`, okUi, JSON.stringify(ui));
    await screenshot(`screenshot-${label}.png`);
  }
  await send('Emulation.clearDeviceMetricsOverride', {});

  summary.failedReqs = [...new Set(failedReqs)];
  summary.allFixesOk = allOk;
  summary.consoleErrorsCount = consoleErrors.length;
  summary.exceptionsCount = exceptions.length;
  fs.writeFileSync(path.join(OUT, 'summary.json'), JSON.stringify(summary, null, 2));
  console.log('\nALL FIXES OK:', allOk);
  console.log('console errors:', consoleErrors.length, 'exceptions:', exceptions.length, 'failed reqs:', JSON.stringify(summary.failedReqs));
  console.log('\nSUMMARY:\n' + JSON.stringify(summary, null, 2));
  ws.close();
  chrome.kill();
  process.exit(allOk ? 0 : 1);
}
main().catch((e) => { console.error('DRIVER FAILED:', e.message); process.exit(1); });
