// 停下多久发：用假时钟和一个「慢半拍」的假模型，把发送时机的几种情况走一遍。用法：node tools/voice_send_test.mjs
import fs from 'node:fs';
(0, eval)(fs.readFileSync(new URL('../app/ui/voice-core.js', import.meta.url), 'utf8'));
let bad = 0;
// say: [[开始秒, 全文, 中间停下的秒]...]，最后一句说完在 stop 秒停；model(次数, 全文) → {ms, send, clean?, act?}
// live(次数, 给它的) → {ms, res}：边说边改的那个；没有就是老的走法
async function run(name, {say, stop, model, live, press, release, want}) {
  let t = 0, sent = null, box = '', rings = [], acts = 0, n = 0, k = 0; const due = [], shown = [];
  const c = new VoiceCore({show: s => shown.push([t / 1000, box = s]), canSend: () => !!box.trim(), ring: on => rings.push([t / 1000, on]), send: () => sent = t / 1000, act: a => { acts++; if (a.do === 'clear') c.clear(); }, end() {},
    live: live && (x => new Promise(ok => { const r = live(k++, x); due.push([t + r.ms, () => ok(r.res)]); })),
    read: x => new Promise(ok => { const r = model(n++, x.dictated); due.push([t + r.ms, () => ok(r.fail ? null : {clean: r.clean ?? x.dictated, act: r.act ?? null, send: r.send, sendSrc: r.src})]); })}, () => t);
  c.voice(true);
  for (; t < 20000 && sent == null; t += 50) {
    for (const s of say) if (s[0] * 1000 === t) { c.voice(true); c.text(s[1]); }
    if (t === stop * 1000 + 300 || say.some(s => s[2] && s[2] * 1000 + 300 === t)) c.voice(false);
    if (release && t === release * 1000) c.finish(null);
    if (press && t === press * 1000) c.hold();
    for (const d of due.filter(d => d[0] <= t)) { due.splice(due.indexOf(d), 1); d[1](); }
    await null; await null; await null; await null;
    if (t % 100 === 0) c.tick();
  }
  const after = sent == null ? null : +(sent - (release ?? stop)).toFixed(1), r = {after, acts, box, shown, ringed: rings.some(x => x[1])}, ok = want(r);
  if (!ok) bad++; console.log(`${ok ? '✓' : '✗'} ${name}：${after == null ? '没发' : `停下 ${after} 秒发`}${acts ? '，做了事' : ''}「${box}」`);
}
const Q = '昨天的留存有多少', one = [[1, Q]], ans = (ms, send, more) => () => ({ms, send, ...more});
await run('模型 1 秒答：说完了', {say: one, stop: 1.5, model: ans(1000, 'countdown'), want: r => r.after <= 3.6 && r.after >= 3});
await run('模型 2.5 秒答：不另加时间', {say: one, stop: 1.5, model: ans(2500, 'countdown'), want: r => r.after <= 3.8});
await run('模型 6 秒才答：等它改完再发', {say: one, stop: 1.5, model: ans(6000, 'countdown', {clean: '昨天的关卡有多少'}), want: r => r.after >= 6 && r.after <= 7.4 && r.box.includes('关卡')});
await run('第一次卡住时又说了话：没给模型看过的不发', {say: [[1, Q, 1.5], [4, Q + '按天列出来']], stop: 4.5, model: k => k ? {ms: 1500, send: 'countdown', clean: '改好了的'} : {ms: 9000, fail: true}, want: r => r.box === '改好了的' && r.after >= 6});
await run('字在圈快转完时才改好：多留一会', {say: one, stop: 1.5, model: ans(2800, 'countdown', {clean: '昨天的关卡有多少'}), want: r => r.after >= 3.8 && r.after <= 4.2 && r.box.includes('关卡')});
await run('拿不准：多等 1 秒', {say: one, stop: 1.5, model: ans(1000, 'slow'), want: r => r.after >= 4.2 && r.after <= 4.7});
await run('像没说完：圈收掉，等 4 秒再转', {say: one, stop: 1.5, model: ans(1000, 'wait'), want: r => r.after >= 6.8 && r.after <= 7.4});
await run('说了先别发：不发', {say: one, stop: 1.5, model: ans(1000, 'hold'), want: r => r.after == null});
await run('以「然后」结尾：不提前转圈', {say: [[1, Q + '然后']], stop: 1.5, model: ans(19000, 'wait'), want: r => r.after == null && !r.ringed});
await run('是指令：做事，不发', {say: [[1, '看一下用量还剩多少']], stop: 1.5, model: ans(1500, 'wait', {clean: '', act: {do: 'run', id: '用量', src: '看一下用量还剩多少'}}), want: r => r.after == null && r.acts === 1});
await run('转圈时又接着说：重新算', {say: [[1, Q], [3.5, Q + '按天列出来']], stop: 4, model: ans(1000, 'countdown'), want: r => r.after >= 3 && r.after <= 3.7 && r.box.includes('列出来')});
await run('判断还没回来就点了先别发：不发', {say: one, stop: 1.5, press: 3, model: ans(2500, 'countdown'), want: r => r.after == null});
await run('松手：马上转圈', {say: one, stop: 1.5, release: 1.6, model: ans(1500, 'countdown'), want: r => r.after <= 2.8});
await run('单独一句「发了」：马上发', {say: [[1, Q, 1.5], [4, Q + '发了']], stop: 4.3, model: ans(3000, 'wait'), want: r => r.after <= 0.8 && r.box === Q});
await run('答不上来两次：不发，字留着', {say: one, stop: 1.5, model: ans(300, '', {fail: true}), want: r => r.after == null && r.box === Q});
await run('答不上来，但你说了「发了」：照发', {say: [[1, Q, 1.5], [6, Q + '发了']], stop: 6.3, model: ans(300, '', {fail: true}), want: r => r.after <= 0.8 && r.box === Q});
await run('说着话时问的，停下才答回来：直接用', {say: [[1, '帮我把昨天的留存按关卡列出来看看'], [2, '帮我把昨天的留存按关卡列出来看看哪几关掉得多']], stop: 2.3, model: k => k ? {ms: 9000, send: 'countdown'} : {ms: 2000, send: 'countdown'}, want: r => r.after <= 3.8});
const fixTo = (ms, f) => (k, x) => ({ms, res: {text: f(x.text)}}), LONG = [[1, '看一下昨天的留村'], [2, '看一下昨天的留村按关卡'], [3, '看一下昨天的留村按关卡列出来']];
await run('边说边改：还在说就改好了', {say: LONG, stop: 3.5, live: fixTo(800, t => t.replace('留村', '留存')), model: ans(1000, 'countdown', {clean: '看一下昨天的留存按关卡列出来'}), want: r => r.shown.some(([t, s]) => t < 3 && s.startsWith('看一下昨天的留存')) && !r.shown.some(([t, s]) => t > 2.5 && s.includes('留村')) && r.after <= 3.8});
await run('边说边改没起好：等着，不算坏了', {say: LONG, stop: 3.5, live: (k, x) => k < 3 ? {ms: 50, res: 'wait'} : {ms: 500, res: {text: x.text.replace('留村', '留存')}}, model: ans(9000, 'countdown'), want: r => r.shown.some(([t, s]) => t < 5 && s.includes('留存'))});
await run('说「都擦掉」：马上清空，不发', {say: [[1, Q, 1.5], [3, Q + '都擦掉都擦掉']], stop: 4, live: (k, x) => ({ms: 900, res: x.text.includes('擦掉') ? 'clear' : {text: x.text}}), model: ans(4500, 'countdown'), want: r => r.after == null && r.box === '' && r.acts === 1 && r.shown.at(-1)[0] <= 4.6});
await run('说「都擦掉」的结果回来前又说了别的：不清', {say: [[1, Q + '都擦掉'], [1.5, Q + '都擦掉的那种按钮再看一下']], stop: 2, live: (k, x) => ({ms: 900, res: k ? {text: x.text} : 'clear'}), model: ans(1500, 'countdown'), want: r => r.after != null && r.box.startsWith(Q)});
await run('「都擦掉」后面刚多出一个字：不清', {say: [[1, Q + '都擦掉'], [1.5, Q + '都擦掉的'], [2.2, Q + '都擦掉的那种按钮再看一下']], stop: 3, live: (k, x) => ({ms: 900, res: x.text.endsWith('都擦掉') ? 'clear' : {text: x.text}}), model: ans(1500, 'countdown'), want: r => r.after != null && r.box.startsWith(Q) && !r.acts});
await run('旁边人的话写上去又去掉：不影响发', {say: [[1, Q, 1.5], [2.5, Q + '你今天吃什么'], [3, Q]], stop: 3, live: fixTo(500, t => t), model: ans(1000, 'countdown'), want: r => r.after != null && r.after <= 3 && r.box === Q});
await run('中间插进来的别人的话去掉：后面的字还在', {say: [[1, '看一下留存'], [2, '看一下留存你吃了吗'], [3, '看一下留存你吃了吗按天列'], [3.2, '看一下留存按天列']], stop: 3.5, live: fixTo(700, t => t), model: (k, d) => ({ms: 1000, send: 'countdown', clean: d}), want: r => r.after != null && r.box === '看一下留存按天列'});
process.exit(bad ? 1 : 0);
