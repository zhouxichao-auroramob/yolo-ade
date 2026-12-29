// 「帮我提问」：不熟悉的领域说不专业，先随便写，点一下整理成懂行的问法——先别动手，说清楚要什么、内行怎么做、怎么验收。
// 只在本机套好文字放进输入框，不另外调 AI：不用等，发之前看得到、能改，也能恢复成原来写的。
const EXPERT = [
  ['how', '专家会怎么做', '给出 2～3 种专业做法和验收标准，你选了再动手',
    '先不要动手。我对这块不熟，上面说得可能不专业。请先以这个领域专家的角度回答：\n1. 我想要的是什么：用行业里的说法重新描述，每个术语用一句大白话解释。\n2. 专家通常怎么解决：给 2～3 种做法，说清区别、代价和适用情况，推荐一种。\n3. 怎么验收：列出能看到或能测量的标准。\n会影响做法的疑问一起问我。等我选了再开始。'],
  ['term', '换成专业说法', '把大白话换成行业术语，你确认没理解错再做',
    '先不要动手。我不知道这些在行业里怎么说，请先帮我把话说准：\n1. 列出我说的每一点对应的专业术语，各用一句大白话解释，有几种可能的都列出来让我选。\n2. 用这些术语把我的要求重写成一段完整、准确的描述，我没说到但必须定下来的，给出建议值。\n等我确认没有理解错，再按这段描述做。'],
  ['show', '先看样例再选', '做几个能直接看的样例，适合界面风格和动效',
    '我说不清想要的样子，看到了才知道。先不要改正式的代码：\n1. 做 3～4 个差别明显的样例，放在同一个本地网页里，能直接看、能操作，动效要能重复播放。\n2. 每个样例标上名字、行业里叫什么、适合什么情况，以及关键参数（颜色、字号、间距、时长、缓动曲线）。\n3. 说明你推荐哪个、为什么。\n我选定或说出想怎么调整后，再改到正式的代码里。'],
  ['check', '先定验收标准', '先说好怎样才算做好，做完逐条核对',
    '先不要动手。我不知道怎样才算做好，请先定验收标准：\n1. 按行业里的通行要求，列出必须达到的几条，每条都要能看到或能测量，写明具体数值和检查方法。\n2. 标出哪些是必须的，哪些是锦上添花，常见的坑有哪些。\n等我确认后再做。做完逐条核对，给出实际结果，没达到的直接说明。'],
];
const EXPERT_BLANK = '（在这里用大白话写你想要的）';
const expertMade = new Map();   // 整理后的整段 → 你原来写的：再选一种时从原话重新整理，也能恢复
const expertText = (kind, raw) => `${raw.trim() || _t(EXPERT_BLANK)}\n\n${_t(EXPERT.find(x => x[0] === kind)[3])}`;
const expertBtn = to => `<button class="micbtn exbtn" data-expert="${to}" aria-haspopup="menu" data-tip="${_t('帮我提问')}" data-tip-sub="${_t('遇到不熟悉的领域，先用大白话写下来，点这里整理成专业的提问')}">${icon('expert')}</button>`;
function expertPut(ta, text) {
  ta.value = text; ta.focus();
  const at = text.indexOf(_t(EXPERT_BLANK));
  if (at >= 0) ta.setSelectionRange(at, at + _t(EXPERT_BLANK).length); else ta.setSelectionRange(text.length, text.length);
  ta.dispatchEvent(new Event('input', {bubbles: true}));
  ta.scrollTop = 0;
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-expert]'); if (!b) return;
  e.stopImmediatePropagation();   // 不让「点别处关菜单」把刚打开的这个关掉；之后点别处、按 Esc 关都走那一套
  const was = document.querySelector('.menu'), mine = was?.classList.contains('exmenu'); was?.remove(); if (mine) return;
  const ta = document.getElementById(b.dataset.expert); if (!ta) return;
  const raw = expertMade.get(ta.value), r = b.getBoundingClientRect(), m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu trmenu exmenu'});
  m.innerHTML = `<div class="mhead">${_t('帮我提问')}</div>${EXPERT.map(([k, name, sub, ask]) => `<button data-expert-kind="${k}" data-tip="${esc(_t('会加上这段话，发送前可以修改') + '\n\n' + _t(ask))}"><span class="trn"><b>${_t(name)}</b><em>${_t(sub)}</em></span></button>`).join('')}${raw != null ? `<div class="msep"></div><button data-expert-undo><span class="trn"><b>${_t('恢复我原来写的')}</b></span></button>` : ''}`;
  document.body.append(m);
  m.style.left = Math.max(8, Math.min(r.right - m.offsetWidth, innerWidth - m.offsetWidth - 8)) + 'px';
  m.style.top = Math.max(8, r.top - m.offsetHeight - 6) + 'px';
  m.addEventListener('click', ev => {
    const x = ev.target.closest('button'); if (!x) return;
    ev.stopPropagation(); hideTip(); m.remove();
    if ('expertUndo' in x.dataset) return expertPut(ta, raw);
    const src = raw ?? ta.value, text = expertText(x.dataset.expertKind, src);
    expertMade.set(text, src); expertPut(ta, text);
  });
});
