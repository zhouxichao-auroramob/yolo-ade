// 组件在页面这边的算法：和后端、手机用同一份样例（crates/yade-core/tests/blocks_cases.json）。node tools/blocks_test.mjs
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
const at = p => new URL(p, import.meta.url), bad = [];
const ctx = vm.createContext({document: {addEventListener() {}}, ResizeObserver: class { observe() {} }, LANG: 'zh', _t: x => x, icon: () => '', console});
vm.runInContext(readFileSync(at('../app/ui/blocks.js'), 'utf8') + '\nglobalThis.ADE = ADE;', ctx);
const {ADE} = ctx, eq = (name, got, want) => JSON.stringify(got) === JSON.stringify(want) || bad.push(`${name}\n  得到 ${JSON.stringify(got)}\n  应是 ${JSON.stringify(want)}`);

for (const c of JSON.parse(readFileSync(at('../crates/yade-core/tests/blocks_cases.json'), 'utf8'))) {
  for (const b of c.ade) {
    const src = c.text.split(/```ade\n/)[1]?.split(/\n```/)[0] ?? '';
    eq(`${c.name}：原文的记号`, ADE.hash(src), b.key.split('-').at(-1));
    const st = ADE.fresh(b);
    eq(`${c.name}：默认发什么`, b.send ? ADE.fill(b, st, b.send) : null, c.say);
    for (const p of b.parts) for (const x of p.items ?? []) if (x.val?.expr) eq(`${c.name}：${x.label}`, ADE.calc(b, st, x.val.expr), 1.5);
  }
}
{ // 改过、排过序、逐条给了意见
  const b = {parts: [{t: 'review', id: 'r', title: '看', items: [{label: '甲'}, {label: '乙'}]}, {t: 'rank', id: 'k', title: '排', items: [{label: '一'}, {label: '二'}]}, {t: 'form', fields: [{name: '占比', kind: 'range', val: '5', unit: '%'}, {name: 'Note', kind: 'text', val: ''}]}]}, st = ADE.fresh(b);
  eq('没审完不能发', ADE.value(b, st, 'r'), null);
  st.review.r = [{v: 'y', note: ''}, {v: 'n', note: ' 太慢 '}]; st.rank.k = [1, 0];
  eq('意见', ADE.value(b, st, 'r'), '甲：同意；乙：不同意（太慢）');
  eq('排序', ADE.value(b, st, 'k'), '1. 二，2. 一');
  eq('百分号', ADE.value(b, st, '占比'), '5%');
  eq('没填', ADE.value(b, st, 'Note'), 'blank');
  st.form.占比 = ''; eq('数字清空了不能发', ADE.value(b, st, '占比'), null);
}
for (const [t, v] of [['1,204', 1204], ['$3.2', 3.2], ['70%', 70], ['3 分 20 秒', 200000], ['850ms', 850], ['1.2 万', 12000], ['-4', -4], ['12 MB', 12e6], ['3 次', 3], ['v1.2.3', NaN], ['2026-12-28', NaN], ['', NaN], ['登录', NaN]]) eq(`读数 ${t}`, String(ADE.amount(t)), String(v));
console.log(bad.length ? bad.join('\n') + `\n${bad.length} 处不对` : '✓ 组件的算法都对'); process.exit(bad.length ? 1 : 0);
