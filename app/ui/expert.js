// 「写成专业 prompt」：看最近的对话和这次写的（空着就看最近说的几句），认出你真正要办的事，指出哪里没说清，写成一段行家会这样写的 prompt。
// 你定不了的地方给几个看得懂的方向点选。填进输入框，发之前看得到、能改；再点一下按钮恢复原文。
const askSwap = new Map();    // 哪个输入框 → {was: 原文, now: 换上去的}
let askPane = null;           // {ta, key, id, nudge, text, res, picks, not, busy, at: 几点开始写的, say: 没有要改的 / 没答上来的那句话, bad: 是没答上来, n}
const LOOK = -1;              // 选了「做成样例」
const expertBtn = to => `<button class="micbtn exbtn" data-expert="${to}" aria-label="${_t('写成专业 prompt')}" data-tip="${_t('写成专业 prompt')}" data-tip-sub="${_t('看最近的对话，找出哪里没说清，替你写成一段专业的 prompt。再点一下恢复原文')}">${icon('expert')}</button>`;
// 同一件事提了几次还没说清：图标呼吸亮，旁边写上行家的叫法，点了就用它写。点过、你又说了新的就收起来
const nudgeSeen = new Map();   // 任务 id → 点过的是哪次（几点说的那句）
const nudgeOf = id => { const n = S.detail?.conversation.id === id ? S.detail.nudge : null; return n && nudgeSeen.get(id) !== n.at && !pending[id]?.length ? n : null; };
const nudgeWhy = n => _t('「{0}」提了 {1} 次，还没说清要改成什么样', n.about, n.times);
function showNudge() {
  const b = $('[data-expert="reply"]'), n = nudgeOf(S.sel); if (!b || (b.dataset.nudge ?? '') === String(n?.at ?? '')) return;
  const el = document.createElement('div'); el.innerHTML = expertBtn('reply'); const nb = el.firstElementChild;
  if (n) {
    nb.dataset.nudge = n.at; nb.classList.add('nudge'); askWarm('reply');
    nb.dataset.tip = _t('换个问法：{0}', n.term);
    nb.dataset.tipSub = [nudgeWhy(n), n.what, _t('点一下，用专业的说法写成 prompt')].filter(Boolean).join('\n');
    nb.setAttribute('aria-label', nb.dataset.tip);
    nb.insertAdjacentHTML('beforeend', `<span>${esc(nb.dataset.tip)}</span>`);
  }
  b.replaceWith(nb);
}
const askTask = box => box === 'prompt' ? '' : S.sel ?? '';   // box：输入框的元素 id
const askKey = ta => ta.dataset.key || `${ta.id}:${askTask(ta.id)}`;

// 写好的 prompt，点选的结果接在后面
function askText(res, picks) {
  const lines = [];
  let left = false;
  res.ask.forEach((a, i) => {
    const p = picks[i], o = a.opts[p];
    if (o) lines.push(`- ${a.q}${_t('：')}${o.term}${_t('（{0}）', o.see)}`);
    else if (p === LOOK) lines.push(`- ${a.q}${_t('：')}${_t('还没定，先把这几种各做一个能直接看的小样例，放在一个本地网页里让我选，选好再改正式的内容：{0}', a.opts.map(x => x.term).join(_t('；')))}`);
    else left = true;
  });
  if (left) lines.push(_t('- 其他没提到的，你按最合适的定，开头用一句话告诉我怎么定的。'));
  return [res.prompt, lines.join('\n')].filter(Boolean).join('\n\n');
}
// 三种样子同一块地方、同一个抬头：正在写 → 写好的 / 一句话（没有要改的、没答上来）
function askHtml(p) {
  const {res, picks, nudge} = p;
  const say = p.busy ? (res ? _t('正在重写…') : p.text ? _t('正在看最近的对话，把你写的改写成专业 prompt…') : _t('正在看你最近说的几句，挑没说清的改写…')) : p.say || res?.goal || '';
  const again = p.busy ? '' : p.bad ? _t('再试一次') : !res ? '' : res.ask.length ? _t('都不像，换一批') : _t('重新写一份');
  const head = `<header class="${p.bad ? 'bad' : ''}"><i>${p.busy ? '<u></u>' : icon(p.bad ? 'alert' : 'expert')}</i><b>${_t('专业 prompt')}</b><span role="status">${esc(say)}</span>${p.busy ? '<time></time>' : ''}${again ? `<button class="ibtn" data-ax-other data-tip="${again}">${icon('reset')}</button>` : ''}<button class="ibtn" data-ax-close data-tip="${p.busy ? _t('取消') : _t('收起')}" data-tip-sub="Esc">${icon('x')}</button></header>`;
  if (!res) return head;
  const names = res.names?.length ? `<dl class="ax-names">${res.names.map(x => `<div><dt>${esc(x.term)}</dt><dd>${esc(x.what)}</dd></div>`).join('')}</dl>` : '';
  const gap = nudge ? nudgeWhy(nudge) : res.issues?.length ? _t('原来没说清：{0}', res.issues.join(_t('；'))) : '';
  const asks = res.ask.map((a, i) => `<div class="ax-q" role="radiogroup" aria-label="${esc(a.q)}"><b>${esc(a.q)}</b><div class="ax-o${(a.opts.length + a.look) % 3 ? '' : ' three'}">${a.opts.map((o, j) => `<button role="radio" aria-checked="${picks[i] === j}" data-ax="${i}:${j}"><span>${esc(o.see)}</span><small>${esc(o.term)}</small></button>`).join('')}${a.look ? `<button class="look" role="radio" aria-checked="${picks[i] === LOOK}" data-ax="${i}:${LOOK}"><span>${_t('看了才知道')}</span><small>${_t('每种做一个小样例给我选')}</small></button>` : ''}</div></div>`).join('');
  const from = res.from ? `<div class="ax-from">${_t('根据你最近说的：')}<q>${userBubble(res.from)}</q></div>` : '';
  return `${head}<div class="ax-b">${from}${names}<div class="ax-p">${esc(res.prompt)}</div>${asks}</div><footer><span>${esc(gap)}</span><button class="primary sm" data-ax-use data-tip="${_t('填进去以后还能改，再点一下图标恢复原文')}">${_t('填进输入框')}</button></footer>`;
}
const askBox = p => p.ta.closest('.composer');
// 就长在输入框里、文字上面
function askDraw() {
  const p = askPane, box = p && askBox(p); if (!box) return;
  let el = $('#askpane');
  if (!el) { el = document.createElement('div'); el.id = 'askpane'; el.setAttribute('role', 'region'); el.setAttribute('aria-label', _t('写成专业 prompt')); }
  const top = el.querySelector('.ax-b')?.scrollTop ?? 0;
  el.innerHTML = askHtml(p); el.classList.toggle('busy', p.busy);
  if (el.parentElement !== box) box.prepend(el);
  if (p.res) el.querySelector('.ax-b').scrollTop = top;
  askTick(); follow();
}
// 等了几秒，看得出没卡住
function askTick() { const t = $('#askpane time'), s = askPane ? Math.floor((Date.now() - askPane.at) / 1000) : 0; if (t && s) t.textContent = _t('{0} 秒', s); }
// 页面重画过：按 id 找回同一个框，再放进去；换了任务、输入框没了就收起
function askPlace() {
  const p = askPane; if (!p) return;
  if (!p.ta.isConnected) { const t = document.getElementById(p.ta.id); if (t) p.ta = t; }
  if (!p.ta.isConnected || askKey(p.ta) !== p.key || !p.ta.offsetWidth) return askClose();
  if ($('#askpane')?.parentElement !== askBox(p)) askDraw(); else askTick();
}
function askClose() { askPane = null; $('#askpane')?.remove(); }
// 还没答完就收起、又点了一次，字没变：接着等那一次，不排队再问一遍
let askGoing = null;
function askRun(q) {
  const sig = JSON.stringify(q);
  if (askGoing?.sig !== sig) { const g = askGoing = {sig, run: invoke('ask_help', q)}, end = () => { if (askGoing === g) askGoing = null; }; g.run.then(end, end); }
  return askGoing.run;
}
async function askLoad() {
  const p = askPane, n = ++p.n; localStorage.askUsed = Date.now();
  Object.assign(p, {busy: true, at: Date.now(), say: '', bad: false, text: p.ta.value.trim()}); askDraw();
  let res, err = '';
  try { res = await askRun({id: p.id, text: p.text, not: p.not}); } catch (e) { err = String(e); }
  if (askPane !== p || p.n !== n) return;   // 等的时候收起了、又点了一次
  p.busy = false;
  if (res && !res.fine) Object.assign(p, {res, picks: res.ask.map(() => null)});
  // 已经展开着一份的留着，只在抬头说一句
  else Object.assign(p, {bad: !!err, say: err || (p.text ? _t('已经说清楚了，不用改') : _t('最近说的都清楚，不用改写。想改哪句，写在输入框里再点'))});
  askDraw();
  if (p.say && !p.bad && !p.res) setTimeout(() => { if (askPane === p && p.n === n) askClose(); }, 6000);
}
const askSet = (ta, v) => { ta.focus(); ta.value = v; ta.setSelectionRange(v.length, v.length); ta.dispatchEvent(new Event('input', {bubbles: true})); };
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-expert]');
  if (b) {
    const ta = document.getElementById(b.dataset.expert); if (!ta) return;
    hideTip();
    const key = askKey(ta), last = askSwap.get(key), id = askTask(ta.id);
    if (askPane?.key === key) return askClose();
    if (last && ta.value === last.now) { askSwap.delete(key); return askSet(ta, last.was); }
    // 任务里空着也行：从最近说的几句里挑没说清的
    if (!ta.value.trim() && !id) { ta.focus(); return toast(_t('先写一句你想要的，再点这里')); }
    const nudge = ta.id === 'reply' ? nudgeOf(id) : null;
    if (nudge) { nudgeSeen.set(id, nudge.at); showNudge(); }
    askPane = {ta, key, id, nudge, res: null, picks: [], not: [], n: 0};
    return askLoad();
  }
  const p = askPane; if (!p || !e.target.closest?.('#askpane')) return;
  e.stopImmediatePropagation();   // 点完会重画，后面判断「点在外面」的会认错，把抽屉关了
  askPlace(); if (askPane !== p) return;   // 刚换了任务：别写进看不见的框里
  const o = e.target.closest('[data-ax]');
  if (o) { const [i, j] = o.dataset.ax.split(':').map(Number); p.picks[i] = p.picks[i] === j ? null : j; return o.parentElement.querySelectorAll('[data-ax]').forEach(b => b.setAttribute('aria-checked', b.dataset.ax === `${i}:${p.picks[i]}`)); }
  if (e.target.closest('[data-ax-close]')) return askClose();
  if (e.target.closest('[data-ax-other]')) { p.not = [...p.not, ...(p.bad ? [] : p.res.ask).flatMap(a => a.opts.map(x => x.term))].slice(-24); return askLoad(); }
  if (e.target.closest('[data-ax-use]')) {
    const now = askText(p.res, p.picks), ta = p.ta;
    askSwap.set(p.key, {was: ta.value, now}); askClose(); askSet(ta, now);
  }
});
// 自己接着写了：收起，不打扰
document.addEventListener('input', e => {
  if (e.target === askPane?.ta) askClose();
  if (askOften() && document.querySelector(`[data-expert="${CSS.escape(e.target.id || '-')}"]`)) askWarm(e.target.id);
});
// 模型起一次要好几秒：鼠标碰到按钮、图标亮了就先起好；这几天用过这个按钮的，开始写字就起
const askWarmed = new Map();   // 任务 → 上次叫它起来是几点；后台十几分钟没用会关掉
function askWarm(box) {
  const id = askTask(box); if (Date.now() - (askWarmed.get(id) ?? 0) < 600_000) return;
  askWarmed.set(id, Date.now()); T.core.invoke('ask_help_warm', {id}).catch(() => {});
}
const askOften = () => Date.now() - (localStorage.askUsed ?? 0) < 3 * 86400_000;
document.addEventListener('pointerover', e => { const b = e.target.closest?.('[data-expert]'); if (b) askWarm(b.dataset.expert); });
document.addEventListener('keydown', e => { if (e.key === 'Escape' && askPane && !composing(e)) { e.preventDefault(); e.stopPropagation(); const t = askPane.ta; askClose(); t.focus?.(); } }, true);
setInterval(askPlace, 400);
