// Drives headless Chrome over CDP: node cap.mjs plan.json. Each plan entry runs in its own browser
// context: [{vp:{w,h,dpr,top,bottom,dev}, cookies:[...], dark:bool, steps:[{goto},{click},{wait},{shot},{eval}]}]
// The screenshot is w*dpr by h*dpr pixels. Needs Node 22+ (built-in WebSocket) and Google Chrome.
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const plan = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const port = 9333;
const chrome = spawn('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless=new', `--remote-debugging-port=${port}`, '--user-data-dir=' + mkdtempSync(join(tmpdir(), 'cap-')),
  '--hide-scrollbars', '--no-first-run', 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let ver;
for (let i = 0; i < 50 && !ver; i++) {
  try { ver = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json(); } catch { await sleep(200); }
}
const ws = new WebSocket(ver.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r));
let id = 0; const pending = new Map();
ws.addEventListener('message', (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); }
});
const send = (method, params = {}, sessionId) => new Promise((res, rej) => {
  const i = ++id; pending.set(i, { res, rej }); ws.send(JSON.stringify({ id: i, method, params, sessionId }));
});

for (const run of plan) {
  const { browserContextId } = await send('Target.createBrowserContext');
  const { targetId } = await send('Target.createTarget', { url: 'about:blank', browserContextId });
  const { sessionId: s } = await send('Target.attachToTarget', { targetId, flatten: true });
  await send('Page.enable', {}, s);
  const vp = run.vp || { w: 440, h: 956, dpr: 3, top: 62, bottom: 34, dev: 'iPhone; CPU iPhone OS 26_0' };
  await send('Emulation.setDeviceMetricsOverride', { width: vp.w, height: vp.h, deviceScaleFactor: vp.dpr, mobile: true }, s);
  try { await send('Emulation.setSafeAreaInsetsOverride', { insets: { top: vp.top, bottom: vp.bottom } }, s); } catch (e) { console.error('no safe-area override', e.message); }
  await send('Emulation.setUserAgentOverride', { userAgent: `Mozilla/5.0 (${vp.dev} like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148` }, s);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: run.dark ? 'dark' : 'light' }] }, s);
  for (const c of run.cookies || []) await send('Network.setCookie', c, s);
  for (const st of run.steps) {
    if (st.goto) { await send('Page.navigate', { url: st.goto }, s); await sleep(1500); }
    if (st.eval) await send('Runtime.evaluate', { expression: st.eval, awaitPromise: true }, s);
    if (st.click) await send('Runtime.evaluate', { expression: `document.querySelector(${JSON.stringify(st.click)}).click()` }, s);
    if (st.wait) await sleep(st.wait);
    if (st.shot) {
      const { data } = await send('Page.captureScreenshot', { format: 'png' }, s);
      writeFileSync(st.shot, Buffer.from(data, 'base64')); console.log('wrote', st.shot);
    }
  }
  await send('Target.disposeBrowserContext', { browserContextId });
}
ws.close(); chrome.kill();
