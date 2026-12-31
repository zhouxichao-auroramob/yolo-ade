// ---------- 语音助手的眼和手：把画面上能点、能填的都列出来编上号，再照编号去点、去填 ----------
// 不挑按钮、不写死有哪些功能：页面上加了新按钮，它自然就看得见、点得到
const Hands = (() => {
  const clean = s => (s ?? '').replace(/\s+/g, ' ').trim();
  const cut = (s, n) => s.length > n ? s.slice(0, n) + '…' : s;
  const CTRL = 'button,a[href],a[data-url],a[data-file],input,textarea,select,summary,[role="button"],[role="switch"],[role="tab"],[contenteditable="true"],[data-open],[data-project],[data-pk-slider]';
  // 每块地方：名字、在哪、only 只列眼前看得见的（长列表和对话，其余要滚动）、最多列多少
  const AREAS = [
    ['弹窗', '#modal'], ['菜单', '.menu'], ['选择器', '#pick'], ['面板', '#pop'], ['右边打开的文件', '#fileview', 40, true],
    ['要你处理的', '#menucard'], ['要你处理的', '#todocard'], ['右上角和标签栏', '#tabs'], ['输入框和它下面一排', '#resume'], ['终端栏', '#drawer .dbar', 20],
    ['左栏', '#rail'], ['任务列表', '#items', 24, true], ['对话', '#body', 40, true], ['别处', 'body', 30, true],
  ];
  let refs = new Map();
  const shown = el => { const r = el.getBoundingClientRect(); return r.width > 3 && r.height > 3 && getComputedStyle(el).visibility !== 'hidden'; };
  const inView = (el, box) => { const r = el.getBoundingClientRect(); return r.bottom > Math.max(0, box.top) && r.top < Math.min(innerHeight, box.bottom) && r.right > Math.max(0, box.left) && r.left < Math.min(innerWidth, box.right); };
  // 不是按钮、但鼠标放上去是小手的也算（只取最外面那层）
  const pointer = el => getComputedStyle(el).cursor === 'pointer' && !(el.parentElement && getComputedStyle(el.parentElement).cursor === 'pointer') && !el.closest('label');
  const isField = el => el.matches('textarea,select,[contenteditable="true"],[data-pk-slider]') || (el.matches('input') && !/^(button|submit|checkbox|radio|file)$/.test(el.type));
  const levels = () => { try { return specInfo(specTarget(pk.key)).efforts; } catch { return []; } };

  function name(el) {
    if (el.matches('[data-pk-slider]')) return _t('力度滑杆');
    const tip = clean(el.dataset.tip || el.getAttribute('aria-label') || el.title);
    const lab = isField(el) || el.matches('input') ? clean(el.closest('label')?.textContent || (el.id && document.querySelector(`label[for="${CSS.escape(el.id)}"]`)?.textContent) || el.placeholder) : clean(el.innerText ?? el.textContent);
    if (!lab && !tip && isField(el)) return cut(near(el, ''), 26) || _t('输入框');
    return lab && tip && !tip.includes(lab) && !lab.includes(tip) ? `${cut(lab, 60)}（${cut(tip, 50)}）` : cut(lab.length >= tip.length || !tip ? lab : tip, 70);
  }
  function state(el) {
    const s = [];
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') s.push('灰');
    if (el.getAttribute('aria-checked') === 'true' || el.checked || el.matches('.on,.sel,.active,[aria-selected="true"]')) s.push('开');
    if (el.matches('summary') && el.parentElement?.open) s.push('已展开');
    if (el.matches('[data-pk-slider]')) s.push(`可选 ${levels().map(effortCN).join('/')}，现在 ${effortCN(specInfo(specTarget(pk.key)).eff ?? '') || '默认'}`);
    else if (el.matches('select')) s.push(`可选 ${[...el.options].slice(0, 20).map(o => clean(o.textContent)).join('/')}，现在 ${clean(el.selectedOptions[0]?.textContent)}`);
    else if (isField(el)) s.push(el.type === 'password' ? '密码框' : `框里：${cut(clean(el.value ?? el.textContent), 60) || '空'}`);
    return s.length ? '·' + s.join('·') : '';
  }
  // 名字一样的（每条消息都有「复制」）：带上它挨着的字，好分清是哪一个
  function near(el, own) {
    for (let p = el.parentElement, i = 0; p && i < 6 && p !== document.body; p = p.parentElement, i++) {
      const t = clean(p.innerText); if (t.length > own.length + 3) return cut(t.replace(own, '').trim(), 26);
    }
    return '';
  }
  function look() {
    refs = new Map();
    const seen = new Set(), out = []; let n = 0;
    const modal = document.querySelector('#modal:not([hidden])');
    for (const [title, sel, max = 90, only] of AREAS) {
      if (modal && !['弹窗', '菜单', '选择器'].includes(title)) continue;      // 弹窗盖着，后面的点不到
      const got = [];
      for (const root of document.querySelectorAll(sel)) {
        if (!root.getClientRects().length) continue;
        const box = only ? root.getBoundingClientRect() : null;
        for (const el of root.querySelectorAll('*')) {
          if (seen.has(el) || el.closest('#pilot,.xterm,#tip,.toast')) continue;
          if (box && !inView(el, box)) continue;
          if (!shown(el) || !(el.matches(CTRL) || pointer(el))) continue;
          seen.add(el); got.push([el, name(el)]);
        }
      }
      const list = got.filter(x => x[1]), count = {};
      list.forEach(x => { count[x[1]] = (count[x[1]] ?? 0) + 1; });
      const words = ['弹窗', '面板'].includes(title) ? cut(clean(document.querySelector(sel)?.innerText), 700) : '';
      if (!list.length && !words) continue;
      out.push(`【${title}】${words}`);
      for (const [el, nm] of list.slice(0, max)) {
        const id = 'e' + ++n; refs.set(id, {el, nm, sel});
        out.push(`${id} ${isField(el) ? '填' : '点'}「${nm}」${state(el)}${count[nm] > 1 ? `（挨着：${near(el, nm)}）` : ''}`);
      }
      if (list.length > max) out.push(`（还有 ${list.length - max} 个没列）`);
    }
    return out.join('\n');
  }
  // 想的那一两秒里页面可能重画过：按名字找回同一个
  function get(id) {
    const r = refs.get(id); if (!r) return null;
    if (r.el.isConnected) return r.el;
    const same = [...document.querySelectorAll(r.sel)].flatMap(x => [...x.querySelectorAll('*')]).filter(el => shown(el) && (el.matches(CTRL) || pointer(el)) && name(el) === r.nm);
    return same.length === 1 ? r.el = same[0] : null;
  }
  const at = el => { const r = el.getBoundingClientRect(); return {clientX: r.left + r.width / 2, clientY: r.top + r.height / 2}; };
  function flash(el) {
    const r = el.getBoundingClientRect(), d = Object.assign(document.createElement('div'), {className: 'pilot-hit'});
    d.style.cssText = `left:${r.left - 3}px;top:${r.top - 3}px;width:${r.width + 6}px;height:${r.height + 6}px`;
    document.body.append(d); setTimeout(() => d.remove(), 700);
  }
  function show(el) { const r = el.getBoundingClientRect(); if (r.top < 0 || r.bottom > innerHeight) { upAt = Date.now(); el.scrollIntoView({block: 'center'}); } flash(el); }
  function click(el) {
    if (el.disabled) throw new Error(`「${name(el)}」${_t('现在点不了')}`);
    show(el); if (isField(el)) el.focus(); el.click();
  }
  function menu(el) { show(el); el.dispatchEvent(new MouseEvent('contextmenu', {bubbles: true, cancelable: true, ...at(el)})); }
  function fill(el, text, enter) {
    show(el);
    if (el.matches('[data-pk-slider]')) {
      const l = levels(), i = l.findIndex(x => x === text || effortCN(x) === text), r = el.getBoundingClientRect();
      if (i < 0) throw new Error(`${_t('没有这一档')}「${text}」`);
      return setEffortAt(r.left + r.width * i / Math.max(1, l.length - 1));
    }
    if (el.matches('select')) {
      const o = [...el.options].find(x => clean(x.textContent) === text || x.value === text) ?? [...el.options].find(x => clean(x.textContent).includes(text));
      if (!o) throw new Error(`${_t('没有这一项')}「${text}」`);
      el.value = o.value;
    } else if (!isField(el)) throw new Error(`「${name(el)}」${_t('不能填字')}`);
    else { el.focus(); if ('value' in el) el.value = text; else el.textContent = text; }
    el.dispatchEvent(new Event('input', {bubbles: true}));
    if (enter) el.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', code: 'Enter', bubbles: true, cancelable: true}));
    if (el.isConnected) el.dispatchEvent(new Event('change', {bubbles: true}));
  }
  const PLACES = {body: '#body', list: '#list', pop: '#modal:not([hidden]),#pop:not([hidden])', file: '#fileview'};
  function scroll(id, dir) {
    const from = PLACES[id] ? document.querySelector(PLACES[id]) : get(id) ?? document.querySelector('#body');
    const can = e => e.scrollHeight > e.clientHeight + 4 && /auto|scroll/.test(getComputedStyle(e).overflowY);
    let el = from; while (el && !can(el)) el = el.parentElement;
    el ??= from && [...from.querySelectorAll('*')].find(can);
    if (!el) throw new Error(_t('这里不用滚动'));
    const was = el.scrollTop, h = el.clientHeight * .8;
    if (dir === 'up' || dir === 'top') upAt = Date.now();
    el.scrollTop = {up: was - h, down: was + h, top: 0, bottom: el.scrollHeight}[dir] ?? was + h;
    return el.scrollTop === was ? _t('已经到头了') : _t('滚动了');
  }
  function point(text) {
    const [x, y] = text.split(/[,，\s]+/).map(Number);
    if (!(x >= 0 && x <= 1000 && y >= 0 && y <= 1000)) throw new Error(_t('位置不对'));
    const el = document.elementFromPoint(x / 1000 * innerWidth, y / 1000 * innerHeight);
    return el?.closest(CTRL) ?? el;
  }
  function read(id) {
    if (id === 'terminal') {
      const t = terms.get(drawerS)?.term ?? terms.get(drawerA)?.term, b = t?.buffer?.active;
      if (!b || $('#drawer').hidden) throw new Error(_t('终端没开着'));
      const l = []; for (let i = Math.max(0, b.length - 80); i < b.length; i++) l.push(b.getLine(i)?.translateToString(true) ?? '');
      return l.join('\n').trim().slice(-3500);
    }
    const el = PLACES[id] ? document.querySelector(PLACES[id]) : get(id);
    if (!el || !el.getClientRects().length) throw new Error(_t('这里没有东西'));
    if (id !== 'body') return cut((el.innerText ?? '').trim(), 4000);
    // 对话很长：只要眼前这一屏
    const box = el.getBoundingClientRect(), out = [];
    for (const m of el.querySelectorAll('.msg')) if (inView(m, box)) out.push(m.innerText.trim());
    return cut(out.join('\n\n') || el.innerText.trim(), 4000);
  }
  // 等画面不动了再看：250 毫秒没变化就算好，最多等 1.5 秒
  const settle = () => new Promise(done => {
    let t = setTimeout(end, 250); const max = setTimeout(end, 1500);
    const ob = new MutationObserver(l => { if (l.some(m => !m.target.closest?.('#pilot,.xterm,.pilot-hit'))) { clearTimeout(t); t = setTimeout(end, 250); } });
    ob.observe(document.body, {childList: true, subtree: true, attributes: true, attributeFilter: ['hidden', 'class']});
    function end() { ob.disconnect(); clearTimeout(t); clearTimeout(max); done(); }
  });

  // ---- 点之前要不要先问一声：看的是按钮本身，不听模型的 ----
  const RISK = /删|移除|清空|清掉|重置|退出登录|停止|停掉|打断|结束|卸载|丢弃|撤销|批准|同意|允许|授权|上线|发布|重启|安装|兑换|领取|remove|delete|clear|reset|discard|stop|interrupt|quit|approve|allow|publish|deploy|restart|install|redeem|claim/i;
  const RISKY = /^data-(.*-)?(del|remove|purge|stop|reset|upd-go|perm|key-press|rc-send|rc-ok|rc-ans|rc-force)(-|$)/;
  const SENDS = '[data-ask],[data-ask-submit],[data-send],#sendbtn,[data-quick],[data-sug],[data-tsend],[data-start],[data-create],[data-hand],[data-review-go],[data-task-act],[data-bang],.runbang';
  // 点了只是换个地方看：名字里带「删除」「上线」的任务、标签不算
  const GOES = '[data-open],[data-pop],[data-project],[data-tick],[data-pick],[data-pk-reset],[data-pk-slider],[data-close-modal],summary';
  function level(el) {
    const b = el.closest?.(CTRL) ?? el;
    // CLI 在问要不要批准：一定先问
    if (b.closest('#menucard') && shownMenu) return 'confirm';
    if (b.matches(GOES)) return 'now';
    // 你点名选的就是答案，不再追问「确定吗」：留一会儿能喊停就行
    if (b.matches('.rc-opt')) return 'pick';
    // 有字的看字；只有图标的才看说明（说明里常写「点开能停、能删」，那不是它要做的事）
    const own = clean(b.textContent), words = own.length > 1 ? own.slice(0, 40) : [b.dataset.tip, b.getAttribute('aria-label'), b.title].join(' ');
    if (b.matches('.danger') || RISK.test(words) || [...b.attributes].some(a => RISKY.test(a.name))) return 'confirm';
    return b.matches(SENDS) ? 'grace' : 'now';
  }
  // 念给人听、写在小条里的短名字：按钮里带着一大段说明的，只取标题
  const brief = el => { const b = el.closest?.(CTRL) ?? el; return cut(clean(b.querySelector('b,strong,.t,.name')?.textContent) || clean(b.innerText?.split('\n')[0]) || name(b), 18); };
  return {look, get, brief, click, menu, fill, scroll, point, read, settle, level, name};
})();
