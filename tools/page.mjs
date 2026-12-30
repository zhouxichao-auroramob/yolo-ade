// 页面测试共用：无头 Chrome 打开带演示数据的 ADE 页面。run 在页面里执行一段代码并取回结果；ok 记一项；done 收尾并给退出码（页面脚本报错也算不过）
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';
import {readFile, mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, extname, normalize} from 'node:path';

export const sleep = ms => new Promise(r => setTimeout(r, ms));
export async function openPage() {
  const here = import.meta.dirname, ui = join(here, '../app/ui');
  const types = {'.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png'};
  const srv = createServer(async (q, r) => {
    const p = normalize(new URL(q.url, 'http://x').pathname);
    try {
      let b = p === '/demo.js' ? await readFile(join(here, '../site/demo-data.js')) : await readFile(join(ui, p === '/' ? 'index.html' : p));
      if (p === '/') b = b.toString().replace('<script src="vendor/xterm.js">', '<script src="demo.js"></script>$&');
      r.writeHead(200, {'content-type': (types[extname(p)] ?? (p === '/' ? 'text/html' : 'application/octet-stream')) + ';charset=utf-8'}).end(b);
    } catch { r.writeHead(404).end(); }
  }).listen(0, '127.0.0.1');
  await new Promise(r => srv.once('listening', r));
  const base = `http://127.0.0.1:${srv.address().port}/`, dir = await mkdtemp(join(tmpdir(), 'shots-'));
  const chrome = spawn('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', ['--headless=new', '--remote-debugging-port=0', '--user-data-dir=' + dir, '--no-first-run', '--hide-scrollbars', 'about:blank'], {stdio: ['ignore', 'ignore', 'pipe']});
  const ws = new WebSocket(await new Promise(r => { let s = ''; chrome.stderr.on('data', d => { s += d; const m = s.match(/ws:\/\/\S+/); if (m) r(m[0]); }); }));
  await new Promise(r => ws.onopen = r);
  let n = 0, bad = 0; const wait = new Map();
  ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id) { wait.get(m.id)?.(m); wait.delete(m.id); } else if (m.method === 'Runtime.exceptionThrown') bad++, console.log('  页面报错：', m.params.exceptionDetails.exception?.description?.slice(0, 300)); };
  const send = (method, params = {}, sessionId) => new Promise((ok, no) => { const id = ++n; wait.set(id, m => m.error ? no(new Error(method + ' ' + m.error.message)) : ok(m.result)); ws.send(JSON.stringify({id, method, params, sessionId})); });
  const {targetId} = await send('Target.createTarget', {url: 'about:blank'}), {sessionId} = await send('Target.attachToTarget', {targetId, flatten: true});
  const cdp = (m, p) => send(m, p, sessionId);
  await cdp('Runtime.enable'); await cdp('Page.enable');
  await cdp('Emulation.setDeviceMetricsOverride', {width: 1240, height: 800, deviceScaleFactor: 1, mobile: false});
  await cdp('Page.navigate', {url: base + '?theme=dark'}); await sleep(1200);
  const run = async code => { const r = await cdp('Runtime.evaluate', {expression: `(async()=>{${code}})()`, awaitPromise: true, returnByValue: true}); if (r.exceptionDetails) bad++, console.log(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result.value; };
  const ok = (n, v, x) => { if (!v) bad++; console.log(v ? '✓' : '✗', n, JSON.stringify(x)); };
  const done = async () => { chrome.kill(); srv.close(); ws.close(); await sleep(300); await rm(dir, {recursive: true, force: true}).catch(() => {}); console.log(bad ? '有 ' + bad + ' 项不对' : '全部通过'); process.exit(bad ? 1 : 0); };
  return {cdp, run, ok, done};
}
