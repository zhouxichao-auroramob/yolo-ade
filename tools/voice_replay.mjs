// 整条语音流程的回放测试：录音按真实速度放进 yade-asr → voice-core → 真模型，看停下多久发、发的是什么。
// 用法：node tools/voice_replay.mjs <yade-asr 路径> <录音>...（几段同时跑，各用各的模型进程）
import {spawn} from 'node:child_process'; import {createInterface} from 'node:readline'; import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
const root = path.dirname(path.dirname(new URL(import.meta.url).pathname));
(0, eval)(fs.readFileSync(root + '/app/ui/voice-core.js', 'utf8'));
const sys = fs.readFileSync(root + '/app/src-tauri/src/voice_prompt.txt', 'utf8'), off = os.tmpdir() + '/yade-hooks-off.json'; fs.writeFileSync(off, '{"disableAllHooks":true}');
function model() {
  const p = spawn('zsh', ['-l', '-i', '-c', `exec claude -p --model haiku --input-format stream-json --output-format stream-json --verbose --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --settings ${off} --system-prompt "$S"`], {env: {...process.env, S: sys}, stdio: ['pipe', 'pipe', 'ignore']});
  const q = []; createInterface({input: p.stdout}).on('line', l => { try { const d = JSON.parse(l); if (d.type === 'result') q.shift()?.(d.result ?? ''); } catch { } });
  return {ask: m => new Promise(r => { q.push(r); p.stdin.write(JSON.stringify({type: 'user', message: {role: 'user', content: m}}) + '\n'); }), kill: () => p.kill()};
}
const [asr, ...files] = process.argv.slice(2);
await Promise.all(files.map(async f => {
  const m = model(); await m.ask('<timeline>\n[0.0s] [NEW] 你好\n</timeline>');
  const log = [], t0 = Date.now(), at = () => ((Date.now() - t0) / 1000).toFixed(2); let box = '', jumps = 0, off1 = 0, out = '没发';
  await new Promise(ok => {
    const p = spawn(asr, ['--replay', f, 'zh-CN'], {stdio: ['pipe', 'pipe', 'ignore']});
    let c; const stop = () => { clearInterval(iv); clearTimeout(cap); p.kill(); ok(); };
    c = new VoiceCore({
      show: s => { if (VoiceCore.norm(s).length + 3 < VoiceCore.norm(box).length) jumps++; box = s; }, canSend: () => !!box.trim(),
      ring: on => log.push(`${at()} ${on ? '开始转圈' : '取消转圈'}`), status: s => log.push(`${at()} · ${s}`),
      send: () => { out = `停下 ${((Date.now() - off1) / 1000 + .3).toFixed(1)} 秒后发出「${box}」`; }, act: a => log.push(`${at()} 做事 ${JSON.stringify(a)}`), end: stop,
      read: async x => {
        const t = Date.now(), r = await m.ask(`<context>\ntask_title: 数据观察\nterms: \nrecent_messages:\n- assistant: 昨天次日留存 31%，广告收入还没拉。\n</context>\n\n<capabilities>\n{"interrupt":false,"buttons":[],"tasks":[]}\n</capabilities>\n\n<box>\nbefore: ""\nafter: ""\n</box>\n\n<prev_clean>\n${x.prev_clean}\n</prev_clean>\n\n<trigger>${x.trigger}</trigger>\n\n<timeline>\n${x.timeline}\n</timeline>`);
        let v = null; try { v = JSON.parse(r.slice(r.indexOf('{'), r.lastIndexOf('}') + 1)); } catch { }
        log.push(`${at()} 读完（${((Date.now() - t) / 1000).toFixed(1)} 秒）${v ? v.send + '「' + v.clean + '」' : '读不懂'}`); return v;
      },
    }, () => Date.now());
    const iv = setInterval(() => c.tick(), 100), cap = setTimeout(stop, 25000);
    createInterface({input: p.stdout}).on('line', l => { const d = JSON.parse(l); if (d.voice != null) { if (!d.voice) off1 = Date.now(); log.push(`${at()} ${d.voice ? '开口' : '停了'}`); c.voice(d.voice); } if (d.partial != null) c.text(d.partial); if (d.final != null) c.finish(d.final); if (d.error) { log.push(d.error); stop(); } });
  });
  m.kill(); console.log(`== ${path.basename(f)}：${out}；字数回退 ${jumps} 次\n   ${log.join('\n   ')}`);
}));
process.exit(0);
