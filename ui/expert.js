// 「写成专业 prompt」：看最近的对话和这次写的，认出你真正要办的事，指出哪里没说清，写成一段行家会这样写的 prompt。
// 你定不了的地方给几个看得懂的方向点选。填进输入框，发之前看得到、能改；再点一下按钮恢复原文。
const askSwap = new Map();    // 哪个输入框 → {was: 原文, now: 换上去的}
let askPane = null;           // {ta, key, id, nudge, text, res, picks, not, busy, err, n}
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
    nb.dataset.nudge = n.at; nb.classList.add('nudge');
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
function askHtml(p) {
  const {res, picks} = p;
  const why = p.nudge ? `<p class="ax-why">${esc(nudgeWhy(p.nudge))}</p>` : '';
  const body = why + (p.err ? `<div class="ax-msg">${esc(p.err)}<button class="ghost" data-ax-again>${_t('重试')}</button></div>`
    : !res || p.busy ? `<div class="ax-msg"><i class="spin"></i>${_t('在看最近的对话，写成专业的 prompt…')}</div>`
    : `${res.goal ? `<p class="ax-say"><b>${_t('你要办的事')}</b>${esc(res.goal)}</p>` : ''}${res.names?.length ? `<div class="ax-names"><b>${_t('专业的叫法')}</b><dl>${res.names.map(x => `<dt>${esc(x.term)}</dt><dd>${esc(x.what)}</dd>`).join('')}</dl></div>` : ''}${res.issues?.length ? `<div class="ax-iss"><b>${_t('原来写的问题')}</b><ul>${res.issues.map(x => `<li>${esc(x)}</li>`).join('')}</ul></div>` : ''}<div class="ax-p">${esc(res.prompt)}</div>${res.ask.map((a, i) => `<div class="ax-q" role="radiogroup" aria-label="${esc(a.q)}"><b>${esc(a.q)}</b><div class="ax-o${(a.opts.length + a.look) % 3 ? '' : ' three'}">${a.opts.map((o, j) => `<button role="radio" aria-checked="${picks[i] === j}" data-ax="${i}:${j}"><span>${esc(o.see)}</span><small>${esc(o.term)}</small></button>`).join('')}${a.look ? `<button class="look" role="radio" aria-checked="${picks[i] === LOOK}" data-ax="${i}:${LOOK}"><span>${_t('看了才知道')}</span><small>${_t('每种做一个小样例给我选')}</small></button>` : ''}</div></div>`).join('')}`);
  const ready = res && !p.busy && !p.err;
  return `<header><b>${_t('写成专业 prompt')}</b>${ready ? `<button class="ibtn" data-ax-other data-tip="${res.ask.length ? _t('都不像，换一批') : _t('重新写一份')}">${icon('reset')}</button>` : ''}<button class="ibtn" data-ax-close data-tip="${_t('关闭')}" data-tip-sub="Esc">${icon('x')}</button></header><div class="ax-b">${body}</div>${ready ? `<footer><span>${res.ask.length ? _t('不选的由 AI 按最合适的定') : _t('填进去以后还能改，再点一下图标恢复原文')}</span><button class="primary sm" data-ax-use>${_t('填进输入框')}</button></footer>` : ''}`;
}
function askDraw() {
  const p = askPane; if (!p) return;
  let el = $('#askpane');
  if (!el) { el = document.createElement('div'); el.id = 'askpane'; el.setAttribute('role', 'dialog'); el.setAttribute('aria-label', _t('写成专业 prompt')); document.body.append(el); }
  const top = el.querySelector('.ax-b')?.scrollTop ?? 0;
  el.innerHTML = askHtml(p); el.querySelector('.ax-b').scrollTop = top;
  askPlace();
}
// 贴着输入框上边；换了任务、输入框没了就关掉。页面重画过的，按 id 找回同一个框
function askPlace() {
  const p = askPane, el = $('#askpane'); if (!p || !el) return;
  if (!p.ta.isConnected) { const t = document.getElementById(p.ta.id); if (t) p.ta = t; }
  if (!p.ta.isConnected || askKey(p.ta) !== p.key) return askClose();
  const r = (p.ta.closest('.composer') ?? p.ta).getBoundingClientRect(), up = r.top - 16, down = innerHeight - r.bottom - 16, above = up >= Math.min(360, down);
  if (!r.width) return askClose();
  el.style.width = Math.min(r.width, 720) + 'px'; el.style.left = r.left + 'px';
  el.style.maxHeight = Math.max(200, above ? up : down) + 'px';
  if (above) { el.style.top = 'auto'; el.style.bottom = innerHeight - r.top + 8 + 'px'; } else { el.style.bottom = 'auto'; el.style.top = r.bottom + 8 + 'px'; }
}
function askClose() { askPane = null; $('#askpane')?.remove(); }
async function askLoad() {
  const p = askPane, n = ++p.n;
  p.busy = true; p.err = ''; p.text = p.ta.value.trim(); askDraw();
  let res, err = '';
  try { res = await invoke('ask_help', {id: p.id, text: p.text, not: p.not}); } catch (e) { err = String(e); }
  if (askPane !== p || p.n !== n) return;   // 等的时候关了、又点了一次
  Object.assign(p, {busy: false, err, ...(res ? {res, picks: res.ask.map(() => null)} : {})});
  askDraw();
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
    // 任务里空着也行：按最近聊的写
    if (!ta.value.trim() && !id) { ta.focus(); return toast(_t('先写一句你想要的，再点这里')); }
    const nudge = ta.id === 'reply' ? nudgeOf(id) : null;
    if (nudge) { nudgeSeen.set(id, nudge.at); showNudge(); }
    askPane = {ta, key, id, nudge, text: ta.value, res: null, picks: [], not: [], busy: true, err: '', n: 0};
    return askLoad();
  }
  const p = askPane; if (!p || !e.target.closest?.('#askpane')) return;
  e.stopImmediatePropagation();   // 点完会重画，后面判断「点在外面」的会认错，把抽屉关了
  askPlace(); if (askPane !== p) return;   // 刚换了任务：别写进看不见的框里
  const o = e.target.closest('[data-ax]');
  if (o) { const [i, j] = o.dataset.ax.split(':').map(Number); p.picks[i] = p.picks[i] === j ? null : j; return o.parentElement.querySelectorAll('[data-ax]').forEach(b => b.setAttribute('aria-checked', b.dataset.ax === `${i}:${p.picks[i]}`)); }
  if (e.target.closest('[data-ax-close]')) return askClose();
  if (e.target.closest('[data-ax-again]')) return askLoad();
  if (e.target.closest('[data-ax-other]')) { p.not = [...p.not, ...p.res.ask.flatMap(a => a.opts.map(x => x.term))].slice(-24); return askLoad(); }
  if (e.target.closest('[data-ax-use]')) {
    const now = askText(p.res, p.picks), ta = p.ta;
    askSwap.set(p.key, {was: ta.value, now}); askClose(); askSet(ta, now);
  }
});
// 面板开着又改了原文：说法跟着重新整理，停笔一会儿再问
let askEdit;
document.addEventListener('input', e => {
  if (e.target !== askPane?.ta) return;
  clearTimeout(askEdit);
  if (!e.target.value.trim() && !askPane.id) return askClose();
  if (e.target.value.trim() === askPane.text.trim()) return;
  askPane.n++; askPane.busy = true; askPane.err = ''; askDraw();
  askEdit = setTimeout(() => askPane && askLoad(), 900);
});
// 鼠标停在按钮上就先把模型起好，点的时候少等几秒
let askWarm;
document.addEventListener('pointerover', e => { clearTimeout(askWarm); const b = e.target.closest?.('[data-expert]'); if (b) askWarm = setTimeout(() => invoke('ask_help_warm', {id: askTask(b.dataset.expert)}).catch(() => {}), 150); });
document.addEventListener('keydown', e => { if (e.key === 'Escape' && askPane && !composing(e)) { e.preventDefault(); e.stopPropagation(); const t = askPane.ta; askClose(); t.focus?.(); } }, true);
addEventListener('resize', askPlace);
setInterval(askPlace, 400);
