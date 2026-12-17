// 界面测试桥：在浏览器里模拟 Tauri invoke，转给 `yade rpc`。只用于本机截图测试。
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import { execFile } from 'node:child_process';
import path from 'node:path';
const [,, uiDir, yade, port] = process.argv;
const shim = `<script>window.__TAURI__={core:{invoke:async(cmd,args)=>{
  if(cmd==='app_info')return {yade:'${yade}',home:'(test)',version:'0.1.0'};
  const r=await fetch('/rpc',{method:'POST',body:JSON.stringify(args)});const j=await r.json();if(j.error)throw j.error;return j.result;}}};</script>`;
http.createServer(async (req, res) => {
  if (req.url === '/rpc') {
    let body = ''; for await (const c of req) body += c;
    const { method, params } = JSON.parse(body);
    execFile(yade, ['rpc', method, JSON.stringify(params || {})], (err, out, errout) => {
      res.setHeader('Content-Type', 'application/json');
      res.end(err ? JSON.stringify({ error: (errout || String(err)).trim() }) : JSON.stringify({ result: JSON.parse(out) }));
    });
    return;
  }
  const f = req.url.split('?')[0].split('#')[0];
  const file = path.join(uiDir, f === '/' ? 'index.html' : f);
  try {
    let data = await readFile(file);
    if (file.endsWith('.html')) data = data.toString().replace('<script src="app.js">', shim + '<script src="app.js">');
    res.setHeader('Content-Type', file.endsWith('.css') ? 'text/css' : file.endsWith('.js') ? 'text/javascript' : 'text/html; charset=utf-8');
    res.end(data);
  } catch { res.statusCode = 404; res.end(); }
}).listen(Number(port), '127.0.0.1');
