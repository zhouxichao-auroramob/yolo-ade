// 「帮我提问」：不熟悉的领域说不专业，先随便写，点一下在后面加上一段懂行的问法；再点一下拿掉。
// 只在本机套好文字放进输入框，不另外调 AI：不用等，发之前看得到、能改。
const EXPERT_ASK = '先不要动手：可以查资料、看代码和数据，但不要改任何正式的内容。我对这块不熟，上面说得可能不专业。请以这个领域专家的角度回答，开头先说结论和推荐：\n1. 我想要的是什么：用一句专业的说法确认你的理解；只解释我可能没见过的术语，我已经在用的不用解释。\n2. 专家通常怎么解决：给 2～3 种做法，说清区别、代价和适用情况，推荐一种。如果是界面、动效这类要看到才知道的，做成能直接看、能操作的样例放在一个本地网页里，不改正式的代码。\n3. 怎样才算做好：列出能看到或能测量的验收标准，写明具体数值和检查方法。\n会影响做法的疑问一起问我。等我选了再开始，做完按验收标准逐条核对，给出实际结果。';
const EXPERT_BLANK = '（在这里用大白话写你想要的）';
const expertBtn = to => `<button class="micbtn exbtn" data-expert="${to}" aria-label="${_t('帮我提问')}" data-tip="${_t('帮我提问：先用大白话写，点一下整理成专业的提问')}" data-tip-sub="${_t('让 AI 先说清做法和验收标准，你确认后再动手。再点一下恢复原文')}">${icon('expert')}</button>`;
// 加上 / 拿掉那段话；后面又接着写的也保留
function expertText(text) {
  const ask = '\n\n' + _t(EXPERT_ASK), blank = _t(EXPERT_BLANK);
  if (text.includes(ask)) { const raw = text.replace(ask, ''); return raw.startsWith(blank) ? raw.slice(blank.length).trimStart() : raw; }
  return (text.trim() || blank) + ask;
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-expert]'), ta = b && document.getElementById(b.dataset.expert); if (!ta) return;
  hideTip();
  const text = expertText(ta.value), blank = _t(EXPERT_BLANK);
  ta.focus(); ta.value = text;
  if (text.startsWith(blank)) ta.setSelectionRange(0, blank.length); else ta.setSelectionRange(text.length, text.length);
  ta.dispatchEvent(new Event('input', {bubbles: true}));
  ta.scrollTop = 0;
});
