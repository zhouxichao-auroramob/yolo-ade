// 给官网截图：用 ADE 自己的界面（app/ui）加演示数据（demo.js），在无头 Chrome 里截。
// 用法：node tools/shots/shoot.mjs <输出目录> [场景名…]
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';
import {readFile, mkdir, writeFile, mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, extname, normalize} from 'node:path';
import {scenes} from './scenes.mjs';

const here = import.meta.dirname, ui = join(here, '../../app/ui'), [out, ...only] = process.argv.slice(2);
const types = {'.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png'};
const srv = createServer(async (q, r) => {
  const p = normalize(new URL(q.url, 'http://x').pathname);
  try {
    let b = p === '/demo.js' ? await readFile(join(here, 'demo.js')) : await readFile(join(ui, p === '/' ? 'index.html' : p));
    if (p === '/') b = b.toString().replace('<script src="vendor/xterm.js">', '<script src="demo.js"></script>$&');
    r.writeHead(200, {'content-type': (types[extname(p)] ?? (p === '/' ? 'text/html' : 'application/octet-stream')) + ';charset=utf-8'}).end(b);
  } catch { r.writeHead(404).end(); }
}).listen(0, '127.0.0.1');
await new Promise(r => srv.once('listening', r));
const base = `http://127.0.0.1:${srv.address().port}/`, dir = await mkdtemp(join(tmpdir(), 'shots-'));
const chrome = spawn('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', ['--headless=new', '--remote-debugging-port=0', '--user-data-dir=' + dir, '--no-first-run', '--hide-scrollbars', 'about:blank'], {stdio: ['ignore', 'ignore', 'pipe']});
const ws = new WebSocket(await new Promise(r => { let s = ''; chrome.stderr.on('data', d => { s += d; const m = s.match(/ws:\/\/\S+/); if (m) r(m[0]); }); }));
await new Promise(r => ws.onopen = r);
let n = 0; const wait = new Map();
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id) { wait.get(m.id)?.(m); wait.delete(m.id); } else if (m.method === 'Runtime.exceptionThrown') console.log('  页面报错：', m.params.exceptionDetails.exception?.description?.slice(0, 300)); };
const send = (method, params = {}, sessionId) => new Promise((ok, no) => { const id = ++n; wait.set(id, m => m.error ? no(new Error(method + ' ' + m.error.message)) : ok(m.result)); ws.send(JSON.stringify({id, method, params, sessionId})); });
const sleep = ms => new Promise(r => setTimeout(r, ms));
await mkdir(out, {recursive: true});
const jobs = Object.entries(scenes).flatMap(([k, s]) => [[k, s], [k + '-dark', {...s, theme: 'dark'}]]);   // 每个场景浅色、深色各一张
for (const [name, s] of jobs) {
  if (only.length && !only.includes(name)) continue;
  const {targetId} = await send('Target.createTarget', {url: 'about:blank'}), {sessionId} = await send('Target.attachToTarget', {targetId, flatten: true});
  const cdp = (m, p) => send(m, p, sessionId);
  await cdp('Runtime.enable'); await cdp('Page.enable');
  await cdp('Emulation.setDeviceMetricsOverride', {width: s.size[0], height: s.size[1], deviceScaleFactor: 2, mobile: false});
  await cdp('Page.navigate', {url: base + '?theme=' + (s.theme ?? 'light')}); await sleep(900);
  await cdp('Runtime.evaluate', {expression: `document.head.insertAdjacentHTML('beforeend', '<style>.toast,#tip{display:none!important}*{caret-color:transparent!important}</style>')`});
  const run = async code => { const r = await cdp('Runtime.evaluate', {expression: `(async()=>{${code}})()`, awaitPromise: true, returnByValue: true}); if (r.exceptionDetails) console.log('  ', name, r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result.value; };
  await run(s.run ?? ''); await sleep(s.settle ?? 700);
  if (s.after) { await run(s.after); await sleep(300); }
  let clip; if (s.clip) { const b = await run(`const l=${JSON.stringify([s.clip].flat())}.map(q=>document.querySelector(q).getBoundingClientRect());const p=${s.pad ?? 0};const x=Math.min(...l.map(r=>r.left))-p,y=Math.min(...l.map(r=>r.top))-p;return {x,y,width:Math.max(...l.map(r=>r.right))+p-x,height:Math.max(...l.map(r=>r.bottom))+p-y}`); clip = {...b, scale: 1}; }
  const {data} = await cdp('Page.captureScreenshot', {format: 'png', ...(clip ? {clip} : {})});
  await writeFile(join(out, name + '.png'), Buffer.from(data, 'base64'));
  console.log(name, '没准备数据的调用：', await run('return [...DEMO_MISS].join(" ")'));
  await send('Target.closeTarget', {targetId});
}
chrome.kill(); srv.close(); ws.close(); await sleep(300); await rm(dir, {recursive: true, force: true}).catch(() => {}); process.exit(0);
