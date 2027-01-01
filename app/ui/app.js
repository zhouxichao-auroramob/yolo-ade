// YOLO ADE 界面：只负责显示，所有数据都通过 invoke 从 Rust 拿。
// 刷新策略：窗口可见时，列表每 4 秒拉一次；打开的任务在跑时每 2 秒拉一次，否则每 8 秒。

const T = window.__TAURI__;
// 点了按钮、后台超过 150 毫秒还没办完：那个按钮自己转圈，办完就停。按钮引起的后台调用都走这里，不用一个个加；只是打开、切换页面的不转（页面自己马上就变）
const SLOW_CMD = /^(set|save|delete|remove|rename|create|start|resume|stop|open|send|trash|skill_(trash|restore|review_run)|unify|rules_(apply|skip|undo)|reception|bridge_send|decide|answer|choose|cancel|fix|phone_decide|sync|update|switch|cross|handoff|prepare|add|import|mobile_login|habits_(set|refresh)|read_text)/;
let clicked = null;
document.addEventListener('click', e => { clicked = e.target.closest?.('button') ?? null; setTimeout(() => { clicked = null; }); }, true);
const invoke = (cmd, a, o) => {
  const p = T.core.invoke(cmd, a, o), b = clicked;
  if (PREF_CMD.test(cmd) && a?.id) touchPrefs(a.id, p);
  if (b && (SLOW_CMD.test(cmd) || !b.matches('[data-pop],[data-open],[data-rail-key],[data-project],[data-drawer],[data-dtab],[data-sktab],[data-gd-tab],[data-pilot],[data-mic],.row'))) {
    const t = setTimeout(() => { b.dataset.waiting = 1; b.classList.add('busy'); }, 150);
    const end = () => { clearTimeout(t); if (b.dataset.waiting) { delete b.dataset.waiting; b.classList.remove('busy'); } };
    p.then(end, end);
  }
  return p;
};
const $ = s => document.querySelector(s);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));

const S = {
  project: null,        // 当前项目目录
  tag: null,            // 中栏按标签筛选
  tabs: [],             // 打开的标签：任务 id，或 'new'（新任务）
  sel: null,            // 当前标签
  set: null,            // 设置区展开哪一项
  theme: 'dark',
  overview: null,
  detail: null,
  catalog: null,
  root: '~/.yolo/ade',  // 不选目录时项目放在这里
  models: [],           // 导入过的本机模型
  importing: false,     // false，或正在检测的机器：'' 本机 / 机器 id / 'new' 新加的
  hosts: [],            // 远程机器
  addingHost: false,
  hostDraft: {name: '', target: '', port: '22'},  // 添加机器时填的内容，连不上也留着
  hostError: null,
  popMachine: '',       // 模型面板当前看哪台机器
  openModel: null,      // 模型面板里展开的那一行
  editRole: null,       // 正在编辑的角色
  coord: null,          // 新任务用的模型（左下角选的，记住）
  taskSpec: {},         // 任务 id → 这个任务现在用的模型（任务页左下角改）
  live: {},             // 任务 id → 后端推来的实时进展 {status, steps}
  usage: null,          // 各账号用量
  trying: new Set(),    // 正在发一句话试的模型 id
  git: {},              // 项目目录 → 是不是 git 仓库、有没有远端
  handoff: {},          // 项目目录 → 远程机器上的交接状态
  threads: {},          // 主任务 id → {子任务 id: 和主 agent 的来往}
  mate: null,           // 右边抽屉正在看哪个人和主 agent 的来往
  perm: {},             // 任务 id → 权限模式（'new' 是新任务输入框的）
  rcSpec: {},           // 接待 id → 正在给它挑的回消息模型
  kidSpec: {},          // 主任务 id → 子任务一律用的模型（null 跟主 agent）
  revSpec: {},          // 主任务 id → 交叉评审一律用的模型（没有就用和被审的不一样的）
  showOld: new Set(),   // 这些主任务下面，早做完的人也列出来
  skillOpen: null,      // 技能面板里展开的那个
  skillText: {},        // 技能名 → SKILL.md 全文
};
// 状态只看模型的进程：在干活 / 进程开着在等输入 / 进程不在了（关掉、ADE 重启过）。没在跑的照样能在输入框里接着说
// 列表按这几种分组；子任务另有「交回了」「在问主任务」「停下了」
const STATUS = {attn: _t('要你处理'), busy: _t('在干活'), bgrun: _t('后台在跑'), wait: _t('等子任务'), idle: _t('等你回复'), ended: _t('没在跑')};
const STATUS_ALL = {...STATUS, listen: _t('在等消息'), handed: _t('交回了'), asking: _t('在问主任务'), stopped: _t('停下了')};
// 显示用的状态：主任务自己停了、但子任务还在干 → 等子任务（它在等子任务交回，不是在等你）；
// 子任务交回了 / 在问主任务 / 停下了没交回，各自标出来
// 真在干活（不管页面上显示成什么）：「要你处理」只盖图标，不改这个事实（不然在干活的主任务没了「打断」、被说成停了）
const working = c => !!c && (c.run ?? c.status) === 'busy';
function shownStatus(c, all) {
  if (c.attention) return 'attn';
  // 这一轮说完了，但它让跑的命令还在后台跑：不是停了
  if (!working(c) && c.jobs?.length) return 'bgrun';
  if (!c.parent && all.some(k => k.attention && !k.archived && (k.parent === c.id || all.find(x => x.id === k.parent)?.parent === c.id))) return 'attn';
  // 派出去的人还在干、或者它让跑的命令还在后台跑：主任务是在等它们，不是在等你
  if (c.status === 'idle' && all.some(k => k.parent === c.id && !k.archived && !k.note && (working(k) || k.jobs?.length))) return 'wait';
  // 子任务问的是主 agent：问题已经交给主任务、主任务之后也回过话了，就不再挂「在问」（不是要你处理的事）
  const answered = r => { const up = all.find(x => x.id === c.parent); return r.delivered && up && !working(up) && up.last_at > r.at; };
  if (c.parent && !working(c)) return c.report ? (c.report.kind === 'ask' && !answered(c.report) ? 'asking' : 'handed') : c.status === 'idle' ? 'stopped' : c.status;
  // 「等你回复」只算 24 小时：一天都没回，就当没在跑（终端还开着，发话照样直接打进去）
  if (c.status === 'idle' && c.last_at && Date.now() - c.last_at > 24 * 3600e3) return 'ended';
  return c.status;
}
// 项目头像上的点：有要你处理的 → 橙；有在干活的 → 蓝；有开着等你回复的 → 绿；都没在跑 → 灰
function projectDot(p) {
  const cs = (S.overview?.conversations ?? []).filter(c => c.project === p.id && !c.archived);
  if (cs.some(c => (c.attention && !c.archived) || c.status === 'attn')) return 'attn';
  // 主任务在等你、但派出去的人还在干活或者后台在跑命令：这个项目也算在干活
  if (cs.some(c => working(c) || c.status === 'wait' || c.status === 'bgrun' || c.jobs?.length)) return 'run';
  if (cs.some(c => c.terminal || c.status === 'idle')) return 'idle';
  return 'done';
}
// 项目头像右下角只标两种：在干活 = 蓝色胶囊里三个点在跳；要你处理 = 橙色「!」（优先）；其余不显示
// 要你处理：画一个带三个点的小气泡（字符「!」在小尺寸下像坏掉的竖线，也像报错）
const ATTN_SVG = '<svg viewBox="0 0 18 18" aria-hidden="true"><rect x="0" y="0" width="18" height="14" rx="5" fill="currentColor"/><path d="M3 12v6l6-5z" fill="currentColor"/><circle cx="5" cy="7" r="1.3" class="d"/><circle cx="9" cy="7" r="1.3" class="d"/><circle cx="13" cy="7" r="1.3" class="d"/></svg>';
const avaBadge = st => st === 'run' ? '<b class="badge run"><i class="pulse"></i></b>' : st === 'attn' ? `<b class="badge attn" data-tip="${_t('有事等你处理')}">${ATTN_SVG}</b>` : '';
// 它在后台跑着的命令：跑的是什么、跑了多久（页面上看得到，不用去终端找）
// 最新一条回复最后的「要你做的」：钉在输入框上面，不用在长回复里找该干啥（回复照常全文显示）。
// 只在它这一轮说完、你还没回、没在问选项时出现；点 × 收起这一条
const todoHidden = new Set();
// 「要你做的」那一节：标题单独一行（大小写不管、代码块里的不算），到下一个标题（## … 或单独一行的 **…**）为止。
// 后端数「要你定 N 件」用同一套规则（decision_count），两边对得上
const TODO_HEAD_RE = /^\s*(#{1,4}\s*)?(\*\*)?\s*(要你做的|需要你的|需要你做的|需要你定的|要你定的|For you|Your turn|What I need from you)\s*[:：]?\s*(\*\*)?\s*[:：]?\s*$/i;
const HEAD_RE = /^\s*(#{1,4}\s+\S|\*\*[^*]+\*\*\s*[:：]?\s*$)/;
function todoOf(text) {
  const lines = text.split('\n'); let code = false, at = -1;
  lines.forEach((l, i) => {
    if (/^\s*```/.test(l)) code = !code;
    else if (!code && TODO_HEAD_RE.test(l)) at = i;
  });
  // 标题和内容写在同一行（「要你做的：看一下报告」）：冒号后面的也算
  let inline = '';
  if (at < 0) {
    code = false;
    lines.forEach((l, i) => {
      if (/^\s*```/.test(l)) code = !code;
      else if (!code) { const m = l.match(/^\s*(?:#{1,4}\s*)?(?:\*\*)?\s*(要你做的|需要你的|需要你做的|需要你定的|要你定的|For you|Your turn|What I need from you)\s*(?:\*\*)?\s*[:：]\s*(.+)$/i); if (m) { at = i; inline = m[2].replace(/\*\*/g, '').trim(); } }
    });
  }
  if (at < 0) return null;
  let end = lines.length; code = false;
  for (let i = at + 1; i < lines.length; i++) { if (/^\s*```/.test(lines[i])) code = !code; else if (!code && HEAD_RE.test(lines[i])) { end = i; break; } }
  return [inline, ...lines.slice(at + 1, end)].join('\n').trim() || null;
}
// ---------- 各 CLI 的版本和升级：模型页顶上一节，能手动检查更新、开关自动更新 ----------
S.cliUpd = null; S.cliAuto = true;
function loadCliUpd() { invoke('cli_updates').then(([l, on]) => { S.cliUpd = l ?? []; S.cliAuto = on; if (S.pop?.kind === 'models') renderPop(); }).catch(() => {}); }
T.event.listen('cli-update', ({payload: u}) => {
  if (!S.cliUpd) return loadCliUpd();
  const i = S.cliUpd.findIndex(x => x.cli === u.cli && (x.host ?? null) === (u.host ?? null));
  if (i >= 0) S.cliUpd[i] = {...S.cliUpd[i], ...u, name: S.cliUpd[i].name}; else S.cliUpd.push(u);
  if (S.pop?.kind === 'models') renderPop();
});
// 模型页只有一张表：每个 CLI 一行，版本、代理、能不能用、升级情况和「检查更新」都在这一行（以前上下两张表，版本还对不上）
const cliUpdOf = (cli, host) => (S.cliUpd ?? []).find(u => u.cli === cli && (u.host ?? null) === host);
function cliRes(u) {
  return u.state === 'running' ? _t('<span class="cu-run"><i class="spin"></i>正在检查 / 升级</span>')
    : u.state === 'waiting' ? _t('<span class="cu-run" data-tip="升级时会换掉 Codex 的文件，正在跑的 Codex 会报错">等本机 Codex 任务闲下来再升</span>')
    : u.result === 'upgraded' ? `<span class="cu-ok">${_t(`从`)} ${esc(u.from || '?')} ${_t(`升到了`)} ${esc(u.version || '?')}</span>`
    : u.result === 'latest' ? _t('<span class="cu-ok">已是最新</span>')
    : u.result === 'failed' ? `<span class="cu-bad" data-tip="${esc(u.detail || '')}${_t(`">升级失败`)}${u.detail ? '：' + esc(u.detail.split('\n').filter(Boolean).at(-1).slice(0, 60)) : ''}</span>`
    : _t('<span class="cu-none">还没检查过</span>');
}
// 升级那一小行（放在名字下面）和行尾的「检查更新」
function cliUpdLine(u) { return u ? `<span class="mupd">${cliRes(u)}${u.checked_at && u.state === 'idle' ? `<span class="cu-at">${when(u.checked_at)}</span>` : ''}</span>` : ''; }
function cliUpdBtn(u, host) { return u ? `<button class="ghost sm mupdbtn" data-cli-upd="${esc(u.cli)}" data-cli-host="${esc(host ?? '')}" ${u.state !== 'idle' ? 'disabled' : ''}>${_t('检查更新')}</button>` : `<span class="ghost sm mupdbtn ph" aria-hidden="true">${_t('检查更新')}</span>`; }
// 顶上那排：自动更新开关、全部检查更新
function cliUpdHead(host) {
  if (!S.cliUpd) { loadCliUpd(); return ''; }
  const list = S.cliUpd.filter(u => (u.host ?? null) === host); if (!list.length) return '';
  const any = list.some(u => u.state !== 'idle');
  return `<label class="cu-auto"><input type="checkbox" data-cli-auto ${S.cliAuto ? 'checked' : ''}>${_t('自动更新（每 6 小时）')}</label>
      <button class="link" data-cli-upd="" data-cli-host="${esc(host ?? '')}" ${any ? 'disabled' : ''}>${_t('全部检查更新')}</button>`;
}
// 回复里列了 A / B / C 几个选项（「**A. 卸掉 1.0.8 再装（推荐）**：代价是…」）：拆出来做成能点的选项
const CHOICE_LINE = /^\s*(?:[-*•]\s*)?(?:\*\*)?\s*(?:方案|选项)?\s*([A-F])\s*([（(]\s*(?:推荐|建议|[Rr]ecommended)\s*[)）])?\s*(?:\*\*)?\s*[.、．:：)）]\s*(.+)$/;
const noChoiceLines = body => body.split('\n').filter(l => !CHOICE_LINE.test(l)).join('\n').trim();   // 选项已经做成按钮，问题里不再列一遍
function choicesOf(text) {
  const out = [];
  for (const l of text.split('\n')) {
    // 「A（推荐）：」「A（建议）：」「A (recommended):」都算
    const m = l.match(CHOICE_LINE);
    if (!m) continue;
    const letter = m[1], rest = (m[2] ? '（推荐）' : '') + m[3];
    if (letter.charCodeAt(0) - 65 !== out.length) { if (letter === 'A') out.length = 0; else continue; }
    // 粗体部分是标题，后面是说明
    const b = rest.match(/^(.*?)\*\*\s*[:：]?\s*(.*)$/) ?? rest.match(/^(.{2,40}?)[：:]\s*(.+)$/);
    const title = (b ? b[1] : rest).replace(/\*\*/g, '').replace(/[:：]\s*$/, '').trim();
    out.push({letter, title: title.replace(/[（(]推荐[)）]/, '').trim() || (b ? b[2] : rest).replace(/\*\*/g, '').trim(), desc: (b ? b[2] : '').replace(/\*\*/g, '').trim(), rec: /[（(]\s*推荐\s*[)）]|\(recommended\)|，?推荐$/i.test(rest.replace(/\*\*/g, '').trim()) && !/不推荐|不建议/.test(title)});
  }
  return out.length >= 2 ? out : null;
}
// 「要你做的」拆成一条条：每条下面的「- 问题？」是这一条里要回答的小问题
function todoItems(body) {
  const items = [];
  for (const l of body.split('\n')) {
    const n = l.match(/^\s*(\d+)[.、)）]\s*(.+)$/), b = l.match(/^\s*[-*•]\s*(.+)$/);
    if (n) items.push({n: +n[1], text: n[2].replace(/\*\*/g, '').trim(), subs: []});
    else if (b && items.length) items.at(-1).subs.push(b[1].replace(/\*\*/g, '').trim());
    else if (l.trim() && items.length && !items.at(-1).subs.length) items.at(-1).text += '\n' + l.trim();
  }
  if (items.length) return items.map(oneOf);
  // 没编号：顶格的「- …」一条算一件；连列表都没有、就一段话，整段算一件（都要给你能回的地方）
  const top = body.split('\n').map(l => l.match(/^[-*•]\s*(.+)$/)?.[1]).filter(Boolean);
  if (top.length) return top.map((t, i) => ({n: i + 1, text: t.replace(/\*\*/g, '').trim(), subs: []}));
  const t = body.replace(/\*\*/g, '').trim();
  return t ? [{n: 1, text: t, subs: []}] : [];
}
// 每条给什么按钮：只认 agent 自己写明的回法，不再按措辞猜（猜错了比没有按钮更糟）
// - 「回「1A」或「1B」」/ Reply "1A" or "1B"：引号里的就是按钮，点了原样发
// - [单选] 下面列的几行（- 只做最后一次整体评审）：每行一个按钮；带 {行号} 的选了要填
// - A / B / C 几行：A / B / C
// - [操作]：做完了
// - 其他（[填写]、没写回法的）：一个输入框
const OTHER = _t('其他…'), TAG_RE = /^\s*\[(单选|填写|操作|引用|choice|input|action|ref)\]\s*/i;
const tagOf = t => (t.match(TAG_RE)?.[1] ?? '').toLowerCase();
const untag = t => t.replace(TAG_RE, '');
// 一件事的几种选法各写一行（「- 回「1A 发」：…」「- 回「1B 不发」：…」）：是一组单选，不是几个小问题。
// 认得出是同一件的才合：编号是 1A / 1B / 1C 连着的，或者标题写了选一个，或者每行在「回「…」」前面没有自己的问题（「先不发：回「…」」）
function oneOf(it) {
  const own = it.subs.map(replyOpts).filter(Boolean);
  if (own.length < 2 || own.some(o => o.length !== 1) || tagOf(it.text) || replyOpts(it.text)) return it;
  if (/多选|分别|各自|逐[条个]|都要(回|答|定)|\beach\b|all that apply/i.test(it.text)) return it;
  const ab = own.map(([o]) => o.match(/^(\d*)([A-Z])(?![A-Za-z])/));
  const run = ab.every((m, i) => m && m[1] === ab[0][1] && m[2].charCodeAt(0) === 65 + i);
  const said = /[二两三四五2-5]\s*选\s*[一1]|选(一|1|哪)|哪(个|种|一)|任选|(pick|choose) one|which/i.test(it.text);
  const bare = it.subs.every(q => !replyOpts(q) || !/[?？]/.test(q.split(/(?:回复?|答|reply(?: with)?)\s*[：:]?\s*`?[「“"]/i)[0]));
  return run || said || bare ? {...it, text: [it.text, '', ...it.subs.map(q => '- ' + q)].join('\n'), subs: []} : it;
}
function replyOpts(text) {
  const plain = text.replace(/`/g, '');
  // 「要抽查回「1A」，直接提测回「1B」」这种分开写的也都算：每一处「回「…」」都收进来
  const qs = [];
  // 引号里还套着引号（「2B 试试「选中改写」和「右 Option」」）：按层数配对，取最外面那一层
  const quoted = (str, i) => {
    const out = [];
    // 「1A」（推荐）或「1B」：引号后面的括号说明跳过去，接着认后面几个
    const SEP = /^\s*(?:[（(][^（）()\n]{0,40}[)）])?\s*(?:或者|或是|还是|或|、|\/|，|,|；|;|or)?\s*(?:回复?\s*(?=[「“"]))?/i;
    while (i < str.length) {
      const open = str[i], close = {'「': '」', '“': '”', '"': '"'}[open];
      if (!close) break;
      let depth = 0, j = i;
      for (; j < str.length && str[j] !== '\n'; j++) {
        if (str[j] === open && (open !== '"' || j === i)) depth++;
        else if (str[j] === close) { depth--; if (depth === 0) break; }
      }
      if (depth !== 0) break;
      const inner = str.slice(i + 1, j).trim();
      if (inner && inner.length <= 160) out.push(inner);
      i = j + 1;
      i += str.slice(i).match(SEP)[0].length;
    }
    return out;
  };
  for (const m of plain.matchAll(/(?:回复?|答|reply(?: with)?)\s*[：:]?\s*(?=[「“"])/gi)) {
    // 「不要回复「同意」」「别回『好』」：是叫你别这么回，不是按钮
    // 「要回「1A」，不用回「1B」」：引号里是选项编号，「不用」是在说这个选项的意思，照样给按钮
    const not = /(不要|别|不用|无需|don'?t|do not)\s*$/i.test(plain.slice(Math.max(0, m.index - 6), m.index));
    for (const x of quoted(plain, m.index + m[0].length)) if (!qs.includes(x) && (!not || /^\d*[A-F](?![A-Za-z])/.test(x))) qs.push(x);
  }
  // 「选「A」（…）还是「B」（…）」：选 + 两个短的引号选项，中间用「还是 / 或」连着
  if (!qs.length) {
    const m = plain.match(/(?:选|挑|choose|pick)\s*[「“"]([^」”"\n]{1,12})[」”"][^「“"\n]{0,40}?(?:还是|或者|或|or)\s*[「“"]([^」”"\n]{1,12})[」”"]/i);
    if (m) qs.push(m[1].trim(), m[2].trim());
  }
  return qs.length ? qs : null;
}
// 只是告诉你一声、不用你回的条目（「期间无需操作」「不用回」「只是提醒」）：不给输入框
// 后端数「要你定 N 件」用同一套（decision_count 里的 NOTICE）。说了「不用你做」但同一条里还有「请 / 确认 / 给我…」的，仍然是要你做的事
const NOTICE_RE = /(不用|无需|不需要)(你)?(再)?做什么|不用再做|无需(你)?(操作|处理|回复|动手)(?![^，。；,;]{0,6}(数据库|代码|配置|文件))|不用(你)?(操作|处理|管|回复|回(?![滚退]))|不需要你(操作|处理|做|回)|只是(提醒|告知|说一声)|仅供参考|\bFYI\b|no action (is )?(needed|required)/i;
const ASK_RE = /请|麻烦|确认|提供|给(我|出)|告诉我|选(一|个|择)?|决定|填|回「|please|confirm|provide|choose|decide|let me know/i;
// 整条就一句「没有」「目前没有要你做的事」
const NONE_RE = /^[\s\d.、)）*-]*(目前|现在|暂时|这次|今天)?[都，]?((没有|没什么|没|暂无|无)(了|事了?|事情|(需要|要)你(做|处理|定)的事?)?|none|nothing( right now| for now| needed)?)[\s。.！!*]*$/i;
const isNotice = t => NONE_RE.test(t) || NOTICE_RE.test(t) && !ASK_RE.test(t.replace(NOTICE_RE, ''));
// 要不要再给一个「其他…」：它说了「或说… / 或者写… / 直接写… / or tell me…」，或者本来就只有一个选项
const wantsOther = t => /或(者)?(说|写|告诉|直接写)|直接写|\bor (tell|write|say)\b/i.test(t);
function optsOf(it) {
  const text = typeof it === 'string' ? it : it.text, subs = typeof it === 'string' ? [] : it.subs, tag = tagOf(text);
  const other = [{l: OTHER, v: OTHER}];
  if (tag === '单选' || tag === 'choice') {
    const rec = x => /[（(]\s*推荐\s*[)）]|\(recommended\)/i.test(x) && !/不推荐|not recommended/i.test(x);
    const os = subs.map(x => ({l: x.replace(/[（(]推荐[)）]|\(recommended\)/i, '').trim() + (rec(x) ? _t('（推荐）') : ''), v: x.replace(/[（(]推荐[)）]|\(recommended\)/i, '').trim()}));
    return os.length ? [...os, ...other] : null;
  }
  if (tag === '操作' || tag === 'action') return [{l: _t('做完了'), v: _t('做完了')}];
  if (tag === '填写' || tag === 'input' || tag === '引用' || tag === 'ref') return null;
  const said = replyOpts(text);
  if (said) return [...said.map(q => ({l: q, v: q, raw: true, rec: saidRec(text, q)})), ...(wantsOther(text) || said.length < 2 ? other : [])];
  const abc = choicesOf(text);
  if (abc) return [...abc.map(o => ({l: `${o.letter}${o.rec ? _t('（推荐）') : ''}`, v: `${_t('选')} ${o.letter}：${o.title}`, tip: o.title})), ...other];
  // 它没写回法：能看出是「A 还是 B」「要不要…？」这种的，也给按钮（尽量点，不用打字）；猜得不对还有「其他…」
  const g = guessOpts(text);
  if (g) return [...g.map(x => ({l: x, v: x})), ...other];
  return null;
}
function guessOpts(text) {
  const t = untag(text).replace(/\*\*|`/g, '').split('\n')[0];
  const i = t.indexOf('还是');
  if (i > 0) {
    const left = t.slice(0, i).split(/[，,：:；;。\s]|用|选|是|走|要|改成|换成|先/).filter(Boolean).at(-1)?.trim();
    const right = t.slice(i + 2).split(/[，,。；;？?！!\s（(]/)[0]?.trim();
    if (left && right && left.length <= 16 && right.length <= 16) return [left, right];
  }
  if (!/[？?]/.test(t)) return null;
  if (/要不要/.test(t)) return [_t('要'), _t('不要')];
  if (/是否|是不是/.test(t)) return [_t('是'), _t('否')];
  if (/需不需要|需要.*吗[？?]/.test(t)) return [_t('需要'), _t('不需要')];
  if (/能不能|可不可以|可以吗|行不行|行吗/.test(t)) return [_t('可以'), _t('不行')];
  if (/同不同意|同意吗/.test(t)) return [_t('同意'), _t('不同意')];
  if (/对不对|对吗/.test(t)) return [_t('对'), _t('不对')];
  if (/要.*吗[？?]/.test(t)) return [_t('要'), _t('不要')];
  if (/吗[？?]/.test(t)) return [_t('好'), _t('不用')];
  return null;
}
// 「全球本地化那 6 个问题」：往前找列了正好这么多条的那条回复，能把那几个问题展开在这里点
function earlierQs(text) {
  // 要明说是前面那几个（「第 1–6 条」「上面那 6 个问题」「之前的 3 个问题」），只是数量对上不算
  const r = text.match(/第\s*(\d+)\s*[–\-~～到至]\s*(\d+)\s*(条|个|题)/);
  const ref = text.match(/(上面|前面|之前|刚才|上一条|那)\s*(的)?\s*(\d+)\s*个(问题|事|选择|决定|待定)/);
  const n = r ? +r[2] - +r[1] + 1 : +(ref?.[3] ?? 0);
  if (n < 2) return null;
  // 从正在问的那条往前找（它后面可能还有别的话）
  const ms = S.detail?.messages ?? [], now = openAsk(ms)?.m;
  for (let i = (now ? ms.indexOf(now) : ms.length - 1) - 1; i >= 0; i--) {
    const m = ms[i]; if (m.role !== 'assistant') continue;
    const b = todoOf(m.text), its = b ? todoItems(b) : [];
    if (its.length === n) return {key: m.at + ':' + m.text.length, items: its};
  }
  return null;
}
S.todoPicks = {};
S.todoExp = {};
S.todoNotes = {};   // 「消息 key」→ {「条-问」: 写的字}
// 选了要再写几个字的：「其他…」，或者选项里带 {行号} 这种空
// 或者话没说完、要跟着给东西的（「去查了，结果如下」「编号是 xxx」「我截图给你」）：点了展开输入框，贴了才发
const FILL_RE = /(如下|见下|以下|[:：]|…|\.{3}|_{2,}|[xX]{3,}|as follows|(?:is|are) below)\s*[。.]?\s*$|我(来|去)?(贴|发|截图)(一下)?(内容|结果|截图|日志|文件|链接|给你|出来|过来)$|^(发|贴)(截图|日志|结果|内容|链接)$/i;
const isFill = v => v !== OTHER && !/\{[^}]+\}/.test(v ?? '') && FILL_RE.test(v ?? '');
const needNote = v => v === OTHER || /\{[^}]+\}/.test(v ?? '') || isFill(v);
const fillIn = (v, n) => {
  const head = v.replace(/\s*(…|\.{3}|_{2,}|[xX]{3,}|[:：]|。)\s*$/, '').replace(/\s*[:：]\s*$/, '');
  return n.includes('\n') ? `${head}：\n${n}` : /(是|为|is)$/i.test(head) ? `${head} ${n}` : `${head}：${n}`;
};
// 选了、但该写的还没写：不算答完
const todoDone = (picks, notes) => new Set([...Object.keys(picks).filter(k => !needNote(picks[k]) || notes[k]?.trim()), ...Object.keys(notes).filter(k => notes[k].trim())]);
// ---------- 卡片上选了、写了还没发的：按任务记着（存在本机，重开也在）。它又出了新回复、问题换了一版，就搬到新卡片里对应的那一条 ----------
// 存在本机的一份「名字 → 值」。读坏了、或者是老版本留下的别的写法（比如一个 0），当作空的：往 0 里记东西不报错，也记不进去
const savedMap = key => { try { const m = JSON.parse(localStorage.getItem(key)); return m && typeof m === 'object' && !Array.isArray(m) ? m : {}; } catch { return {}; } };
const saveMap = (key, m) => { try { localStorage.setItem(key, JSON.stringify(m)); } catch {} };
const todoKept = savedMap('todo-kept');
function saveKept() {
  const l = Object.entries(todoKept).filter(([, x]) => Date.now() - x.t < 7 * 864e5).sort((a, b) => b[1].t - a[1].t).slice(0, 50);
  try { localStorage.setItem('todo-kept', JSON.stringify(Object.fromEntries(l))); } catch {}
}
function keepTodo(td) {
  if (!td?.items.length) return;
  const picks = S.todoPicks[td.key] ?? {}, notes = S.todoNotes[td.key] ?? {};
  if (Object.keys(picks).length || Object.values(notes).some(n => n.trim())) {
    todoKept[td.id] = {key: td.key, at: td.at, t: Date.now(), items: td.items, slots: todoSlots(td.items).map(({k, item}) => ({k, item})), picks, notes, exp: [...S.todoExp[td.key] ?? []], atts: S.cardAtts[td.key] ?? []};
  } else if (todoKept[td.id]?.key === td.key) delete todoKept[td.id]; else return;
  saveKept();
}
function dropKept(id) { if (todoKept[id]) { delete todoKept[id]; saveKept(); } }
// 卡片上每一处能答的地方（和 todoForm 画的一致）：k 是编号，item 是那句问题，opts 是能选的
function todoSlots(items) {
  const out = [], add = (k, item) => { const o = optsOf(item); out.push({k, item, opts: o && o.map(x => typeof x === 'string' ? x : x.v)}); };
  items.forEach((it, i) => {
    const tag = tagOf(it.text), choice = tag === '单选' || tag === 'choice';
    if (it.old) return add(`${i}`, it);
    const qs = choice ? [] : it.subs.filter(q => replyOpts(q)), prev = !qs.length && earlierQs(it.text);
    if (prev) return prev.items.forEach((p, j) => add(`${i}:${j}`, p));
    if (qs.length) return it.subs.forEach((q, j) => { if (replyOpts(q)) add(`${i}-${j}`, {n: it.n, text: q, subs: []}); });
    if (optsOf(it) || !isNotice(it.text)) add(`${i}`, it);
  });
  return out;
}
// 两句问的是不是同一件事：去掉「回「…」」和标点，按两个字两个字地比
const askCore = t => untag(t).replace(/(?:回复?|答|reply(?: with)?)\s*[：:]?\s*[「“"][\s\S]*$/i, '').replace(/[\s\p{P}\p{S}]+/gu, '').toLowerCase();
function askLike(a, b) {
  const x = askCore(a) || a.trim(), y = askCore(b) || b.trim();
  if (x === y) return 1;
  const g = t => { const m = new Map(); for (let i = 0; i < t.length - 1; i++) { const w = t.slice(i, i + 2); m.set(w, (m.get(w) ?? 0) + 1); } return m; };
  const p = g(x), q = g(y); let hit = 0; for (const [w, n] of p) hit += Math.min(n, q.get(w) ?? 0);
  return 2 * hit / Math.max(1, x.length + y.length - 2);
}
// 旧卡片上答了的搬到新的一版：同一件事搬过去；新的一版里没有了的，原样留一行在最后，不悄悄丢掉
// answered：之后你已经回过它了，没有了的那几条就不留
function carryTodo(old, items, answered) {
  const slots = todoSlots(items), used = new Set(), picks = {}, notes = {}, exp = new Set(), map = {}, all = [...items];
  const mine = old.slots.filter(s => old.picks[s.k] != null || old.notes[s.k]?.trim());
  const pairs = mine.flatMap(s => slots.map(n => ({s, n, v: askLike(s.item.text, n.item.text)}))).filter(x => x.v >= .6).sort((a, b) => b.v - a.v);
  for (const {s, n} of pairs) { if (s.k in map || used.has(n.k)) continue; map[s.k] = n.k; used.add(n.k); }
  const bare = v => v.replace(/^\d+(?=[A-Za-z])/, '');
  for (const s of mine) {
    const v = old.picks[s.k], note = old.notes[s.k];
    if (!(s.k in map)) {
      if (answered) continue;
      map[s.k] = `${all.length}`;
      all.push({n: s.item.n, text: s.item.text, subs: s.item.subs ?? [], old: true});
      if (v != null) picks[map[s.k]] = v;
    } else {
      const n = slots.find(x => x.k === map[s.k]);
      const to = v == null ? null : v === OTHER ? OTHER : n.opts?.find(o => o === v) ?? n.opts?.find(o => bare(o) === bare(v));
      // 原来选的那个没有了、但写了字：算「其他」，字留着
      if (n.opts && (to || note?.trim())) picks[n.k] = to ?? OTHER;
      if (n.k.includes(':')) exp.add(+n.k.split(':')[0]);
    }
    if (note?.trim()) notes[map[s.k]] = note;
  }
  return {items: all, picks, notes, exp, map};
}
// 句尾那句「回「A」或「B」」：下面已经有一样的按钮，就不再念一遍（只管显示，发出去的不变）。
// 引号里的每一句都有对应的按钮才去掉，后面还跟着别的说明的也不动
const REPLY_TAIL = /\s*[，,；;]?\s*(?:请?回复?|答|reply(?: with)?)\s*[：:]?\s*((?:[「“"][^「」“”"]+[」”"]\s*(?:[（(][^（）()\n]{0,40}[)）])?\s*(?:或者?|还是|or|[\/、，,])?\s*(?:回复?)?\s*)+)[。.]?\s*$/i;
// 「回「1A」（推荐）或「1B」」：引号后面写着推荐的那个，按钮上标出来
const saidRec = (text, q) => { const t = text.replace(/`/g, ''), i = t.indexOf(q); return i >= 0 && /^[」”"]\s*[（(]\s*(推荐|建议|recommended)/i.test(t.slice(i + q.length)); };
function dropReplyTail(text, opts) {
  const m = text.match(REPLY_TAIL); if (!m || !m.index || !opts?.length) return text;
  const has = new Set(opts.flatMap(o => typeof o === 'string' ? [o] : [o.v, o.l]));
  return [...m[1].matchAll(/[「“"]([^「」“”"]+)[」”"]/g)].every(x => has.has(x[1].replace(/`/g, '').trim())) ? text.slice(0, m.index) : text;
}
// 选项名字里写的「（推荐）」：显示成小标签
function optName(label) {
  const m = label.match(/^(.+?)\s*[（(]\s*(推荐|recommended)\s*[)）]\s*$/i);
  return m ? `${esc(m[1])}${_t('<em>推荐</em>')}` : esc(label);
}
const noteRows = t => Math.min(8, Math.max(1, (t ?? '').split('\n').length));
function todoForm(key, items) {
  const picks = S.todoPicks[key] ?? {}, notes = S.todoNotes[key] ?? {};
  // 要写字的地方：没有按钮能答的条目直接给；选了「不是 / 不确定 / 另一种」也给（「有要留的，告诉我行号」）
  const note = (k, text, opts) => {
    const v = picks[k];
    if (opts && !needNote(v)) return '';
    const hole = v?.match(/\{([^}]+)\}/)?.[1];
    const ask = text.replace(/`|\*\*/g, '').match(/(?:直接写|或(?:者)?(?:说|写|告诉我))([^。；;\n]{1,40})|\b(?:write|tell me)\s+([^.;\n]{1,60})/i);
    const ph = hole ? `${_t('填')} ${hole}` : isFill(v) ? _t('贴在这里，文字、截图都行（回车发送，Shift+回车换行）') : ask ? (ask[1] ?? ask[2]).trim() : _t('在这里回这一条，可以粘贴截图');
    return `<textarea class="tnote" rows="${noteRows(notes[k])}" data-tnote="${esc(key)}" data-tk="${k}" placeholder="${esc(ph)}">${esc(notes[k] ?? '')}</textarea><span class="nimgs" data-nimgs="${k}">${noteImgs(key, notes[k])}</span>`;
  };
  // 选项是一句话（「X 还是 Y」）的，按钮放到这一条下面一行，放得下
  const btns = (k, opts, text = '') => {
    if (!opts) return note(k, text, null);
    // 都不想选：每组选项后面都有个「其他」，点了在下面写自己的
    const os0 = opts.map(o => typeof o === 'string' ? {l: o, v: o} : o);
    const os = os0.some(o => o.v === OTHER) ? os0 : [...os0, {l: _t('其他'), v: OTHER, tip: _t('都不选，自己写')}], wide = os0.some(o => o.l.length > 6);
    return `<span class="tbtns${wide ? ' wide' : ''}" role="radiogroup">${os.map(o => `<button class="${picks[k] === o.v ? 'on' : ''}" role="radio" aria-checked="${picks[k] === o.v}" data-tpick="${esc(key)}" data-tk="${k}" data-tv="${esc(o.v)}" title="${esc(isFill(o.v) ? _t('点了在下面贴') : o.tip ?? (o.v === o.l ? '' : o.v))}"><span>${optName(o.l)}${o.rec && !/<em>/.test(optName(o.l)) ? _t('<em>推荐</em>') : ''}${isFill(o.v) && !/…$/.test(o.l) ? '…' : ''}</span></button>`).join('')}</span>${note(k, text, os)}`;
  };
  const short = t => t.length > 26 ? t.slice(0, 26) + '…' : t;
  const solo = items.length === 1 && !items[0].old;   // 只有一条：不用标「1」
  const rows = items.map((it, i) => {
    const tag = tagOf(it.text), choice = tag === '单选' || tag === 'choice';
    // 小问题自己写了回法的，各给各的按钮；[单选] 下面那几行是选项，不当小问题
    const qs = choice ? [] : it.subs.filter(q => replyOpts(q));
    const prev = !it.old && !qs.length && earlierQs(it.text), open = prev && S.todoExp[key]?.has(i);
    const o = optsOf(it);
    const act = prev ? (open ? '' : `<span class="tbtns"><button data-texpand="${i}">${_t('展开这')} ${prev.items.length} ${_t('个问题')}</button></span>`) : qs.length || (!o && !it.old && isNotice(it.text)) ? '' : btns(`${i}`, o, it.text);
    const head = `<div class="trow${it.old ? ' was' : ''}">${solo ? '' : `<i>${it.old ? '·' : it.n}</i>`}<span class="tt">${it.old ? `<em>${_t('上一版问的，你答了还没发')}</em>` : ''}${md(dropReplyTail(untag(it.text), prev || qs.length ? null : o)).replace(/^<p>|<\/p>$/g, '')}</span>${act}</div>`;
    // 展开的那几个问题放在这一条下面，各自的选项照样点
    if (open) return head + prev.items.map((p, j) => `<div class="trow sub"><i>${p.n}</i><span class="tt">${md(dropReplyTail(p.text, optsOf(p))).replace(/^<p>|<\/p>$/g, '')}</span>${btns(`${i}:${j}`, optsOf(p), p.text)}</div>`).join('');
    const subs = choice || it.old ? '' : it.subs.map((q, j) => `<div class="trow sub"><span class="tt">${esc(dropReplyTail(q, optsOf(q)))}</span>${replyOpts(q) ? btns(`${i}-${j}`, optsOf(q), q) : ''}</div>`).join('');
    return head + subs;
  }).join('');
  // 只有一组按钮：点了就发，不用「发送」那一栏
  const one = (rows.match(/class="tbtns/g) ?? []).length === 1 && !rows.includes('class="tnote"');
  const n = todoDone(picks, notes).size;
  return `<div class="tform${solo ? ' solo' : ''}">${rows}<div class="tfoot ${one && !n ? 'one' : ''}"><span>${n ? `${_t(`选了`)} ${n} ${_t(`项`)}` : _t('点选后发送，也可以直接在下面写')}</span><button class="primary sm" data-tsend="${esc(key)}" ${n ? '' : 'disabled'}${_t(`>发送`)}</button></div></div>`;
}
// 把点选的拼成一句回复
function todoReply(key, items) {
  const picks = S.todoPicks[key] ?? {}, notes = S.todoNotes[key] ?? {}, short = t => t.length > 24 ? t.slice(0, 24) + '…' : t;
  const keys = [...todoDone(picks, notes)];
  // 只答了一条、点的是它写明「回「同意」」的那个按钮：原样发「同意」，不改成「第 1 条：同意」
  if (keys.length === 1 && !notes[keys[0]]?.trim() && !keys[0].includes(':') && !items[+keys[0]]?.old) {
    const [i, j] = keys[0].split('-').map(Number), it = items[i], pk = picks[keys[0]];
    const os = j == null ? optsOf(it) : optsOf(it?.subs[j] ?? '');
    if (os?.some(o => o.raw && o.v === pk)) return pk;
  }
  return keys.sort((a, b) => a.localeCompare(b, undefined, {numeric: true})).map(k => {
    const n = notes[k]?.trim(), pk = picks[k];
    const v = pk === OTHER ? n : isFill(pk) ? fillIn(pk, n) : /\{[^}]+\}/.test(pk ?? '') ? pk.replace(/\{[^}]+\}/, () => n || '…') : pk && n ? `${pk}，${n}` : pk || n;
    if (!v) return '';
    if (k.includes(':')) {
      const [i, j] = k.split(':').map(Number), p = earlierQs(items[i].text)?.items[j];
      return `${_t(`第`)} ${items[i].n} ${_t(`条里的`)} ${p?.n ?? j + 1}：${v}`;
    }
    const [i, j] = k.split('-').map(Number), it = items[i];
    if (it.old) return `${_t('之前问的「')}${short(untag(it.text).split('\n')[0].replace(/(?:回复?|答|reply(?: with)?)\s*[：:]?\s*[「“"].*$/i, '').trim())}」：${v}`;
    if (new RegExp(`^${it.n}(?!\\d)`).test(v)) return v;
    // 只有一条要回：直接发回答，不用「第 1 条：」
    if (items.length === 1 && j == null) return v;
    return j == null ? `${_t(`第`)} ${it.n} ${_t(`条：`)}${v}` : `${_t(`第`)} ${it.n} ${_t(`条「`)}${short(it.subs[j])}」：${v}`;
  }).filter(Boolean).join('；');
}
// 卡片出来了：最后一条回复里那节「要你做的」就不再重复显示（卡片收起来再放回去）
const TODO_HEAD = /^\s*(要你做的|需要你的|需要你做的|需要你定的|要你定的|For you|Your turn|What I need from you)\s*[:：]?\s*$/i;
// 用一条样式藏，不改消息里面的 HTML（原地刷新时比较的是里面的 HTML）
function foldTodoSection() {
  let st = $('#foldcss'); if (!st) { st = Object.assign(document.createElement('style'), {id: 'foldcss'}); document.head.append(st); }
  document.querySelectorAll('#msgs .msg[data-fold]').forEach(e => delete e.dataset.fold);
  st.textContent = '';
  const box = $('#todocard'); if (!box || box.hidden || box._tail) return;
  const bodies = document.querySelectorAll('#msgs .msg.assistant .bubble'), b = bodies[bodies.length - 1]; if (!b) return;
  const at = [...b.children].findLastIndex(e => TODO_HEAD.test(e.textContent)); if (at < 0) return;
  b.closest('.msg').dataset.fold = '1';
  st.textContent = `#msgs .msg[data-fold] .bubble > :nth-child(n+${at + 1}):not(.ade-b){display:none}`;
}
// ADE 自己塞的（子任务 / 交叉评审交回来、重启提示），不是你说的话
const adeNote = x => x.role !== 'user' && x.role !== 'assistant' || x.role === 'user' && /^\s*(\[ADE · |（ADE )/.test(x.text);
// 这条回复在问你什么：「要你做的」那一节，或者最后一句问的是选哪个。没在问就是 null；quiet = 写了那一节，但说的是不用你做
function askIn(text) {
  const body = todoOf(text), items = body ? todoItems(body) : [];
  // 没有「要你做的」时，只有最后那句问的是「选哪个」才把 A/B 做成按钮（「测试结果 A 通过 B 失败，要日志吗？」不算）
  const lastQ = text.trim().split('\n').filter(l => l.trim()).at(-1) ?? '';
  const asksPick = /[?？]\s*$/.test(lastQ) && /选|哪(个|种|一|套|版|条)|还是|which|choose|prefer|pick/i.test(lastQ);
  // 「要你做的」列了好几条：A/B/C 是其中一条的选项，放在那一条里，不把整张卡变成选 A/B/C
  const opts = items.length < 2 && (body || asksPick) ? choicesOf(text) : null;
  if (!body && !opts) return null;
  const quiet = !opts && (items.length ? items.every(it => !optsOf(it) && isNotice(it.text) && !it.subs.some(q => replyOpts(q))) : isNotice(body) && !/[?？]/.test(body));
  return {body, opts, items: opts ? [] : items, quiet};
}
// 你还没回的那次提问：从你最后说的话往后，最新一条在问你的回复。它后来又说了别的（后台命令跑完、别人交回来了、接着干活）
// 不算你回了，卡片照样留着；后来换成了能点的组件，就在组件里答。后端 open_ask、手机 openAsk 同一套
function openAsk(msgs) {
  for (const m of [...msgs].reverse()) {
    if (adeNote(m)) continue;
    if (m.role === 'user') return null;
    const a = askIn(m.text);
    if (a) return {...a, m};
    if (m.ade?.some(b => ADE.asks(b) && !b.sent)) return null;
  }
  return null;
}
function setTodo(d, c) {
  const box = $('#todocard'); if (!box) return;
  const msgs = d.messages ?? [], last = msgs.findLast(x => !adeNote(x));
  const ok = !c.parent && last?.role === 'assistant' && !pending[c.id];
  const ask = ok ? openAsk(msgs) : null, {m, body, opts, items = []} = ask ?? {};
  let key = m ? c.id.slice(0, 8) + ':' + m.at + ':' + m.text.length : '';
  // 那一节后面又接了别的话：原文不收，免得把后面的话一起藏掉
  box._tail = !!m && m !== last;
  // 正在卡片里打拼音：这会儿重画会把没上屏的字打断，等上屏了再画
  if (tnoteIme && box.contains(document.activeElement)) { tnoteWait = true; return; }
  const none = () => { box._sig = null; box.hidden = true; foldTodoSection(); return setHtml(box, ''); };
  if (todoHidden.has(key)) return none();
  const kept = todoKept[c.id], replied = kept && msgs.some(x => x.role === 'user' && !adeNote(x) && x.at > kept.at);
  // 它没再问，你答了一半还没发：那张卡片接着留着
  const stay = () => { if (!ok || !kept || replied || kept.key === key || todoHidden.has(kept.key)) return none(); key = kept.key; box._tail = true; return drawTodo(box, c, key, kept.at, kept.items); };
  if (!ask || ask.quiet) return stay();
  const pick = opts ? `<div class="todopts">${opts.map(o => `<button class="aopt" data-todo-pick="${esc(`${_t(`选`)} ${o.letter}：${o.title}`)}" data-id="${c.id}"><i>${o.letter}</i><div><b>${esc(o.title)}${o.rec ? _t('<em>推荐</em>') : ''}</b>${o.desc ? `<span>${esc(o.desc)}</span>` : ''}</div></button>`).join('')}</div>` : '';
  if (items.length) return drawTodo(box, c, key, m.at, items, replied);
  box.hidden = false; box._sig = null; box._todo = {key, items, id: c.id, at: m.at};
  const q = opts && body ? noChoiceLines(body) : '';
  const main = opts ? `${q ? `<div class="bubble q">${md(q)}</div>` : ''}${pick}` : `<div class="bubble">${md(body)}</div>`;
  queueMicrotask(foldTodoSection);
  setHtml(box, todoHead(key, opts) + main);
}
const todoHead = (key, opts) => `<div class="todohead">${icon('alert')}<b>${opts ? _t('要你选') : _t('要你做的')}</b><span>${opts ? _t('点一个就发出去，也可以直接在下面写') : ''}</span><button class="link" data-todo-hide="${esc(key)}${_t(`" data-tip="收起">×`)}</button></div>`;
// 一条条的那种卡片。内容没变就一点都不动（不重画，正在打的字、光标都不受影响）
function drawTodo(box, c, key, at, items, replied) {
  const a = document.activeElement, cur = a?.matches?.('.tnote') && box.contains(a) ? {k: a.dataset.tk, s: a.selectionStart, e: a.selectionEnd} : null;
  const kept = todoKept[c.id];
  if (kept?.key === key) {
    items = kept.items;
    // 重开 ADE 之后第一次画：把存着的放回来
    if (!S.todoPicks[key] && !S.todoNotes[key]) { S.todoPicks[key] = {...kept.picks}; S.todoNotes[key] = {...kept.notes}; S.todoExp[key] ??= new Set(kept.exp); S.cardAtts[key] ??= kept.atts; }
  } else if (kept) {
    const m = carryTodo(kept, items, replied);
    items = m.items; S.todoPicks[key] = m.picks; S.todoNotes[key] = m.notes; S.todoExp[key] = m.exp; S.cardAtts[key] = kept.atts;
    if (cur) cur.k = m.map[cur.k];
    keepTodo({key, items, id: c.id, at});
    if (todoKept[c.id]?.key !== key) dropKept(c.id);
  } else if (box._todo?.key === key) items = box._todo.items;
  const same = box._todo?.key === key && box._sig === todoSig(key, items) && box.querySelector('.tform')
    && [...box.querySelectorAll('.tnote')].every(t => t.value === (S.todoNotes[key]?.[t.dataset.tk] ?? ''));
  box._todo = {key, items, id: c.id, at};
  box.hidden = false;
  queueMicrotask(foldTodoSection);
  if (same) return;
  delete box.dataset.html;
  setHtml(box, todoHead(key) + todoForm(key, items));
  box._sig = todoSig(key, items);
  if (cur?.k == null) return;
  const t = box.querySelector(`.tnote[data-tk="${cur.k}"]`);
  if (t && t !== document.activeElement) { t.focus({preventScroll: true}); t.setSelectionRange(cur.s, cur.e); }
}
const todoSig = (key, items) => JSON.stringify([key, items, S.todoPicks[key] ?? {}, [...S.todoExp[key] ?? []]]);
function redrawTodo(box, td) {
  const f = box?.querySelector('.tform'); if (!f) return;
  f.outerHTML = todoForm(td.key, td.items); box._sig = todoSig(td.key, td.items);
}
let tnoteIme = false, tnoteWait = false;
document.addEventListener('compositionstart', e => { if (e.target.matches?.('.tnote')) tnoteIme = true; });
const imeOver = () => { if (!tnoteIme) return; tnoteIme = false; if (tnoteWait) { tnoteWait = false; setTimeout(() => { if (S.detail) setTodo(S.detail, S.detail.conversation); }, 0); } };
document.addEventListener('compositionend', imeOver); document.addEventListener('focusout', imeOver);
document.addEventListener('input', e => {
  const t = e.target; if (!t.matches?.('.tnote')) return;
  (S.todoNotes[t.dataset.tnote] ??= {})[t.dataset.tk] = t.value;
  const box = $('#todocard'), btn = box?.querySelector('[data-tsend]'), notes = S.todoNotes[t.dataset.tnote], picks = S.todoPicks[t.dataset.tnote] ?? {};
  t.rows = noteRows(t.value);
  keepTodo(box?._todo);
  const n = todoDone(picks, notes).size;
  if (btn) btn.disabled = !n;
  const lab = box?.querySelector('.tfoot > span'); if (lab) lab.textContent = n ? `${_t('选了')} ${n} ${_t('项')}` : _t('点选后发送，也可以直接在下面写');
});
// 提问卡里没选项的那题：写的字记下来（不重画卡片，光标不跳），底下「已选 N / M」和「提交」跟着变；回车 = 提交（都答了的话）
document.addEventListener('input', e => {
  const t = e.target; if (!t.matches?.('.ainput') || !asking) return;
  asking.picks[+t.dataset.askText] = t.value.trim() ? {text: t.value} : null;
  const done = asking.picks.filter(answered).length, sb = $('#menucard [data-ask-submit]');
  if (sb) sb.disabled = done !== asking.questions.length;
  const ft = $('#menucard .askfoot > span'); if (ft) ft.textContent = ft.textContent.replace(/\d+ \/ (\d+)/, `${done} / $1`);
});
document.addEventListener('keydown', e => {
  if (!e.target.matches?.('.ainput') || e.key !== 'Enter' || composing(e) || !asking) return;
  e.preventDefault();
  if (asking.picks.every(answered)) answerAsking(null);
});
// 在某一条里写完按回车：还有没回的条目就跳到下一条，全回了才发（想只回一部分，点「发送」）
document.addEventListener('keydown', e => {
  if (!e.target.matches?.('.tnote') || e.key !== 'Enter' || composing(e) || e.shiftKey) return;
  e.preventDefault();
  const box = $('#todocard'), key = e.target.dataset.tnote;
  const picks = S.todoPicks[key] ?? {}, notes = S.todoNotes[key] ?? {};
  const done = k => picks[k] != null && !needNote(picks[k]) || !!notes[k]?.trim();
  const ks = [...new Set([...box.querySelectorAll('[data-tk]')].map(x => x.dataset.tk))];
  const next = ks.find(k => !done(k));
  // 还有「展开这 N 个问题」没点开的：那几个也没回，先去那里
  const fold = box.querySelector('[data-texpand]');
  if (next == null && fold) { fold.focus(); fold.scrollIntoView({block: 'nearest'}); const row = fold.closest('.trow'); if (row) { row.classList.remove('flash'); void row.offsetWidth; row.classList.add('flash'); } return; }
  if (next == null) return box.querySelector('[data-tsend]')?.click();
  const el = box.querySelector(`.tnote[data-tk="${next}"]`) || box.querySelector(`[data-tpick][data-tk="${next}"]`);
  el?.focus(); el?.scrollIntoView({block: 'nearest'});
  const row = el?.closest('.trow'); if (row) { row.classList.remove('flash'); void row.offsetWidth; row.classList.add('flash'); }
});
// 点了会去做事的按钮：转个圈、点第二下不算，直到界面重画（新的按钮）或者 2.5 秒
const BUSY_SEL = '[data-away],[data-send],[data-start],[data-tsend],[data-tpick],[data-todo-pick],[data-task-act],[data-ask-submit],[data-cli-upd],[data-key-press],[data-quick],[data-create],[data-texpand],[data-hfold],[data-codex-reset-ok]';
document.addEventListener('click', e => {
  const b = e.target.closest?.(BUSY_SEL); if (!b || b.disabled) return;
  if (b.classList.contains('busy')) { e.stopImmediatePropagation(); e.preventDefault(); return; }
  b.classList.add('busy'); setTimeout(() => { if (!b.dataset.waiting) b.classList.remove('busy'); }, 2500);
}, true);
// 「我先睡了」：一下把常用的托付交代发出去（不碰线上；按最佳实践自己处理）。右键可以改这句话
const AWAY_DEFAULT = '我睡觉了，按最佳实践来处理问题吧，不要碰线上的代码和配置';
const awayText = () => { try { return localStorage.getItem('away-text') || _t(AWAY_DEFAULT); } catch { return _t(AWAY_DEFAULT); } };
const awayBtn = id => `<button class="mpill away" data-away="${id}" data-tip="${esc(awayText())}" data-tip-sub="${esc(_t('右键改这句话'))}">${icon('moon')}<span class="lbl">${_t('我先睡了')}</span></button>`;
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-away]'); if (!b) return;
  const ta = $('#reply'); if (!ta) return;
  ta.value = (ta.value.trim() ? ta.value.trim() + '\n' : '') + awayText(); sendReply(b.dataset.away);
});
document.addEventListener('contextmenu', e => {
  const b = e.target.closest?.('[data-away]'); if (!b) return;
  e.preventDefault();
  // Tauri 的页面里没有浏览器自带的 prompt()（点了没反应），用自己的弹窗
  modal(`<h3>${_t('点「我先睡了」时发的话')}</h3>
    <textarea id="awaytext" rows="4" style="width:100%;margin:10px 0;resize:vertical">${esc(awayText())}</textarea>
    <div class="foot"><button class="ghost" data-away-reset>${_t('恢复默认')}</button><span style="flex:1"></span><button class="ghost" data-close-modal>${_t('取消')}</button><button class="primary" data-away-save>${_t('保存')}</button></div>`);
  const ta = $('#awaytext'); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length);
  const save = v => { try { v.trim() ? localStorage.setItem('away-text', v.trim()) : localStorage.removeItem('away-text'); } catch {} document.querySelectorAll('[data-away]').forEach(x => x.dataset.tip = awayText()); closeModal(); toast(_t('改好了')); };
  $('[data-away-save]').onclick = () => save(ta.value);
  $('[data-away-reset]').onclick = () => save('');
  ta.addEventListener('keydown', ev => { if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey)) save(ta.value); });
});
// ---------- 输入框打「/」：马上弹出能用的命令（自己写的命令、技能、插件、几个内置的），↑↓ 选，回车 / Tab 填进去，Esc 关 ----------
S.slash = {};   // 「工具|目录」→ [{name, desc}]
const isSlash = t => /^\/[A-Za-z][\w:.-]*(\s|$)/.test(t ?? '');
async function loadSlash(cli, cwd) {
  const k = cli + '|' + (cwd ?? '');
  // 读失败不记（下次再读）；读完了，输入框里还停在「/…」就马上把候选列出来，不用再多打一个字
  if (!S.slash[k]) {
    // 正在读的不再读第二遍（每打一个字都会来问）
    S.slashLoading ??= new Set();
    if (S.slashLoading.has(k)) return [];
    S.slashLoading.add(k);
    const l = await invoke('slash_commands', {cli, cwd: cwd ?? null}).catch(() => null);
    S.slashLoading.delete(k);
    if (!l) return [];
    S.slash[k] = l;
    const ta = document.activeElement;
    if (ta?.matches?.('#prompt,#reply') && /^\/[\w:.-]*$/.test(ta.value)) slashUpdate(ta);
  }
  return S.slash[k];
}
let slash = null;   // {ta, list, i}
function slashCmds(ta) {
  if (ta.id === 'prompt') { const cli = (S.coord ?? {cli: 'claude'}).cli, cwd = S.overview?.projects.find(p => p.id === S.project)?.path; loadSlash(cli, cwd); return S.slash[cli + '|' + (cwd ?? '')] ?? []; }
  const c = S.detail?.conversation; if (!c) return [];
  loadSlash(c.cli, c.cwd);
  return S.slash[c.cli + '|' + (c.cwd ?? '')] ?? [];
}
function slashUpdate(ta) {
  const v = ta.value, m = v.match(/^\/([\w:.-]*)$/);
  // 只在开头打 / 、还在打第一个词的时候提示（「/Users/…」这种路径后面跟着 /，不会出）
  if (!m || ta.selectionStart !== v.length) return slashClose();
  const q = m[1].toLowerCase(), all = slashCmds(ta);
  const list = [...all.filter(c => c.name.toLowerCase().startsWith(q)), ...all.filter(c => !c.name.toLowerCase().startsWith(q) && (c.name.toLowerCase().includes(q) || c.desc.toLowerCase().includes(q)))].slice(0, 8);
  if (!list.length) return slashClose();
  slash = {ta, list, i: Math.min(slash?.ta === ta ? slash.i : 0, list.length - 1)};
  slashRender();
}
function slashRender() {
  let el = $('#slashpop'); if (!el) { el = Object.assign(document.createElement('div'), {id: 'slashpop'}); document.body.append(el); }
  el.innerHTML = slash.list.map((c, i) => `<button class="${i === slash.i ? 'on' : ''}" data-slash="${i}"><code>/${esc(c.name)}</code><span>${esc(c.desc)}</span></button>`).join('')
    + _t('<div class="slashtip">↑↓ 选　回车 / Tab 填进去　Esc 关</div>');
  const r = slash.ta.getBoundingClientRect();
  el.style.left = r.left + 'px'; el.style.width = Math.min(r.width, 640) + 'px';
  el.style.bottom = (innerHeight - r.top + 6) + 'px'; el.hidden = false;
}
function slashClose() { slash = null; const el = $('#slashpop'); if (el) el.hidden = true; }
function slashPick(i) {
  const c = slash?.list[i]; if (!c) return;
  const ta = slash.ta; ta.value = '/' + c.name + ' '; ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length);
  slashClose();
  // 走一遍输入事件：草稿、发送按钮、常用的话都跟着更新（切走再回来不会变回补全前的样子）
  ta.dispatchEvent(new Event('input', {bubbles: true}));
}
// 弹层开着时吃掉 ↑↓ / 回车 / Tab / Esc；Shift+回车照常换行
function slashKey(e) {
  if (!slash || e.target !== slash.ta) return false;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); slash.i = (slash.i + (e.key === 'ArrowDown' ? 1 : -1) + slash.list.length) % slash.list.length; slashRender(); return true; }
  if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') { e.preventDefault(); slashPick(slash.i); return true; }
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); slashClose(); return true; }
  return false;
}
document.addEventListener('mousedown', e => { const b = e.target.closest('#slashpop [data-slash]'); if (b) { e.preventDefault(); slashPick(+b.dataset.slash); } });

// 当前会话占了多少上下文：输入框底栏右边一小块，快满了变橙（满了 CLI 会自动压缩，之前的细节只剩摘要）
function ctxHtml(x) {
  if (!x?.window) return '';
  const pct = Math.min(100, Math.round(x.used / x.window * 100));
  const k = n => n >= 1e6 ? (n / 1e6).toFixed(n % 1e6 ? 1 : 0) + 'M' : Math.round(n / 1000) + 'k';
  const at = S.compactAt;
  return `<button class="ctxhud ${pct >= (at || 80) ? 'hot' : ''}${_t(`" data-ctx-menu data-tip="上下文用了`)} ${k(x.used)} / ${k(x.window)}" data-tip-sub="${at ? `${_t(`用到`)} ${at}${_t(`% 自动压缩`)}` : _t('快满了才自动压缩')}${_t(`，压缩后之前的细节它只记得摘要。点了改"><i style="width:`)}${pct}%"></i><b><span class="lbl">${_t(`上下文`)} </span>${pct}%</b></button>`;
}
// 点上下文：选用到多少就压缩（所有任务一个设置），或者现在就压
function ctxMenu(el) {
  document.querySelector('.menu')?.remove();
  const r = el.getBoundingClientRect(), at = S.compactAt ?? null;
  const opts = [[null, _t('各家默认（快满了才压）')], [50, _t('用到 50% 就压')], [60, _t('用到 60% 就压')], [70, _t('用到 70% 就压')], [80, _t('用到 80% 就压')], [90, _t('用到 90% 就压')]];
  const m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu'});
  m.innerHTML = `<div class="mhead">${_t(`什么时候自动压缩（所有任务）`)}</div>`
    + opts.map(([v, l]) => `<button data-ctx-at="${v ?? ''}" class="${v === at ? 'on' : ''}">${l}${v === at ? icon('check') : ''}</button>`).join('')
    + `<div class="msep"></div><button data-ctx-now>${_t(`现在就压缩这个任务`)}</button>`;
  document.body.append(m);
  m.style.left = Math.max(8, Math.min(r.right - m.offsetWidth, innerWidth - m.offsetWidth - 8)) + 'px';
  m.style.top = Math.max(8, r.top - m.offsetHeight - 6) + 'px';
  m.addEventListener('click', async e => {
    const b = e.target.closest('button'); if (!b) return;
    m.remove();
    if ('ctxNow' in b.dataset) {
      const id = S.detail?.conversation?.id;
      if (!id) return;
      if (working(S.detail.conversation)) return toast(_t('它在干活，等这一轮停下来再压'));
      return sendReply(id, '/compact');
    }
    const v = b.dataset.ctxAt ? +b.dataset.ctxAt : null;
    const was = S.compactAt, put = x => { S.compactAt = x; setHtml($('#ctxhud'), ctxHtml(S.detail?.context)); };
    put(v);
    try {
      await invoke('set_compact_at', {pct: v}).catch(err => { put(was); throw err; });
      toast(v ? `${_t(`上下文用到`)} ${v}${_t(`% 就压缩：Claude 新开的终端自己压；已经开着的、Codex、Gemini 由 ADE 在它闲下来时替它压`)}` : _t('改回各家默认：快满了才压'));
    } catch (err) { toast(String(err)); }
  });
}
// 最后一条回复说要接着做（「我这边继续 / 剩下的我来 / 你不用管」），可这一轮已经停了、也没有在跑的人和命令、没在问你
// 你最后说的那句后面什么都没有、过了 20 秒它也没在干活
function unanswered(c, now) {
  const m = S.detail?.conversation?.id === c.id ? S.detail.messages?.at(-1) : null;
  return (m?.role === 'user' || m?.from && m.from !== 'ade') && m.at > 0 && now - m.at > 20_000 && !c.jobs?.length;
}
function saidWillGoOn(c) {
  if (working(c) || c.status === 'bgrun' || c.status === 'wait' || c.jobs?.length) return false;
  // 已经有要你处理的（要你定 / 在等你确认）：那才是现在该看的，不再说「它说要接着做」
  if (c.attention || attnOf(c).length) return false;
  const m = S.detail?.conversation?.id === c.id ? S.detail.messages?.at(-1) : null;
  if (m?.role !== 'assistant' || todoOf(m.text)) return false;
  const end = m.text.trim().slice(-80);
  if (/[?？]/.test(end) || /等你|你确认|你定/.test(end)) return false;
  // 只看最后几句里「我（接下来）继续做 / 剩下的我来」那一句：
  // 有条件（如果 / 等你… / 你同意后）、已经做完（完成了 / 做完了）、在等你叫它（暂停 / 叫我接着）的都不算
  const go = /(我(这边|这里)?(会|再|马上|接下来)?(继续|接着)(做|推进|完成|处理|改|跑)?|我(马上|这就)(开始|去)|剩下的(我来|由我)|\bI'?ll (continue|keep going|carry on|proceed|finish)\b|\bI will (continue|keep going|carry on|proceed)\b|\bleave the rest to me\b)/i;
  const sents = m.text.slice(-400).split(/(?<=[。！!；;\n])|(?<=\.\s)/).map(x => x.trim()).filter(Boolean);
  const hit = [...sents].reverse().find(x => go.test(x));
  if (!hit) return false;
  if (/如果|若|要是|假如|等你|你同意|你确认|确认后|\bif\b|\bonce you\b|\bwhen you\b/i.test(hit)) return false;
  if (/完成了|已完成|做完了|已经(做|改|跑)完|也完成|\b(done|finished|completed)\b/i.test(hit)) return false;
  if (/暂停|先停|停在这|(叫|让|找|喊|通知)我(再)?(接着|继续)|随时(叫|找)我|\b(paused|on hold|let me know when|ping me when|waiting for)\b/i.test(m.text.slice(-400))) return false;
  return true;
}
// 连不上模型时 CLI 报的英文，换成一句中文；认不出的照原样（跟 neterr.rs 的 why 一致）
const NET_WHY = [[/firewall|ECONNREFUSED/i, '连接被拦下了，可能是代理没开或防火墙拦截'], [/mid-response|stopped arriving|connection lost/i, '回复到一半断了'], [/went to sleep/i, '电脑睡着，回复断了'], [/proxy/i, '代理连不上'],
  [/overloaded|\b529\b/i, '模型那边太忙'], [/rate limit|too many requests|\b429\b/i, '请求太多，被限流了'], [/internet|network|ENET|ECONN|ETIMEDOUT|timed? ?out|connection (error|failed|dropped)/i, '网络不通'], [/internal server error|\b50[0234]\b/i, '模型服务出错']];
const netWhy = t => { const hit = NET_WHY.find(([re]) => re.test(t)); return hit ? _t(hit[1]) : t.replace(/^API Error: /, ''); };
// 出问题的三种：终端报错（「出错了」）、连不上正在自己重试（「重连中」）、半天没动静（「没动静」，后面写着屏幕停在哪，不用自己去翻终端）
const probBadge = id => { const L = S.live[id]; return L?.problem ? `<span class="err${L.problem_kind === 'retry' ? ' wait' : ''}">${L.problem_kind === 'retry' ? _t('重连中') : L.problem_kind === 'stall' ? _t('没动静') : _t('出错了')}</span>` : ''; };
const probText = L => _tb(L.problem_kind === 'error' ? _t('出错了：') + L.problem : L.problem);
function jobsHtml(c) {
  const jobs = convOf(c.id)?.jobs ?? c.jobs ?? [];
  if (!jobs.length) return '';
  return `<div class="jobbar">${icon('terminal')}<div class="jl"><b>${_t(`后台在跑`)} ${jobs.length} ${_t(`条命令`)}</b>${jobs.map(j => `<div class="jr"><code title="${esc(j.cmd)}">${esc(j.cmd)}</code><span>${_t(`已跑`)} ${dur(j.secs * 1000)}</span></div>`).join('')}</div><button class="ghost sm" data-drawer>${_t(`看终端`)}</button></div>`;
}
// 要你处理的：新冒出来的弹一下（同一件事只弹一次）。记在本机（ADE 重启不再弹一遍）；
// 它干活时这一条会暂时没了，又回来的不算新事（消失 30 分钟以后再冒出来才算）；正开着的那个任务不弹（输入框上面已经有横条）
const attnSeen = new Map(Object.entries(savedMap('attn-seen')));
const attnKind = a => String(a).replace(/\d+/g, '#');
function noticeAttention(convs) {
  let first = null;
  const fresh = [], now = Date.now(), open = S.detail?.conversation?.id;
  for (const c of convs.filter(c => c.attention && !c.archived)) {
    const k = attnKind(c.attention), seen = attnSeen.get(c.id);
    attnSeen.set(c.id, {k, at: now});
    if (seen?.k === k) continue;
    if (c.id === open || c.parent === open) continue;
    const who = c.parent ? `「${c.role || _t('子任务')}」${subTitle(c)}` : `「${c.title.slice(0, 20)}」`;
    first ??= c.id;
    fresh.push(`${who} ${_t(`要你处理：`)}${c.attention.replace(/^(在等你确认|要你登录或授权)[：:]?/, '$1 ')}`);
  }
  // 一次冒出好几个：合成一条，不然只看得到最后一个
  if (fresh.length) toastAct(fresh.length === 1 ? fresh[0] : `${fresh.length} ${_t('个任务要你处理')}：${fresh.join('；')}`, _t('去处理'), () => goTask(first), 'attn');
  for (const [id, v] of attnSeen) if (now - (v?.at ?? 0) > 30 * 60e3) attnSeen.delete(id);
  try { localStorage.setItem('attn-seen', JSON.stringify(Object.fromEntries(attnSeen))); } catch {}
}
// 「去处理」：到那个任务，页面上认得出的确认就在输入框上面闪一下；认不出的直接打开它的终端去点
async function goAttention(id) {
  if (S.sel !== id) await open(id);
  menuSig = null; await pollMenu(id);
  // 先找能直接点的：输密码的卡、确认 / 提问卡，再是「要你做的」卡；都没有（登录、认不出的确认）才打开它的终端
  const card = [$('#secretcard .scard'), $('#apcards .rc-ask'), $('#menucard'), $('#todocard')].find(x => x && !x.hidden);
  card?.querySelector('form input')?.focus();
  if (card) { card.scrollIntoView({block: 'center'}); card.classList.remove('flash'); void card.offsetWidth; card.classList.add('flash'); }
  else if (convOf(id)?.terminal) await toggleDrawer(true, false, true);  // 要去它自己的窗口里点
  else toast(_t('它的终端没开着：在输入框里接着跟它说就行'));
}
// 一个任务连同它派出去的人里，要你处理的
const attnOf = c => (S.overview?.conversations ?? []).filter(x => x.attention && !x.archived && (x.id === c.id || x.parent === c.id || convOf(x.parent)?.parent === c.id));
// 「要你处理」横条：本机任务放在输入框上面（翻到哪都看得见），远程任务放在页面顶上
function renderAttn(c) {
  const near = !c.host && S.detail?.conversation?.id === c.id ? $('#attnnear') : null;
  if ($('#attnbox')) setHtml($('#attnbox'), near ? '' : attnBanner(c));
  if (near) setHtml(near, attnBanner(c));
}
// 列表里那个「!」：鼠标停上去写清是谁、为什么要你处理
const attnTip = c => attnOf(c).map(x => (x.id === c.id ? '' : `「${x.role || _t('子任务')}」`) + x.attention).join('\n');
const stIconOf = (c, st) => stIcon(st, st === 'attn' ? attnTip(c) : '');
function attnBanner(c) {
  // 输入框上面已经有这个确认 / 提问的卡片（能直接点）：横条里不再重复说这一条
  const card = $('#menucard'), carded = card && !card.hidden ? (shownMenu?.id ?? asking?.id) : null;
  // 「要你做的」卡片正摆在下面：横条里不再说「要你定 N 件」
  const todo = $('#todocard'), todoed = todo && !todo.hidden ? todo._todo?.id : null;
  // 「要你定 N 件」说的是它上一条话：你已经回了（在发 / 它又在干活了）就不再提，不等后台重算
  const answered = x => working(convOf(x.id) ?? x) || !!pending[x.id] || (x.id === S.detail?.conversation?.id && S.detail?.messages?.at(-1)?.role === 'user');
  // 自己卡住了：输入框上面那行已经写着，还带「让它继续」
  const STUCK = /^卡住了|^Stuck/;
  const DECIDE = /^要你定|^\d+ decisions? for you|^Decisions? for you/i;
  // 刚在卡片上点了确认：后台状态要过几秒才更新，这几秒里横条别再喊同一个确认
  const justPicked = x => S.menuPicked?.[x.id] && Date.now() - S.menuPicked[x.id] < 8000;
  // 要输密码的卡片就摆在上面（自己的、派出去的都在），或者刚输完还没刷新：横条不再说一遍
  const typed = x => /^要你输一下|^Needs your input/.test(x.attention) && (!!$('#secretcard .scard') || Date.now() - (S.secretAt ?? 0) < 8000);
  // 接待里等你同意的，卡片就摆在上面；刚点过的，后台过几秒才更新
  const approved = x => x.role === RECEPT_ROLE && /等你[批同]/.test(x.attention) && (!!$('#apcards .rc-ask') || Date.now() - (S.apAt ?? 0) < 8000);
  const list = attnOf(c).filter(x => !typed(x) && !approved(x) && !(x.id === c.id && STUCK.test(x.attention)) && !((x.id === carded || justPicked(x)) && /^在等你确认|^在问你|^Waiting for|^Asking you/.test(x.attention)) && !(DECIDE.test(x.attention) && (x.id === todoed || x.id === c.id || answered(x)))); if (!list.length) return '';
  return `<div class="attnbar">${icon('st-attn')}<div class="at"><b>${_t(`要你处理`)}</b>${list.map(x => `<div class="ar"><span>${x.id === c.id ? '' : `「${esc(x.role || _t('子任务'))}」${esc(subTitle(x))}：`}${esc(x.attention)}</span><button class="primary sm" data-attn-go="${x.id}${_t(`">去处理`)}</button></div>`).join('')}</div></div>`;
}
// 状态图标：在干活转圈，等子任务、等你回复、没在跑、交回了、在问各一个图标
// 在干活不用图标：一个实心点加一圈慢慢散开的光（「正在进行」），比 14px 的小图形干净
const stIcon = (st, tip) => `<span class="st ${st}" data-tip="${tip ? esc(tip) : STATUS_ALL[st] ?? ''}">${st === 'busy' ? '<i class="pulse"></i>' : icon('st-' + st)}</span>`;

// 图标统一用 Lucide（vendor/icons.js），24 网格、圆角线头，粗细在 CSS 里统一
// 学士帽：写成专业 prompt
ICONS.expert = '<path d="M12 4 2.5 9 12 14l9.5-5L12 4z"/><path d="M6.5 11.3V16c1.6 1.6 3.4 2.4 5.5 2.4s3.9-.8 5.5-2.4v-4.7"/><path d="M21.5 9v5.5"/>';
ICONS.recall = '<path d="M8.5 5 4 9.5 8.5 14"/><path d="M4.5 9.5h10a5 5 0 0 1 0 10H9"/>';
const icon = (n, cls = '') => `<svg class="i ${cls}" viewBox="0 0 24 24" aria-hidden="true">${ICONS[n] ?? ''}</svg>`;

// ---------- 时间 ----------
function when(ms) {
  if (!ms) return '';
  const d = new Date(ms), now = new Date(), diff = (now - d) / 1000;
  if (diff < 60) return _t('刚刚');
  if (diff < 3600) return `${Math.floor(diff / 60)} ${_t(`分钟前`)}`;
  const hm = d.toTimeString().slice(0, 5);
  if (d.toDateString() === now.toDateString()) return hm;
  const y = new Date(now); y.setDate(now.getDate() - 1);
  if (d.toDateString() === y.toDateString()) return `${_t(`昨天`)} ${hm}`;
  return `${d.getMonth() + 1}-${String(d.getDate()).padStart(2, '0')}`;
}

// ---------- 简单 Markdown：代码块、标题、列表、行内代码、加粗 ----------
const inline = s => esc(s).replace(/`([^`]+)`/g, (m, c) => { const r = runBtn(c, true); return r ? `<span class="runwrap"><code>${c}</code>${r}</span>` : `<code>${c}</code>`; }).replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>')
  .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="#" data-url="$2" data-tip="$2">$1</a>')
  .replace(/(^|[\s（(：:，,、])(https?:\/\/[^\s<>"）)，。、]+)/g, '$1<a href="#" data-url="$2">$2</a>')
  // [文字](<带空格的路径>)：尖括号是 Markdown 的写法，不是路径的一部分（esc 之后是 &lt; &gt;）
  .replace(/\[([^\]]+)\]\(&lt;((?!https?:)(?:(?!&gt;).)+)&gt;\)/g, '<a href="#" data-file="$2">$1</a>')
  .replace(/\[([^\]]+)\]\(((?!https?:)[^)\s]+)\)/g, '<a href="#" data-file="$2">$1</a>')
  .replace(/(^|[\s（(：:，,、`>])((?:\/|~\/)[^\s<>"`）)，。、；]+\.(?:md|txt|json|ya?ml|toml|csv|log|html?|png|jpe?g|gif|webp|svg|mp4|webm|mov))(?=$|[\s<）)，。、；`])/gi, '$1<a href="#" data-file="$2">$2</a>');
// 够用的 Markdown：标题（两级）、列表、表格、引用、分隔线、代码块
// 主任务派活的原话：「----」包起来的是引用（用户的要求、它交回的原话），排成引用块；「做法：」这类开头加粗
// 引用的原文按 Markdown 排（列表、编号步骤都保留），「【改动文件清单】」这种整行当小标题
function briefHtml(t) {
  const out = [], buf = [];
  let inQ = false;
  const label = l => {
    const m = l.match(/^([^：:~/]{2,12})[：:]\s*(.*)$/);
    return m && !/^\s|^https?$/.test(m[1]) ? `**${m[1].trim()}**：${m[2]}` : l;
  };
  const flush = () => {
    if (!buf.length) return;
    const text = buf.join('\n').replace(/\n{3,}/g, '\n\n').trim();
    if (text) out.push(inQ ? `<div class="bq">${md(text.replace(/^\s*【([^】]{1,40})】\s*$/gm, '**$1**'))}</div>` : md(text.split('\n').map(label).join('\n')));
    buf.length = 0;
  };
  for (const l of t.split('\n')) {
    if (/^\s*-{3,}\s*$/.test(l)) { flush(); inQ = !inQ; continue; }
    buf.push(l);
  }
  flush();
  return out.join('');
}
// 回复里的任务编号（「cd963bdb」这种 8 位）：是 ADE 里的任务就做成链接，点了打开那个任务
function linkIds(html) {
  return html.replace(/<code>([0-9a-f]{8})<\/code>/g, (m, id) => {
    const c = (S.overview?.conversations ?? []).find(x => x.id.startsWith(id));
    return c ? `<a href="#" class="tid" data-open="${c.id}" data-tip="${esc(c.role ? c.role + '：' : '')}${esc(c.title)}"><code>${id}</code></a>` : m;
  });
}
// 看着像一条 shell 命令（一行、常见命令开头）：后面放个小「!」，点了用 ! 在这个任务的终端里直接跑，输出它也看得到
const CMD_WORDS = new Set('bash sh zsh source cd npm npx pnpm yarn bun node deno python python3 pip pip3 uv git gh brew open make cargo go swift xcodebuild xcrun chmod cat tail head grep rg curl docker kubectl adb flutter gradle mvn java ssh scp rsync tar unzip mkdir cp mv lsof kill pkill env export ade codex claude agy gemini'.split(' '));
// 名单里没有的命令看写法：英文小写开头、带「-x / --xx」参数，或者 for … done 这种整句；前面可以有 A=b
const cmdShape = t => {
  const b = t.replace(/^(?:[A-Z_][A-Z0-9_]*=(?:"[^"]*"|'[^']*'|\S*)\s+)+/, '');
  if (/^(for|while|until)\s.+;\s*do\s.+;\s*done\b/.test(b) || /^if\s.+;\s*then\s.+;\s*fi\b/.test(b)) return true;
  return /^[a-z][a-z0-9._+-]*\s/.test(b) && !/^(select|insert|update|delete|alter|create|drop|with|const|let|var|return|import|from|def|class|function|error|warning|usage)\s/.test(b) && /\s-{1,2}[a-zA-Z][\w-]*(?=[\s=]|$)/.test(b) && !/[\u4e00-\u9fff]/.test(b.replace(/"[^"]*"|'[^']*'/g, '').replace(/\s#.*$/, ''));
};
// 命令块并成一行才能用「!」跑：续行接起来，一行一条的用「;」隔开。有 heredoc、引号跨行、行尾注释的并了会变样，不给按钮
function oneLine(t) {
  const ls = t.replace(/\\\n\s*/g, ' ').split('\n').map(l => l.trim().replace(/^\$\s+/, '')).filter(l => l && !l.startsWith('#'));
  if (ls.length < 2) return ls[0] ?? '';
  if (ls.some(l => /<<|\s#/.test(l) || (l.match(/"/g)?.length ?? 0) % 2 || (l.match(/'/g)?.length ?? 0) % 2)) return null;
  return ls.reduce((a, l) => a + (/(\||&&|&|;|\bdo|\bthen|\belse|[{(])$/.test(a) ? ' ' : '; ') + l);
}
// 代码块：写明是 shell 的都算命令；写明是别的语言的不算；没写的看写法（多行的每一行都得像）
function blockCmd(code, lang) {
  // 它自己写了「! 命令」：就是让你跑的，去掉 ! 当 shell 命令，不用再猜像不像
  if (BANG.test(code)) { code = code.replace(/^\s*!\s*/gm, ''); lang ||= 'sh'; }
  lang = lang.trim().toLowerCase().split(/\s/)[0];
  if (lang && !/^(sh|bash|zsh|shell|console|terminal|shell-session)$/.test(lang)) return '';
  const one = oneLine(code); if (!one || one.length > 4000 || /<[^\s<>|&;]*[\u4e00-\u9fff][^<>]*>/.test(one)) return '';
  if (lang) return one;
  const ls = code.replace(/\\\n\s*/g, ' ').split('\n').map(l => l.trim()).filter(l => l && !l.startsWith('#'));
  return isCmd(one) && (ls.length < 2 || cmdShape(one) && /^(for|while|until|if)\s/.test(one) || ls.every(l => isCmd(l))) ? one : '';
}
// 「! 命令 参数」；「!important」「!=」这种不算
const BANG = /^\s*!\s*[A-Za-z_.\/~][\w.\/~=-]*\s+\S/;
// 只认真正能跑的一行：常见命令 + 至少一个参数（「bash 3.2」「/bin/bash」「git」这种提到名字的不算）；./xxx 也算
const isCmd = t => {
  if (t.length > 2000 || t.includes('\n')) return false;
  if (/^\.\/\S/.test(t)) return true;
  const w = t.split(/\s+/);
  if (w.length < 2 || !(CMD_WORDS.has(w[0]) || cmdShape(t))) return false;
  if (/^v?\d+(\.\d+)*[a-z]?$/i.test(w[1])) return false;                  // bash 3.2、node 18
  if (['bash', 'sh', 'zsh', 'source'].includes(w[0])) return /^-c$|\/|\.(sh|bash|zsh)$/.test(w[1]);
  return true;
};
// 句子里夹着的命令（`swift test`、`bash .../start.sh`）多半是在说它，不是让你跑：行内的要带路径 / 参数、不能有省略号才给「!」
const isInlineCmd = t => isCmd(t) && !/\.\.\.|…/.test(t) && /\s(-{1,2}\w|\.{0,2}\/|~\/)/.test(t);
const bangBtn = t => t ? `<button class="runbang" data-bang="${esc(t)}" data-tip="${_t('用 ! 在这个任务的终端里跑')}" data-tip-sub="${_t('输出它也看得到')}">!</button>` : '';
const runBtn = (h, inline) => { const t = h.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&').trim(); if (BANG.test(t)) return bangBtn(t.replace(/^!\s*/, '')); return bangBtn((inline ? isInlineCmd(t) : isCmd(t)) ? t : ''); };
function md(text) {
  const out = [];
  const langs = [...String(text).matchAll(/```([^\n]*)\n?/g)].map(x => x[1]);
  String(text).split(/```[^\n]*\n?/).forEach((part, i) => {
    if (i % 2) {
      const src = part.replace(/\n$/, ''), lang = langs[i - 1] ?? '', blk = lang.trim().toLowerCase() === 'ade' ? ADE.place(src) : null;
      if (blk) { out.push(blk); return; }
      out.push(`<pre class="code"><button class="cpy" data-code-copy aria-label="${_t('复制')}" data-tip="${_t('复制')}">${icon('copy')}</button>${ADE.code(src, lang) ?? `<code>${esc(src)}</code>`}${bangBtn(blockCmd(part.trim(), langs[i - 1] ?? ''))}</pre>`); return; }
    let para = [], list = null, table = null, quote = [], m;
    const flushP = () => { if (para.length) out.push('<p>' + para.map(inline).join('<br>') + '</p>'); para = []; };
    // 列表按缩进分层：list 是最外层，下级挂在上一项的 kids 里，open 是现在开着的各层
    let open = [];
    const listHtml = l => `<${l.t}${l.start > 1 ? ` start="${l.start}"` : ''}>${l.items.map(x => `<li>${x.lines.map(inline).join('<br>')}${x.kids.map(listHtml).join('')}</li>`).join('')}</${l.t}>`;
    const flushL = () => { if (list) out.push(listHtml(list)); list = null; open = []; };
    const flushT = () => {
      if (table) {
        const cells = r => r.replace(/^\s*\|/, '').replace(/\|\s*$/, '').split('|').map(c => inline(c.trim()));
        const [head, ...rows] = table.filter(r => !/^\s*\|?\s*:?-{2,}/.test(r));
        out.push(ADE.table(cells(head), rows.map(cells)));
      }
      table = null;
    };
    const flushQ = () => { if (quote.length) out.push(`<blockquote>${quote.map(inline).join('<br>')}</blockquote>`); quote = []; };
    const flush = () => { flushP(); flushL(); flushT(); flushQ(); };
    const item = (t, x, n, ind) => {
      flushP(); flushT(); flushQ();
      while (open.length > 1 && ind < open.at(-1).ind) open.pop();
      let top = open.at(-1);
      const fresh = {t, items: [], start: n ?? 1, ind};
      if (!top) open = [top = list = fresh];
      else if (ind >= top.ind + 2) { top.items.at(-1).kids.push(fresh); open.push(top = fresh); }
      else if (top.t !== t) {
        if (open.length > 1) { open.pop(); open.at(-1).items.at(-1).kids.push(fresh); open.push(top = fresh); }
        else { flushL(); open = [top = list = fresh]; }
      }
      top.items.push({lines: [x], kids: []});
    };
    const indent = l => l.match(/^\s*/)[0].replace(/\t/g, '    ').length;
    for (const line of part.split('\n')) {
      if (!line.trim()) { flushP(); flushT(); flushQ(); }      // 各项之间空一行的还是同一个列表
      else if (/^\s*\|.*\|\s*$/.test(line)) { flushP(); flushL(); flushQ(); (table ??= []).push(line); }
      else if (/^\s*([-*_])\s*\1\s*\1[\s\1]*$/.test(line)) { flush(); out.push('<hr>'); }
      else if ((m = line.match(/^(#{1,6})\s+(.*)/))) { flush(); out.push(m[1].length <= 2 ? `<h3>${inline(m[2])}</h3>` : `<h4>${inline(m[2])}</h4>`); }
      else if ((m = line.match(/^\s*>\s?(.*)/))) { flushP(); flushL(); flushT(); quote.push(m[1]); }
      else if ((m = line.match(/^\s*[-*•]\s+(.*)/))) item('ul', m[1], 1, indent(line));
      else if ((m = line.match(/^\s*(\d+)[.)]\s+(.*)/))) item('ol', m[2], +m[1], indent(line));
      else if (list && indent(line) >= open[0].ind + 2 && !open.at(-1).items.at(-1).kids.length) open.at(-1).items.at(-1).lines.push(line.trim());
      else { flushL(); flushT(); flushQ(); para.push(line); }
    }
    flush();
  });
  return linkIds(out.join(''));
}

// ---------- 外观 ----------
const themeBase = t => THEMES.find(x => x[0] === t)?.[2];
// 只换颜色，不记下来（预览也走这里）。跟随系统：白天用你上次选的那种浅色，晚上用上次选的那种深色
function paintTheme(t) {
  const el = document.documentElement.dataset, base = themeBase(t);
  if (base) { el.theme = base; el.skin = t; }
  else {
    const b = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'; let last = null;
    try { last = localStorage.getItem('skin-' + b); } catch {}
    delete el.theme; el.skin = themeBase(last) === b ? last : b;
  }
  for (const x of terms.values()) x.term.options.theme = termTheme(x.shell);
}
function applyTheme(t) {
  const base = themeBase(t); if (!base) t = 'system';
  S.theme = t; clearTimeout(themeTry.timer); themeTry.on = null;
  if (base) { try { localStorage.setItem('skin-' + base, t); } catch {} }
  paintTheme(t);
  // 左下角「外观」那一行跟着改（不然换了浅色还写着「深色」）
  try { renderSettings(); } catch {}
}
// 外观面板：鼠标停在（或键盘走到）哪种上，整个界面先变成那样给你看；移开就变回来，点了才算换
const themeTry = {on: null, timer: 0};
function tryTheme(t) {
  if (t === themeTry.on) return;
  clearTimeout(themeTry.timer); themeTry.on = t;
  themeTry.timer = setTimeout(() => paintTheme(t ?? S.theme), 90);   // 快速划过时不一路闪
}
for (const ev of ['pointerover', 'focusin']) document.addEventListener(ev, e => {
  const t = e.target.closest?.('#pop button[data-theme]')?.dataset.theme ?? null;
  if (t || themeTry.on) tryTheme(t);
});
document.documentElement.addEventListener('pointerleave', () => { if (themeTry.on) tryTheme(null); });
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => applyTheme(S.theme));

function toggleFocus(on = !document.body.classList.contains('focus')) {
  document.body.classList.toggle('focus', on);
  try { localStorage.setItem('focus', on ? '1' : ''); } catch {}
  renderTabs();
}

// ---------- 数据 ----------
const projectOf = id => S.overview?.projects.find(p => p.id === id);
// 「在干活」才算在跑；进程开着在等你的不算
const busyIn = id => S.overview?.conversations.filter(c => c.project === id && !c.archived && (working(c) || c.status === 'bgrun' || c.jobs?.length)).length ?? 0;
const convOf = id => S.overview?.conversations.find(c => c.id === id);
let lastOverview = '';

// 改标签、改名、归档、移动、删除：先在页面上改好，再去存，不等总览整个重读一遍。
// 存的同时可能有一次总览正读到一半，拿回来的还是旧的：凡是存好之前开始读的，都把改动再盖上去，免得闪回去
const changes = [];
const withChanges = (ov, from) => {
  for (let i = changes.length; i--;) if (changes[i].done && Date.now() - changes[i].done > 30000) changes.splice(i, 1);
  for (const x of changes) if (!x.done || x.done >= from) x.apply(ov);
  return ov;
};
function redrawList() {
  if (S.detail) withChanges({projects: [], conversations: [S.detail.conversation]}, 0);
  S.trash = S.overview.trash ?? S.trash;
  lastOverview = lastDetail = ''; renderRail(); renderItems(); renderTabs();
}
async function change(apply, job) {
  const x = {apply}, before = structuredClone(S.overview), conv = S.detail && structuredClone(S.detail.conversation), at = S.ovAt;
  changes.push(x); apply(S.overview); redrawList();
  try { await job(); x.done = Date.now(); }
  catch (e) {
    changes.splice(changes.indexOf(x), 1);
    if (S.ovAt === at) S.overview = before;
    if (conv && S.detail?.conversation.id === conv.id) S.detail.conversation = conv;
    redrawList(); refreshOverview(); throw e;
  }
  refreshOverview(); refreshDetail();
}
const edit = (id, f) => ov => { const c = ov.conversations.find(c => c.id === id); if (c) f(c); };
async function refreshOverview() {
  const from = Date.now();
  try {
    const [ov, trash, moved] = await Promise.all([invoke('overview'), invoke('trash_list').catch(() => S.trash ?? []), invoke('moved_tasks').catch(() => S.moved ?? {})]);
    if (from < (S.ovAt ?? 0)) return;   // 比它晚开始读的已经画上了
    S.ovAt = from; ov.trash = trash; S.moved = moved; withChanges(ov, from); S.trash = ov.trash;
    const shown = ov.conversations.map(c => shownStatus(c, ov.conversations));
    ov.conversations.forEach((c, i) => { c.run = c.status; c.status = shown[i]; });
    S.overview = ov;
    noticeAttention(ov.conversations);
    // 「要你处理」横条跟着总览刷：处理完了马上消失，不等页面重画
    const sc = S.sel && convOf(S.sel); if (sc) { renderAttn(sc); loadApprovals(sc.id); }
    // 远程交接的进展、Git 信息跟着总览刷（本机对话没变时也要更新：远程那边做完了，这里不能一直写「正在做」）
    const scp = sc && projectOf(sc.project)?.path;
    if (scp && !sc.host) { loadGit(scp).then(ch => { if (ch) renderBody(); }); if (S.git[scp]) pollHandoff(scp); }
    // 它或者它派出去的人弹了确认 / 刚处理完：确认卡跟着总览刷，不等对话内容变了才刷（不然总览有提醒、输入框上面却没卡片）
    const shownCard = !$('#menucard')?.hidden;
    if (sc?.terminal && (attnOf(sc).length || shownCard)) pollMenu(sc.id);
    if (sc && $('#feedbox') && S.detail?.conversation?.id === sc.id) setHtml($('#feedbox'), feedHtml({...S.detail.conversation, jobs: sc.jobs, status: sc.status, run: sc.run, attention: sc.attention}));
    if (!projectOf(S.project)) S.project = ov.projects[0]?.id ?? null;
    // 刚打开 ADE：直接打开当前项目最近的任务
    if (!S.booted) {
      S.booted = true;
      const t = !S.sel && latestTask(S.project);
      if (t) { S.tabs.push(t); S.sel = t; lastDetail = ''; setTimeout(refreshDetail); }
    }
    document.body.classList.toggle('no-project', !ov.projects.length);
    const key = JSON.stringify([ov.projects, ov.conversations, S.project]);
    if (key !== lastOverview) { lastOverview = key; renderRail(); renderItems(); renderTabs(); }
    if (!ov.projects.length && !S.sel) renderBody();
  } catch (e) { toast(_t('读取任务失败：') + e); }
}

let lastDetail = '';
// 对话很长时只读末尾一段：上面给个「更早还有对话 · 往前看」，点一下多读 200 条（不点就不读，几十 MB 的记录不拖慢平时刷新）
S.msgLimit = {};
function renderMoreUp(d) {
  const box = $('#moreup'); if (!box) return;
  const id = d?.conversation?.id;
  setHtml(box, d?.more ? `<button class="moreup" data-more-up="${esc(id)}">${icon('up')}${_t('更早还有对话 · 往前看')}</button>` : '');
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-more-up]'); if (!b) return;
  const id = b.dataset.moreUp;
  S.msgLimit[id] = (S.msgLimit[id] ?? 60) + 200;
  b.disabled = true; b.innerHTML = `<i class="spin"></i>${_t('在读更早的…')}`;
  stick = false; lastDetail = ''; refreshDetail();
});
async function refreshDetail() {
  if (!S.sel || S.sel === 'new') { S.detail = null; lastDetail = ''; renderBody(); return; }
  try {
    const id = S.sel, from = Date.now(), d = await invoke('conversation', {id, limit: S.msgLimit[id] ?? 60});
    if (S.sel !== id) return;   // 等的这会儿已经切走了：晚到的不能画到现在这个任务上
    withChanges({projects: [], conversations: [d.conversation]}, from);
    const o = convOf(d.conversation.id);
    d.conversation.report = o?.report ?? null;
    d.conversation.run = d.conversation.status;
    d.conversation.status = shownStatus(d.conversation, S.overview?.conversations ?? []);
    // 刚发的话在对话记录里出现了：去掉对应的「发送中」（按内容认，几条被 CLI 并成一条的一起去掉）
    const pruned = prunePending(d.conversation.id, d.messages ?? [], working(d.conversation));
    const key = JSON.stringify(d);
    // 内容没变：「发送中」去掉了的话，被它挡着的「要你做的」卡片也要放回来
    if (key === lastDetail) { if (!pending[d.conversation.id]) setHtml($('#pendbox'), ''); else if (pruned) showPending(d.conversation.id); if (pruned && S.detail) setTodo(S.detail, S.detail.conversation); return; }
    lastDetail = key; S.detail = d; renderBody(); renderMoreUp(d);
    const main = d.conversation.parent ?? d.conversation.id;
    if (kidsOf(main).length) loadThreads(main);
    const pp = projectOf(d.conversation.project)?.path;
    if (pp) loadGit(pp).then(ch => { if (ch) renderBody(); });
    if (pp && S.git[pp]) pollHandoff(pp);
  } catch (e) { toast(_t('读取任务失败：') + e); }
}


// ---------- 左栏 ----------
// 展开和收起用同一套结构，只动宽度：头像、图标的位置不变，文字淡出，所以收起有动画、不跳。
// 收起后悬停显示提示；设置都在点击处旁边弹出，不占右边的标签页。

// nx-riskcontrol → NR，yolo → YO：两个字母，同前缀的项目也分得开
function initials(name) {
  const parts = name.split(/[-_\s.]+/).filter(Boolean);
  const s = parts.length > 1 ? [...parts[0]][0] + [...parts[1]][0] : [...name].slice(0, 2).join('');
  return s.toUpperCase();
}
// 按名字固定一个色相，同一个项目每次颜色都一样
const hue = name => [...name].reduce((h, c) => (h * 31 + c.codePointAt(0)) % 360, 7);

function railMin() { try { return localStorage.getItem('rail-min') === '1'; } catch { return false; } }
function toggleRail() {
  const on = !document.body.classList.contains('rail-min');
  document.body.classList.toggle('rail-min', on);
  try { localStorage.setItem('rail-min', on ? '1' : '0'); } catch {}
  hideTip(); closePop();
}

// 左栏的顺序：存下来的顺序（可以拖、可以夹分割线），没排过的新项目放最上面
S.rail = [];
invoke('get_rail').then(r => { S.rail = Array.isArray(r) ? r : []; renderRail(); }).catch(() => {});
function railItems() {
  const ps = S.overview?.projects ?? [];
  const known = new Set(S.rail.filter(x => x.p).map(x => x.p));
  // 后端按加进来的先后给，倒过来就是新的在上面
  const fresh = ps.filter(p => !known.has(p.id)).reverse().map(p => ({p: p.id}));
  const all = [...fresh, ...S.rail.filter(x => x.d || ps.some(p => p.id === x.p))];
  // 置顶的项目放最上面（新置顶的在前），其余按你排的顺序
  const pin = S.pins?.projects ?? {};
  const top = all.filter(x => x.p && pin[x.p]).sort((a, b) => pin[b.p] - pin[a.p]);
  return top.length ? [...top, ...all.filter(x => !(x.p && pin[x.p]))] : all;
}
const pinnedTask = id => !!S.pins?.tasks?.[id];
const pinnedProject = id => !!S.pins?.projects?.[id];
// 开着交叉评审的任务：评审那一行不收进「早做完的」，随时能点开看上次审的
S.revOn = new Set();
const loadRevOn = () => invoke('reviews_on').then(l => { S.revOn = new Set(l ?? []); renderItems(); }).catch(() => {});
loadRevOn(); addEventListener('focus', loadRevOn);
const keepsReview = (id, role) => ['交叉评审', _t('交叉评审')].includes(role) && (id in (S.revOff ?? {}) ? !S.revOff[id] : S.revOn.has(id));
async function loadPins() { try { S.pins = await invoke('pins'); } catch { S.pins = {tasks: {}, projects: {}}; } }
async function togglePin(kind, id) {
  const on = !(kind === 'task' ? pinnedTask(id) : pinnedProject(id));
  const k = kind === 'task' ? 'tasks' : 'projects', draw = () => { renderRail(); renderItems(); };
  S.pins = {tasks: {}, projects: {}, ...S.pins}; S.pins[k] = {...S.pins[k]};
  if (on) S.pins[k][id] = Date.now(); else delete S.pins[k][id];
  draw(); toast(on ? _t('置顶了') : _t('取消置顶了'));
  try { await invoke('set_pin', {kind, id, on}); } catch (e) { toast(String(e)); }
  await loadPins(); draw();
}
loadPins().then(() => { renderRail?.(); renderItems?.(); }).catch(() => {});
function saveRail(items) { S.rail = items; renderRail(); invoke('set_rail', {items}).catch(e => toast(String(e))); }
function renderRail() {
  const ov = S.overview; if (!ov) return;
  if ($('#rail .rdiv-input')) return;   // 正在写分割线上的字：先不重画，写完会画
  const rows = railItems().map(x => {
    if (x.d) return `<div class="rdiv" data-rail-key="d:${esc(x.d)}" data-div-menu="${esc(x.d)}">${x.label ? `<span>${esc(x.label)}</span>` : ''}<i></i></div>`;
    const p = projectOf(x.p);
    return `
    <button class="row ${S.project === p.id ? 'on' : ''}" data-rail-key="p:${esc(p.id)}" data-project="${esc(p.id)}" data-tip-min="${esc(p.name)}" data-tip-sub="${esc((p.host ? (hostOf(p.host)?.name ?? _t('远程')) + '：' : '') + p.path_display)}">
      <span class="ava" style="--h:${hue(p.name)}">${esc(initials(p.name))}${avaBadge(projectDot(p))}</span>
      <span class="name">${esc(p.name)}</span>${p.host ? `<span class="hostb">${esc(hostOf(p.host)?.name ?? _t('远程'))}</span>` : ''}${p.feishu ? _t('<span class="fs">飞书</span>') : ''}<span class="count">${busyIn(p.id) || ''}</span>
      ${pinnedProject(p.id) ? `<span class="pinmark" data-tip="${_t('置顶了')}">${icon('pin')}</span>` : ''}<span class="more" data-project-menu="${esc(p.id)}${_t(`" data-tip="更多">`)}${icon('more')}</span>
    </button>`;
  }).join('');
  $('#rail').innerHTML = `<div class="rail-inner">
    <div class="brand">
      <button class="logo-btn" data-rail-open data-tip-min="${_t(`展开侧栏`)}" data-tip-sub="⌘B"><span class="logo"><svg viewBox="0 0 64 64">${ICONS.logo}</svg></span>${icon('side-open', 'open')}</button>
      <span class="bn">YOLO ADE</span>
      <button class="icon-btn rail-close" data-rail data-tip="${_t(`收起侧栏`)}" data-tip-sub="⌘B">${icon('side-close')}</button>
    </div>
    <div class="rail-scroll"><div class="group"><span class="lbl">${_t(`项目`)}</span></div>${rows}
      <button class="row add" data-add-project data-tip-min="${_t(`添加项目`)}"><span class="ava ghost">${icon('plus')}</span><span class="name">${_t(`添加项目`)}</span></button></div>
    <section id="settings">${settingsList()}</section></div>`;
}

// 名字、底子（浅 / 深）；颜色在 app.css 的 data-skin 里。加一种要在 lib.rs 的 window_theme 里也写上（窗口标题栏跟着变）
const THEMES = [['light', _t('浅灰'), 'light'], ['mist', _t('雾灰'), 'light'], ['paper', _t('纸张'), 'light'], ['green', _t('护眼绿'), 'light'],
  ['dark', _t('深灰'), 'dark'], ['night', _t('夜蓝'), 'dark'], ['coffee', _t('咖啡'), 'dark'], ['black', _t('纯黑'), 'dark'],
  ['dracula', _t('德古拉'), 'dark'], ['nord', 'Nord', 'dark'], ['tokyo', 'Tokyo Night', 'dark'], ['gruvbox', 'Gruvbox', 'dark'], ['system', _t('跟随系统')]];

const RARE_SETS = ['mobile', 'habits', 'voice', 'theme', 'guide'];   // 不常用的，收进「更多」
function settingsList() {
  const c = S.catalog;
  const up = S.upd, rows = [
    ...(up?.next ? [['update', 'download', up.phase === 'downloading' ? _t('正在下载') : up.phase === 'installing' ? _t('正在安装') : `${_t('有新版')} ${up.next}`, up.phase === 'downloading' ? up.pct + '%' : up.phase === 'installing' ? '' : up.phase === 'failed' ? _t('没更新成') : _t('更新')]] : []),
    ['models', 'cpu', _t('模型'), S.models.length ? `${_t(`能用`)} ${S.models.filter(usable).length} ${_t(`个`)}` : _t('还没导入')],
    // 不再派角色（12-20 起一个任务一个 agent loop，专业经验放进技能）：角色入口不放了
    // 右边只写个数，可清理的写成「N 可清理」（字多了会把「技能」两个字挤没）
    ['skills', 'blocks', _t('技能'), c ? (upWait().length ? `${upWait().length} ${_t('个有新版本')}` : skillCandidates().length ? `${skillCandidates().length} ${_t('个可清理')}` : `${mergedSkills(c).length} ${_t(`个`)}`) : ''],
    // 两个数都是今天的：地方窄，「今天」只在悬停说明里写
    ['stats', 'chart', _t('用量'), !S.stats ? '' : S.stats.github?.at ? `<i hidden>${_t(`今天`)} </i>${tok(tokSum(S.stats.total.today))} · ${S.stats.github.total.today.commits} ${_t('次提交')}` : `${_t(`今天`)} ${tok(tokSum(S.stats.total.today))}`],
    // 手机联动和两台电脑同步都是「多设备」的事：并成一行，点开上面是手机、下面是另一台电脑
    ['mobile', 'devices', _t('多设备'), [S.mobile?.online ? _t('手机在线') : S.mobile?.enabled ? _t('连接中') : '', syncSum()].filter(Boolean).join(' · ')],
    ['sched', 'clock', _t('定时任务'), S.scheds?.some(s => s.task) ? `${S.scheds.filter(s => s.on && s.task).length} ${_t('个')}` : ''],
    ['habits', 'sliders', _t('我的习惯'), ''],
    ['voice', 'sound-on', _t('朗读声音'), VoiceOut.sum()],
    ['theme', {light: 'sun', dark: 'moon'}[THEMES.find(t => t[0] === S.theme)?.[2]] ?? 'system', _t('外观'), THEMES.find(t => t[0] === S.theme)?.[1] ?? ''],
    ['guide', 'help', _t('使用说明'), up?.next ? `<i class="newver">${_t('有新版')}</i>` : up?.now ? 'v' + up.now : ''],
  ];
  // 不常用的收进「更多」：记住你展开没有；正开着其中一项、或同步出错时不藏
  const rare = RARE_SETS, bad = S.sync?.peer && S.sync.status && !S.sync.status.ok;
  let more = false; try { more = localStorage.getItem('setMore') === '1'; } catch {}
  const show = more || rare.includes(S.pop?.kind);
  const main = rows.filter(r => !rare.includes(r[0])), rest = rows.filter(r => rare.includes(r[0]));
  // 收着的也画出来只是不显示：语音说「打开外观」照样找得到
  const hid = k => rare.includes(k) && !show && !(bad && k === 'mobile');
  const fold = `<button class="row set setmore" data-set-more="${show ? 0 : 1}" aria-expanded="${show}" data-tip-min="${show ? _t('收起') : _t('更多')}" data-tip-sub="${show ? '' : [_t('多设备'), _t('我的习惯'), _t('朗读声音'), _t('外观'), _t('使用说明')].join(' · ')}"><span class="ic">${icon(show ? 'chevron' : 'right')}</span><span class="name">${show ? _t('收起') : _t('更多')}</span></button>`;
  return [...main, ...rest].map(([k, ic, label, sum]) =>
    `<button class="row set ${S.pop?.kind === k ? 'on' : ''}" data-pop="${k}" ${hid(k) ? 'hidden' : ''} data-tip-min="${label}" data-tip-sub="${sum.replace(/<[^>]*>/g, '')}"><span class="ic">${icon(ic)}</span><span class="name">${label}</span><span class="sum">${sum}</span></button>`).join('') + fold;
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-set-more]'); if (!b) return;
  try { localStorage.setItem('setMore', b.dataset.setMore); } catch {}
  if (b.dataset.setMore === '0' && RARE_SETS.includes(S.pop?.kind)) closePop();
  renderSettings();
});
// ---------- ADE 自己的新版：左栏最上面多一行，点开看改了什么、点一下就更新 ----------
async function loadUpdate() {
  try { S.upd = await invoke('ade_update'); } catch { return; }
  renderSettings();
  if (S.pop?.kind === 'update' || S.pop?.kind === 'guide') renderPop();
  // 每个新版只弹一次
  let seen; try { seen = localStorage.getItem('updSeen'); } catch {}
  if (S.upd?.next && seen !== S.upd.next) { try { localStorage.setItem('updSeen', S.upd.next); } catch {} toast(`${_t('YOLO ADE 有新版')} ${S.upd.next}${_t('，点左下角的「更新」')}`); }
}
T.event.listen('ade-update', loadUpdate);
setTimeout(loadUpdate, 1500);
// 一条说明「标题：说明」拆成两行；「修复：…」归到一起（写法见 tools/notes.mjs）
function relNotes(list) {
  const fix = /^(修复：|Fixed: )/, sep = LANG === 'en' ? ': ' : '：';
  const news = list.filter(n => !fix.test(n)), fixes = list.filter(n => fix.test(n)).map(n => n.replace(fix, ''));
  const row = n => { const i = n.indexOf(sep); return i < 0 ? `<li><b>${esc(n.replace(/[。.]$/, ''))}</b></li>` : `<li><b>${esc(n.slice(0, i))}</b><span>${esc(n.slice(i + sep.length))}</span></li>`; };
  return `${news.length ? `<ul class="un">${news.map(row).join('')}</ul>` : ''}${fixes.length ? `<div class="uf"><b>${_t('问题修复')}</b>${fixes.map(n => `<p>${esc(n)}</p>`).join('')}</div>` : ''}`;
}
// 版本号旁边：有新版就是按钮，点开看改了什么、更新；没有就是「检查更新」
function updBtn() {
  const u = S.upd ?? {};
  if (!u.next) return `<button class="link" data-upd-check>${_t('检查更新')}</button>`;
  const t = u.phase === 'downloading' ? `${_t('正在下载')} ${u.pct}%` : u.phase === 'installing' ? _t('正在安装') : `${_t('有新版')} ${esc(u.next)}`;
  return `<button class="updnew" data-upd-open title="${_t('查看更新内容并更新')}">${icon('download')}${t}</button>`;
}
function updateHtml() {
  const u = S.upd ?? {};
  if (!u.next) return `<div class="pop-title">${_t('更新')}</div><div class="pop-body"><div class="empty">${_t('已经是最新的')} v${esc(u.now ?? '')}</div></div>`;
  return `<div class="pop-title">${_t('新版')} ${esc(u.next)}<span class="hint">${_t('当前版本')} ${esc(u.now)}</span></div><div class="pop-body updbox">${updBody(u)}${(u.history ?? []).map(r => `<h5>${esc(r.v)}</h5>${relNotes(relOf(r))}`).join('')}</div>`;
}
// 新版改了什么 + 更新按钮：左栏「有新版」的抽屉和「使用说明」最上面用同一份
function updBody(u) {
  const busy = u.phase === 'downloading' || u.phase === 'installing', notes = (LANG === 'en' ? u.notes?.en : u.notes?.zh) ?? [];
  const run = (S.overview?.conversations ?? []).filter(c => !c.host && working(c)).length;
  return `${relNotes(notes)}
    ${busy ? `<div class="updbar"><i style="width:${u.phase === 'installing' ? 100 : u.pct}%"></i></div><p class="hint">${u.phase === 'installing' ? _t('正在安装，即将自动重启') : `${_t('正在下载')} ${u.pct}%`}</p>`
      : `${u.phase === 'failed' ? `<p class="bad">${esc(_tb(u.error))}</p>` : ''}<p class="hint">${run ? `${_t('有')} ${run} ${_t('个任务正在运行，更新时会暂停，重启后自动继续')}` : _t('更新后会自动重启，任务不受影响')}</p>
      <div class="acts"><button class="primary" data-upd-go>${u.phase === 'failed' ? _t('再试一次') : _t('更新并重启')}</button><button class="ghost" data-url="https://github.com/zhouxichao-auroramob/yolo-ade/releases">${_t('手动下载')}</button></div>`}`;
}
// 每个版本改了什么（notes.json，发版时自动加一条）：左边版本和日期，右边内容；最近几版展开，再早的收着
const relOf = r => (LANG === 'en' && r.notes_en?.length ? r.notes_en : r.notes) ?? [];
function relHistory() {
  const u = S.upd ?? {}, cur = u.now ?? '', own = S.relNotes ?? [];
  // 隔了几版没更新：中间那几版本机的记录里没有，用官网版本说明里带的补上
  const skipped = (u.history ?? []).filter(r => !own.some(x => x.v === r.v)), list = [...skipped, ...own], open = skipped.length + 3;
  const day = d => { const [, m, dd] = d.split('-'); return LANG === 'en' ? `${m}/${dd}` : `${+m} 月 ${+dd} 日`; };
  const one = (r, body) => `<section class="rel${r.v === u.next ? ' next' : ''}"><header><b>${esc(r.v)}</b><span>${r.date ? day(r.date) : ''}</span>${r.v === u.next ? `<em>${_t('新版')}</em>` : r.v === cur ? `<em>${_t('当前版本')}</em>` : ''}</header><div class="updbox">${body}</div></section>`;
  const notes = r => relNotes(relOf(r));
  const old = list.filter(r => r.v !== u.next);
  return `${u.next ? one({v: u.next}, updBody(u)) : ''}${old.slice(0, open).map(r => one(r, notes(r))).join('')}${old.length > open ? `<details class="relold" ${S.relOld ? 'open' : ''}><summary>${_t('历史版本')}</summary>${old.slice(open).map(r => one(r, notes(r))).join('')}</details>` : ''}`;
}
document.addEventListener('click', async e => {
  if (e.target.closest?.('[data-upd-go]')) { e.stopPropagation(); return invoke('ade_update_install').catch(err => toast(String(err), true)); }
  const w = e.target.closest?.('.updbox [data-url]'); if (w) { e.stopPropagation(); return invoke('open_link', {url: w.dataset.url}).catch(() => {}); }
  const gt = e.target.closest?.('[data-gd-tab]'); if (gt) { e.stopPropagation(); S.guideTab = gt.dataset.gdTab; renderPop(); const b = document.querySelector('.pop-body.guide'); if (b) b.scrollTop = 0; return; }
  if (e.target.closest?.('[data-upd-open]')) { e.stopPropagation(); S.pop = {...S.pop, kind: 'update'}; return renderPop(); }
  const k = e.target.closest?.('[data-upd-check]'); if (!k) return;
  e.stopPropagation(); k.disabled = true;
  try { const u = await invoke('ade_update_check'); S.upd = u; renderSettings(); if (u.next) { S.pop = {...S.pop, kind: 'update'}; renderPop(); } else toast(_t('已经是最新的')); }
  catch (err) { toast(String(err), true); } finally { k.disabled = false; }
}, true);
// 展开过的「历史版本」重画后还开着
document.addEventListener('toggle', e => { if (e.target.matches?.('.relold')) S.relOld = e.target.open; }, true);
const renderSettings = () => { const el = $('#settings'); if (el) keepUi(el, () => { el.innerHTML = settingsList(); }); };
function syncSum() {
  const sy = S.sync; if (!sy?.peer) return '';
  const st = sy.status; return !st ? _t('还没同步') : st.ok ? _t('已同步') : _t('同步失败');
}
async function loadSync() { try { S.sync = await invoke('sync_status'); } catch { S.sync = null; } renderSettings(); if (S.pop?.kind === 'twomac' || S.pop?.kind === 'mobile') renderPop(); }
T.event.listen('sync-status', () => loadSync());
// 手机上调了项目顺序：左栏跟着换
T.event.listen('rail-changed', async () => { try { S.rail = await invoke('get_rail'); renderRail(); } catch {} });
T.event.listen('tasks-changed', () => loadPins().then(() => { renderRail(); renderItems(); }));
setTimeout(loadSync, 3000);
// 这个任务正在另一台上跑
const runsElsewhere = id => S.sync?.peer && S.sync.status?.remote_live?.includes(id) ? hostOf(S.sync.peer) : null;

// ---------- 悬停提示：0.3 秒出现；收起的左栏里显示项目名和目录 ----------
let tipTimer = null;
function tipTarget(el) {
  const min = document.body.classList.contains('rail-min');
  return el?.closest?.(min ? '[data-tip],[data-tip-min]' : '[data-tip]');
}
function showTip(el) {
  // 收成图标的按钮：先说它是什么、现在选的什么
  const now = el.matches('.composer .bar .mpill') ? [...el.querySelectorAll('.pre,.val,.lbl')].filter(x => !x.offsetWidth).map(x => x.textContent).join('') : '';
  const text = (now ? now + ' · ' : '') + (el.dataset.tip ?? el.dataset.tipMin), sub = el.dataset.tipSub;
  const tip = $('#tip');
  tip.innerHTML = esc(text) + (sub ? `<span>${esc(sub)}</span>` : '');
  tip.hidden = false;
  const r = el.getBoundingClientRect(), w = tip.offsetWidth, h = tip.offsetHeight;
  const inRail = el.closest('#rail') && !el.dataset.tip;
  let left = inRail ? $('#rail').getBoundingClientRect().right + 8 : el.matches('.qm') ? r.left - 10 : r.left + r.width / 2 - w / 2;
  let top = inRail ? r.top + r.height / 2 - h / 2 : r.bottom + 6;
  if (top + h > innerHeight - 6) top = r.top - h - 6;
  tip.style.left = Math.max(6, Math.min(left, innerWidth - w - 6)) + 'px';
  tip.style.top = Math.max(6, top) + 'px';
  tip.classList.toggle('side', !!inRail);
}
function hideTip() { clearTimeout(tipTimer); $('#tip').hidden = true; }
document.addEventListener('mouseover', e => {
  const el = tipTarget(e.target);
  if (!el) return;
  if (el.contains(e.relatedTarget)) return;
  clearTimeout(tipTimer);
  tipTimer = setTimeout(() => el.isConnected && el.matches(':hover') && showTip(el), 300);
});
document.addEventListener('mouseout', e => { const el = tipTarget(e.target); if (el && !el.contains(e.relatedTarget)) hideTip(); });
document.addEventListener('mousedown', hideTip, true);
// 标题旁边的「?」：悬停、键盘走到、点一下都出说明
const qm = t => t ? `<span class="qm" tabindex="0" role="button" aria-label="${esc(t)}" data-tip="${esc(t)}">${icon('help')}</span>` : '';
document.addEventListener('focusin', e => { const q = e.target.closest?.('.qm'); if (q) showTip(q); });
document.addEventListener('focusout', e => { if (e.target.closest?.('.qm')) hideTip(); });
document.addEventListener('click', e => { const q = e.target.closest?.('.qm'); if (q) { e.preventDefault(); showTip(q); } });

// ---------- 弹出面板：贴着点击的位置出现 ----------
let mobileBusy = false;
let mobileMail = null;

function mobileFeedback(message, error = false) {
  const note = $('#mobile-feedback');
  if (!note) return toast(message, error);
  note.textContent = message;
  note.hidden = !message;
  note.classList.toggle('warn', error);
  placePop();
}

function updateMailButton() {
  const button = $('#pop [data-mobile="mail"]');
  if (!button || mobileBusy) return;
  const email = $('#mobile-email').value.trim().toLowerCase();
  const seconds = mobileMail?.email === email ? Math.ceil((mobileMail.until - Date.now()) / 1000) : 0;
  button.disabled = !email || seconds > 0;
  button.textContent = seconds > 0 ? `${seconds} 秒后重发` : '获取验证码';
}

document.addEventListener('input', e => {
  if (e.target.id === 'mobile-email') {
    mobileFeedback('');
    updateMailButton();
  }
});
setInterval(() => { if (S.pop?.kind === 'mobile' && mobileMail) updateMailButton(); }, 1000);

async function mobileAccess(action) {
  if (mobileBusy) return;
  if (['registerForm','loginForm','codeForm'].includes(action)) {
    S.mobileMode = action.slice(0,-4);
    S.mobileEmail = $('#mobile-email')?.value || '';
    return renderPop();
  }
  const input = name => $('#mobile-' + name)?.value || '';
  const email = input('email').trim().toLowerCase();
  const code = input('code').trim();
  if (['mail','login','register','code'].includes(action) && !/^[a-z0-9_+.\-]+@[a-z0-9.\-]+\.[a-z]{2,63}$/.test(email)) {
    $('#mobile-email')?.focus();
    return mobileFeedback(/^\d+$/.test(email) ? '请填写完整的 QQ 邮箱地址，在号码后加上 @qq.com。' : '请输入完整的邮箱地址，例如 name@example.com。', true);
  }
  if (action === 'code' && !/^\d{6}$/.test(code)) return mobileFeedback('请输入 6 位邮箱验证码。', true);
  const button = $('#pop [data-mobile="' + action + '"]');
  if (button?.disabled) return;
  mobileBusy = true;
  if (button) button.disabled = true;
  if (action === 'mail') {
    button.textContent = '正在发送…';
    mobileFeedback('正在发送验证码，请稍等。');
    $('#mobile-email').readOnly = true;
  }
  try {
    const info = action === 'status' ? await invoke('mobile_access', {action})
      : await invoke('mobile_login', {action, email, password:input('password'), code});
    if (action === 'mail') {
      mobileMail = {email, until:Date.now()+60000};
      $('#mobile-code')?.focus();
      return mobileFeedback('验证码已发送，请在 5 分钟内输入。');
    }
    if (action === 'qr') {
      if (S.pop?.kind !== 'mobile') return;
      S.mobileQr = {...info, until:Date.now()+90000};
    } else {
      if (action === 'status') S.mobileErr = null;
      if (action === 'status' && JSON.stringify(info) === JSON.stringify(S.mobile)) return;
      S.mobile = info;
      if (!info.enabled) S.mobileQr = null;
      if (action !== 'status') { S.mobileMode = 'code'; S.mobileEmail = ''; mobileMail = null; }
      renderSettings();
    }
    if (S.pop?.kind === 'mobile') renderPop();
  } catch (e) {
    const message = String(e);
    // 后台每几秒查一次状态：查不到就写在面板里（红字 + 重试），不一直弹提示
    if (action === 'status') { S.mobileErr = message; if (S.pop?.kind === 'mobile') renderPop(); return; }
    const retry = message.match(/请在 (\d+) 秒后重新获取/);
    if (action === 'mail' && retry) mobileMail = {email, until: Date.now() + Number(retry[1]) * 1000};
    mobileFeedback(message === '邮箱或密码不正确' ? '邮箱或密码错误，请重试或用验证码登录。' : message, true);
  } finally {
    mobileBusy = false;
    if (button) button.disabled = false;
    if ($('#mobile-email')) $('#mobile-email').readOnly = false;
    updateMailButton();
  }
}

function mobilePanel() {
  const m = S.mobile;
  if (!m) return S.mobileErr ? `<div class="pop-title">${_t('多设备')}</div><div class="pop-note bad">${_t('暂时读不到手机联动的状态：')}${esc(S.mobileErr)}</div><button class="ghost" data-mobile="status">${_t('重试')}</button>` : `<div class="pop-note">${_t('正在读取登录状态…')}</div>`;
  if (!m.enabled) {
    const mode = S.mobileMode || 'code';
    const signup = mode === 'register', code = mode === 'code';
    return `<div class="pop-title">${signup ? '注册 ADE 账号' : '登录 ADE'}</div>
      <div class="pop-note">登录后，你可以在手机上查看这台电脑的会话、回复消息和新建任务。</div>
      <input id="mobile-email" placeholder="邮箱" aria-label="邮箱" autocomplete="username" value="${esc(S.mobileEmail)}">
      ${code ? '<div class="mobile-row"><input id="mobile-code" placeholder="6 位邮箱验证码" aria-label="6 位邮箱验证码" inputmode="numeric" maxlength="6" autocomplete="one-time-code"><button data-mobile="mail">获取验证码</button></div><div class="pop-note">首次用验证码登录时，会自动创建 ADE 账号。</div>'
        : `<input id="mobile-password" type="password" aria-label="密码" autocomplete="${signup ? 'new-password' : 'current-password'}" placeholder="${signup ? '设置密码，至少 12 位' : '密码'}">`}
      <div id="mobile-feedback" role="status" aria-live="polite" hidden></div>
      <button class="primary" data-mobile="${mode}">${signup ? '注册并登录' : '登录并开启手机联动'}</button>
      <div class="mobile-row">
        ${code ? '<button data-mobile="loginForm">密码登录</button>' : '<button data-mobile="codeForm">验证码登录</button>'}
        ${signup ? '<button data-mobile="loginForm">密码登录</button>' : '<button data-mobile="registerForm">注册账号</button>'}
      </div>`;
  }
  const qr = S.mobileQr;
  let svg = '';
  if (qr && qr.until > Date.now()) {
    const dots = qr.pixels.map((v,i) => v ? 'M'+(i%qr.width+4)+' '+(Math.floor(i/qr.width)+4)+'h1v1h-1z' : '').join('');
    svg = `<svg class="login-qr" viewBox="0 0 ${qr.width+8} ${qr.width+8}" shape-rendering="crispEdges"><path d="${dots}" fill="black"/></svg><div class="pop-note">在手机上点击「扫码登录」。二维码 90 秒内有效，仅限本人使用，请勿转发。</div>`;
  }
  return `<div class="pop-title">多设备 · ${m.online ? '已连接' : '正在连接'}</div>
    <b>${esc(m.email)}</b><div class="pop-note">在手机上扫码或用同一邮箱登录。退出登录后，手机将无法访问这台电脑上的会话。</div>
    ${m.safety ? `<div class="safety"><span>${_t('安全码')}</span><code>${esc(m.safety)}</code></div><div class="pop-note">${_t('手机和这台电脑之间端到端加密，中转服务器看不到内容。手机「设置」里这台电脑的安全码应该跟这里一样；扫码登录的会自动核对。')}</div>` : ''}
    ${svg}<button class="primary" data-mobile="qr">${svg ? '刷新登录二维码' : '生成登录二维码'}</button>
    <button class="nav" data-mobile="logout">退出登录</button>`;
}

function twomacHtml() {
    const sy = S.sync ?? {}, st = sy.status, peer = sy.peer ? hostOf(sy.peer) : null;
    const line = !peer ? _t('没开。选一台：项目、任务、对话记录两边自动同步，各用各的 AI 登录。')
      : st?.running ? _t('正在同步…')
      : st ? (st.ok ? `${_t('上次同步')} ${when(st.at)}${_t('：拿回')} ${st.pulled + st.files_down} ${_t('条，推过去')} ${st.pushed + st.files_up} ${_t('条')}` : `<span class="cu-bad">${_t('同步失败：')}${esc(st.err || '')}</span>`)
      : _t('还没同步过');
    const conf = st?.waiting?.length ? `<div class="pop-note"><span>${st.waiting.length} ${_t('个任务两边都有新内容，等它停下来就合：')}</span>${st.waiting.map(id => esc(convOf(id)?.title ?? id.slice(0, 8))).join('、')}</div>` : '';
    return `<div class="pop-title">${_t('两台电脑')}</div>
      <div class="pop-body">${S.hosts.map(h => `<label class="sy-row"><input type="checkbox" data-sync-peer="${esc(h.id)}" ${sy.peer === h.id ? 'checked' : ''}><b>${esc(h.name)}</b><span class="sub">${esc(h.target)}</span></label>`).join('')}
        <div class="sy-st">${line}${peer ? `<button class="ghost sm" data-sync-now ${st?.running ? 'disabled' : ''}>${_t('立即同步')}</button>` : ''}</div>
        ${peer ? `<div class="sub">${_t('主：')}${sy.primary === 'remote' ? esc(peer.name) : _t('这台')}${_t('（两边都改了同一处时听主的）')}</div>` : ''}</div>${conf}
      <div class="pop-note">${_t('每 2 分钟、或任务有改动时同步一次。在哪台聊都算数：一边多就补到另一边，两边都聊了就接成一份；正在干活的等它停下来再合。')}</div>`;
}

// 允许连这台电脑的手机。没见过的手机来连：列在最上面，核对安全码后点允许
function phonesHtml(p) {
  if (!p?.list?.length) return '';
  const l = [...p.list].sort((a, b) => (b.state === 'ask') - (a.state === 'ask') || b.at - a.at);
  return `<div class="md-phones">${l.map(x => `<div class="md-phone ${x.state}"><div><b>${esc(x.name)}</b>${x.state === 'ask' ? `<span class="md-ask">${p.locked ? _t('想连这台电脑') : _t('在用，还没确认是你的')}</span><code class="md-code">${esc(x.code)}</code><small>${_t('跟这部手机「设置」里的安全码一样，再点允许')}</small>` : `<small>${_t('可以连 · ')}${when(x.at)}</small>`}</div>
    ${x.state === 'ask' ? `<button class="ibtn ok" data-phone-ok="${esc(x.fp)}" data-tip="${_t('允许这部手机')}" data-tip-sub="${_t('以后只有允许过的手机连得上，另一台电脑也认')}">${icon('check')}</button>` : ''}<button class="ibtn" data-phone-no="${esc(x.fp)}" data-tip="${x.state === 'ask' ? _t('不是我的，不让连') : _t('移除这部手机')}" data-tip-sub="${_t('马上断开，要再连得重新扫码')}">${icon('x')}</button></div>`).join('')}</div>`;
}
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-phone-ok],[data-phone-no]'); if (!b) return;
  e.stopPropagation(); b.disabled = true;
  try { await invoke('phone_decide', {fp: b.dataset.phoneOk ?? b.dataset.phoneNo, ok: b.dataset.phoneOk != null}); toast(b.dataset.phoneOk != null ? _t('允许了，以后只有允许过的手机连得上') : _t('这部手机连不上了')); } catch (err) { toast(String(err)); }
  mobileAccess('status');
}, true);
T.event.listen('phones', async () => {
  await mobileAccess('status');
  if (S.mobile?.phones?.list?.some(x => x.state === 'ask')) toast(_t('有一部手机在连这台电脑，到「多设备」里确认是不是你的'));
});

// ---------- 多设备：一个大抽屉，左边手机、右边另一台电脑，两张卡片 ----------
function multiHtml() {
  const m = S.mobile;
  // 手机卡片
  let phone;
  if (!m) phone = S.mobileErr ? `<div class="pop-note bad">${_t('暂时读不到手机联动的状态：')}${esc(S.mobileErr)}</div><button class="ghost" data-mobile="status">${_t('重试')}</button>` : `<div class="md-empty">${_t('正在读取登录状态…')}</div>`;
  else if (!m.enabled) phone = mobilePanel();
  else {
    const qr = S.mobileQr;
    let svg = '';
    if (qr && qr.until > Date.now()) {
      const dots = qr.pixels.map((v, i) => v ? 'M' + (i % qr.width + 4) + ' ' + (Math.floor(i / qr.width) + 4) + 'h1v1h-1z' : '').join('');
      svg = `<div class="md-qr"><svg class="login-qr" viewBox="0 0 ${qr.width + 8} ${qr.width + 8}" shape-rendering="crispEdges"><path d="${dots}" fill="black"/></svg><span>${_t('在手机上点「扫码登录」，90 秒内有效，只给自己用')}</span></div>`;
    }
    phone = `<div class="md-kv"><span>${_t('账号')}</span><b>${esc(m.email)}</b></div>
      ${m.safety && !m.phones?.list?.length ? `<div class="md-kv"><span>${_t('安全码')}</span><code class="md-code">${esc(m.safety)}</code></div>` : ''}
      ${phonesHtml(m.phones)}
      ${svg}
      <div class="md-acts"><button class="primary" data-mobile="qr">${svg ? _t('刷新登录二维码') : _t('生成登录二维码')}</button><button class="ghost" data-mobile="logout">${_t('退出登录')}</button></div>`;
  }
  const pst = !m ? '' : !m.enabled ? `<span class="md-st">${_t('没登录')}</span>` : m.online ? `<span class="md-st ok">${_t('已连接')}</span>` : `<span class="md-st wait">${_t('连接中')}</span>`;
  // 另一台电脑卡片
  const sy = S.sync ?? {}, st = sy.status, peer = sy.peer ? hostOf(sy.peer) : null;
  // 那台电脑上的 AI：哪家能用、哪家不能用和为什么（检测结果来自「模型」里对那台电脑的检测）
  const aiOf = h => {
    const ms = (S.models ?? []).filter(m => m.host === h.id && m.kind !== 'none');
    if (!ms.length) return `<div class="md-ai"><span class="md-none">${_t('还没查过那台电脑上的 AI')}</span><button class="link" data-import="${esc(h.id)}">${_t('检测')}</button></div>`;
    return `<div class="md-ai">${ms.map(m => `<span class="md-chip ${m.works ? 'ok' : m.works === false ? 'bad' : ''}" data-tip="${esc(m.works ? _t('能用') : m.fail || _t('还没试'))}">${m.works ? '✓' : m.works === false ? '✕' : '·'} ${esc(m.name.replace(/（.*?）/, ''))}</span>`).join('')}
      <button class="link" data-import="${esc(h.id)}" ${S.importing !== false ? 'disabled' : ''}>${S.importing === h.id ? _t('检测中…') : _t('重新检测')}</button></div>
      ${ms.filter(m => m.works === false && m.fail).map(m => `<div class="md-why"><b>${esc(m.name.replace(/（.*?）/, ''))}</b>${esc(m.fail)}</div>`).join('')}`;
  };
  const pc = !S.hosts.length ? '' : `<section class="md-card">
      <div class="md-h">${icon('monitor')}<b>${_t('另一台电脑')}</b>${peer ? (st?.running ? `<span class="md-st wait">${_t('正在同步')}</span>` : st && !st.ok ? `<span class="md-st bad">${_t('同步失败')}</span>` : `<span class="md-st ok">${_t('自动同步')}</span>`) : `<span class="md-st">${_t('没开')}</span>`}</div>
      ${S.hosts.map(h => `<div class="md-pc ${sy.peer === h.id ? 'on' : ''}">
        <label class="md-peer"><input type="checkbox" data-sync-peer="${esc(h.id)}" ${sy.peer === h.id ? 'checked' : ''}><span class="md-pn"><b>${esc(h.name)}</b><small>${esc(h.target)}</small></span><span class="md-tg">${sy.peer === h.id ? _t('两边同步') : _t('勾上开始同步')}</span></label>
        ${aiOf(h)}</div>`).join('')}
      ${peer ? `${st && !st.ok ? `<div class="pop-note bad">${_t('同步失败：')}${esc(st.err || '')}</div>` : ''}
        <div class="md-line"><span>${_t('上次同步')} <b>${st ? when(st.at) : '—'}</b></span><span>${_t('拿回')} <b>${st ? st.pulled + st.files_down : 0}</b></span><span>${_t('推过去')} <b>${st ? st.pushed + st.files_up : 0}</b></span>
          <button class="ghost sm" data-sync-now ${st?.running ? 'disabled' : ''}>${st?.running ? _t('正在同步…') : _t('立即同步')}</button></div>
        <div class="md-kv"><span>${_t('以谁为准')}</span><b>${sy.primary === 'remote' ? esc(peer.name) : _t('这台')}</b><small>${_t('两边改了同一个设置时用它的')}</small></div>
        ${st?.waiting?.length ? `<div class="md-conf"><p>${_t('下面这些任务两边都有新内容，等它停下来就自动合：')}</p>${st.waiting.map(id => `<button class="md-ct" data-open="${esc(id)}">${esc(niceTitle(convOf(id)?.title ?? id.slice(0, 8)))}</button>`).join('')}</div>` : ''}`
      : `<div class="md-empty">${_t('勾上一台：项目、任务、对话记录两边自动同步，各用各的 AI 登录')}</div>`}
    </section>`;
  return `<div class="pop-title">${_t('多设备')}</div>
    <div class="pop-body md-grid${pc ? '' : ' one'}">
      <section class="md-card"><div class="md-h">${icon('phone')}<b>${_t('手机')}</b>${pst}</div>${phone}</section>${pc}
    </div>
    <div class="md-notes"><p>${_t('手机和电脑之间端到端加密，中转服务器看不到内容；手机「设置」里的安全码跟这里一样才是你的电脑。')}</p>${pc ? `<p>${_t('每 2 分钟、或任务有改动时同步一次。在哪台聊都算数：一边多就补到另一边，两边都聊了就接成一份；正在干活的等它停下来再合。')}</p>` : ''}</div>`;
}

// ---------- 我的习惯：一页 HTML（ADE 总结的），右上角「重新总结」；猜下一句用的短文字收在下面 ----------
S.habitsPage = undefined; S.habitsBusy = false; S.habitsEdit = false;
async function loadHabitsPage() {
  try { const p = await invoke('habits_page'); S.habitsPage = p ? {path: p, mt: await invoke('file_mtime', {path: p}).catch(() => Date.now())} : null; }
  catch { S.habitsPage = null; }
  if (S.pop?.kind === 'habits') renderPop();
}
T.event.listen('habits-updated', ({payload: ok}) => {
  S.habitsBusy = false;
  if (!ok) toast(_t('这次没总结出来（说过的话太少，或者模型没回）'), true);
  loadHabitsPage();
});
function habitsHtml() {
  if (S.habitsPage === undefined) { S.habitsPage = null; loadHabitsPage(); }
  if (S.habits == null) { S.habits = ''; invoke('habits_get').then(t => { S.habits = t; if (S.pop?.kind === 'habits') renderPop(); }).catch(() => {}); }
  const pg = S.habitsPage, manual = S.habits.startsWith('手动'), body = S.habits.replace(/^手动\n?/, '');
  const btn = `<button class="ghost" data-habits-refresh ${S.habitsBusy ? 'disabled' : ''}>${icon('reset')}${S.habitsBusy ? _t('正在总结…要几分钟') : _t('重新总结')}</button>`;
  const page = pg ? `<iframe class="htmlframe habframe" sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox" src="${esc(`adefile://localhost${encodeURI(pg.path)}?t=${pg.mt}`)}"></iframe>`
    : `<div class="htmlwait">${icon('sliders')}<b>${_t('还没有总结')}</b><span>${_t('ADE 每天从你最近 7 天说过的话里总结一次；也可以现在点「重新总结」')}</span>${btn}</div>`;
  const edit = S.habitsEdit ? `<div class="hab-edit"><div class="pop-note">${manual ? _t('你改过，以你写的为准；清空保存就交回给 ADE 自动总结。') : _t('猜你下一句时会带上这几行，可以直接改。')}</div>
      <textarea id="habitstext" rows="6" placeholder="${_t('还没总结出来')}">${esc(body)}</textarea>
      <div class="foot"><span style="flex:1"></span><button class="primary" data-habits-save>${_t('保存')}</button></div></div>` : '';
  return `<div class="pop-title">${_t('我的习惯')}<span class="hab-acts"><button class="link" data-habits-edit>${S.habitsEdit ? _t('收起') : _t('自己写')}</button>${pg ? btn : ''}</span></div>
    ${edit}<div class="pop-body hab-body">${page}</div>`;
}

// ---------- 定时任务页（时间怎么写、下次几点在 sched.js） ----------
S.scheds = null; S.schedCancel = new Set(); S.schedRest = false; S.schedOf = null; S.schedOpen = new Set();
const schedsOf = id => (S.scheds ?? []).filter(s => s.task === id);
const inClaude = s => s.kind === 'claude' || s.kind === 'wake';
async function loadScheds() {
  try { const r = await invoke('schedules_list'); S.scheds = r.list; S.schedScan = r.scanning; } catch { return; }
  for (const id of S.schedCancel) if (!S.scheds.some(s => s.id === id)) S.schedCancel.delete(id);
  renderSettings();
  if (S.pop?.kind === 'sched') renderPop();
  if (S.sel && $('#schedpick')) setHtml($('#schedpick'), schedPill(S.sel));
}
T.event.listen('schedules-changed', loadScheds);
setTimeout(loadScheds, 6000);
setInterval(() => { if (!document.hidden) loadScheds(); }, 120_000);
// 任务底栏：这个任务建过定时才有，点了看它的
function schedPill(id) {
  const l = schedsOf(id); if (!l.length) return '';
  const next = Math.min(...l.map(s => schedNext(s)).filter(Boolean));
  return `<button class="mpill kid on" data-pop="sched" data-tip="${_t('这个任务建的定时，点开能停、能删')}">${icon('clock')}<span class="pre">${_t('定时：')}</span><span class="val">${l.length > 1 ? `${l.length} ${_t('个')}` : ''}${Number.isFinite(next) ? `${l.length > 1 ? ' · ' : ''}${nextText(next)}` : l.length > 1 ? '' : l[0].on ? schedText(l[0]) : _t('停着')}</span></button>`;
}
// 列表里的名字：去掉「com.xxx.」和开头的【说明】，点开能看全
const schedName = s => s.what.replace(/^(com|org|io|net|cn|dev|me)\.[\w-]+\.(?=\S)/, '').replace(/^【[^】]*】\s*(?=\S)/, '');
function schedRow(s) {
  const next = schedNext(s), busy = S.schedCancel.has(s.id), open = S.schedOpen.has(s.id), t = next && nextText(next).match(/^(.*) (\S+)$/);
  const bad = s.on && s.last_exit ? `<span class="sc-bad">${_t('上次没跑成（退出码 {0}）', s.last_exit)}</span>` : '';
  const act = inClaude(s) ? `<button class="icon-btn ibtn ${busy ? 'busy' : ''}" data-sched-cancel="${esc(s.id)}" ${busy ? 'disabled' : ''} data-tip="${busy ? _t('正在取消…') : _t('取消这个定时')}">${icon('trash')}</button>`
    : `${s.kind === 'file' ? '' : `<button class="sc-sw ${s.on ? 'on' : ''}" role="switch" aria-checked="${s.on}" aria-label="${_t('开关')}" data-sched-set="${esc(s.id)}" data-tip="${s.on ? _t('点了先停着，随时能再开') : _t('点了接着按时跑')}"><i></i></button>`}<button class="icon-btn" data-sched-del="${esc(s.id)}" data-tip="${_t('删掉')}">${icon('trash')}</button>`;
  return `<div class="sc-row ${s.on ? '' : 'off'} ${open ? 'open' : ''}"><button class="sc-hit" data-sched-open="${esc(s.id)}" aria-expanded="${open}">
    <span class="sc-at">${t ? `<b>${t[2]}</b><small>${t[1]}</small>` : `<b>${s.on ? '—' : _t('停着')}</b>`}</span>
    <span class="sc-main"><b>${esc(schedName(s))}</b><span class="sc-meta"><span>${esc(schedText(s))}</span>${bad}</span></span></button><div class="sc-act">${act}</div>${open ? `<pre class="sc-detail">${esc(s.detail || s.what)}</pre>` : ''}</div>`;
}
function schedHtml() {
  const l = S.scheds, of = S.schedOf, head = `<div class="pop-title">${of ? _t('这个任务的定时') : _t('定时任务')}</div>`;
  if (!l) return `${head}<div class="pop-body"><div class="empty"><i class="spin"></i>${_t('正在找…')}</div></div>`;
  const at = s => schedNext(s) ?? Infinity, sort = a => a.sort((x, y) => at(x) - at(y));
  const box = a => `<div class="sc-box">${a.map(schedRow).join('')}</div>`;
  // 从任务底栏点开：只有它自己的，要看别的再点一下
  if (of) {
    const here = sort(schedsOf(of)), n = l.filter(s => s.task && s.task !== of).length;
    return `${head}<div class="pop-body sc-body">${here.length ? box(here) : `<div class="empty">${_t('这个任务没有定时了')}</div>`}</div>${n ? `<button class="sc-all" data-sched-all>${_t('看所有任务的定时')}${icon('right')}</button>` : ''}`;
  }
  const groups = new Map(), rest = sort(l.filter(s => !s.task));
  for (const s of sort(l.filter(s => s.task))) groups.has(s.task) ? groups.get(s.task).push(s) : groups.set(s.task, [s]);
  const title = (id, s) => { const c = convOf(id); return c ? `<button class="sc-h link" data-sched-task="${esc(id)}" data-tip="${_t('打开这个任务')}">${esc(niceTitle(c.title))}</button>` : `<div class="sc-h" data-tip="${_t('直接在终端里开的对话，不是 ADE 的任务')}">${s.from ? esc(s.from) : _t('终端里的对话')}</div>`; };
  const none = !groups.size ? `<div class="empty">${S.schedScan ? _t('正在从对话里找…') : _t('任务里还没建过定时。跟任务说「每天 10 点跑一次…」，建好了会出现在这里。')}</div>` : '';
  const more = rest.length ? `<button class="gtitle fold ${S.schedRest ? 'open' : ''}" data-sched-rest>${icon(S.schedRest ? 'down' : 'right')}${_t('这台电脑上别的定时')}<span>${rest.length}</span></button>${S.schedRest ? box(rest) : ''}` : '';
  return `${head}<div class="pop-body sc-body">${none}${[...groups].map(([id, a]) => title(id, a[0]) + box(a)).join('')}${more}</div>`;
}
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-sched-rest],[data-sched-all],[data-sched-open],[data-sched-task],[data-sched-set],[data-sched-del],[data-sched-cancel]'); if (!b) return;
  const d = b.dataset, find = id => S.scheds?.find(s => s.id === id);
  if ('schedRest' in d) { S.schedRest = !S.schedRest; return renderPop(); }
  if ('schedAll' in d) { S.schedOf = null; $('#pop').classList.add('drawer'); return renderPop(); }
  if (d.schedOpen) { S.schedOpen.has(d.schedOpen) ? S.schedOpen.delete(d.schedOpen) : S.schedOpen.add(d.schedOpen); return renderPop(); }
  if (d.schedTask) { closePop(); return open(d.schedTask); }
  const s = find(d.schedSet ?? d.schedDel ?? d.schedCancel); if (!s) return;
  try {
    if (d.schedSet) {
      const on = !s.on; s.on = on; renderPop();   // 先变，没成再变回来
      try { await invoke('schedule_set', {id: s.id, on}); } catch (err) { s.on = !on; renderPop(); throw err; }
      toast(on ? _t('接着按时跑了') : _t('停了，随时能再开'));
    } else if (d.schedDel) {
      b.disabled = true;
      const token = await invoke('schedule_delete', {id: s.id, on: s.on}).catch(err => { b.disabled = false; throw err; });
      toastAct(_t('删掉了'), _t('撤销'), async () => { try { await invoke('schedule_undo', {token}); toast(_t('恢复了')); } catch (err) { toast(String(err), true); } loadScheds(); });
    } else {
      // 会话里的定时在 Claude 进程里，只有它自己取消得了
      const text = s.kind === 'wake' ? '（用户在 ADE 里点了取消）取消你定的自动醒来：调用 ScheduleWakeup，参数 stop: true。只做这一件事，不用多说。' : `（用户在 ADE 里点了取消）用 CronDelete 取消定时 ${s.id.split(':')[2].replaceAll('+', '、')}（已经没有的跳过）。只做这一件事，不用多说。`;
      await invoke('send_to_task', {id: s.task, text});
      S.schedCancel.add(s.id); renderPop(); toast(_t('已经让它取消了'));
      setTimeout(loadScheds, 32_000); return;
    }
  } catch (err) { toast(String(err), true); }
  loadScheds();
});

function popHtml(kind) {
  if (kind === 'sched') return schedHtml();
  const c = S.catalog;
  if (kind === 'mobile') return multiHtml();
  if (kind === 'usage') return usagePop();
  if (kind === 'stats') return statsHtml();
  // 使用说明：设计思路和使用建议（app/ui/guide.html），放进抽屉，颜色跟着主题
  if (kind === 'twomac') return twomacHtml();
  if (kind === 'habits') return habitsHtml();
  if (kind === 'voice') return VoiceOut.html();
  if (kind === 'update') return updateHtml();

  if (kind === 'guide') {
    const how = S.guideTab === 'how';
    if (S.guideHtml == null) { S.guideHtml = ''; fetch('guide.html').then(r => r.text()).then(t => { S.guideHtml = t; if (S.pop?.kind === 'guide') renderPop(); }).catch(() => { S.guideHtml = null; }); }
    if (S.relNotes == null) { S.relNotes = []; fetch('notes.json').then(r => r.json()).then(t => { S.relNotes = t; if (S.pop?.kind === 'guide') renderPop(); }).catch(() => { S.relNotes = null; }); }
    const tabs = `<div class="seg2 gd-tabs">${[['new', _t('更新内容')], ['how', _t('怎么用')]].map(([k, l]) => `<button class="${(k === 'how') === how ? 'on' : ''}" data-gd-tab="${k}">${l}</button>`).join('')}</div>`;
    return `<div class="pop-title">${_t('使用说明')}<span class="hint">v${esc(S.upd?.now ?? '')}</span>${S.upd?.next && !how ? '' : updBtn()}</div><div class="pop-body guide">${tabs}${how ? `<button class="gd-rc" data-rc-setup="">${icon('users')}<span><b>${esc(rcDefault())}</b><small>${_t('别人发给机器人的消息，由你的任务查完替你回。点开看怎么申请机器人、配权限、开接待')}</small></span></button>${S.guideHtml || `<div class="empty">${_t('正在打开…')}</div>`}` : relHistory()}</div>`;
  }
  if (kind === 'review') return reviewHtml();
  if (kind === 'handoff') {
    const c = S.detail?.conversation;
    return `<div class="pop-title">${_t(`交给别的机器接着做`)}</div>
      <div class="pop-note">${_t(`交出去之前，Claude 会先写一份交接说明（做到哪了、下一步做什么），跟代码一起推到任务分支上。那台机器拉下来接着做，每做完一轮自动提交一次。你随时可以收回来。`)}</div>
      <div class="pop-body">${S.hosts.map(h => {
        const fit = handoffFit(c, h.id);
        const line = fit.ok ? `${_t('那边用')} ${esc(fit.label)} ${_t('接着做')}` : `<span class="cu-bad">${esc(fit.why)}</span>${_t('，点了换一个那边能用的')}`;
        return `<button class="pr rrow" data-hand="send" data-host="${esc(h.id)}"><div class="l1"><b>${esc(h.name)}</b><span class="sub">${esc(h.target)}</span><span class="st">${_t(`交出去 →`)}</span></div><div class="sub">${line}</div></button>`;
      }).join('')}</div>
      <div class="pop-note">${c?.terminal ? _t('点了之后，Claude 会在终端里开始写交接说明，你可以看着它写。') : _t('这个任务已经停了，会先把它重新打开，再让它交接。')}${_t(`需要线上权限、本机账号才能做的事，它会留给你来做。`)}</div>`;
  }
  if (kind === 'theme') {
    const pick = localStorage.getItem('lang') || 'auto';
    const langs = [['auto', _t('跟随系统')], ['zh', _t('中文')], ['en', 'English']];
    return `<div class="pop-title">${_t(`外观`)}</div>${['light', 'dark'].map(b => `<div class="skins-h">${b === 'light' ? _t('浅色') : _t('深色')}${b === 'light' ? `<span>${_t('移上去先看效果，点了才换')}</span>` : ''}</div><div class="skins">${THEMES.filter(t => t[2] === b).map(([k, l]) =>
      `<button class="${S.theme === k ? 'on' : ''}" data-theme="${k}"><div class="skin" data-skin="${k}"><i></i><span><em></em><em></em><em></em></span></div>${l}</button>`).join('')}</div>`).join('')}
      <button class="nav ${S.theme === 'system' ? 'on' : ''}" data-theme="system" data-tip="${_t('白天用你上次选的浅色，晚上用上次选的深色')}"><span class="sw sw-system"></span>${_t('跟随系统')}${S.theme === 'system' ? _t('<span class="sum">已选</span>') : ''}</button>
      <div class="pop-title sub2">${_t(`语言 · Language`)}</div>${langs.map(([k, l]) =>
      `<button class="nav ${pick === k ? 'on' : ''}" data-lang="${k}">${l}${pick === k ? _t('<span class="sum">已选</span>') : ''}</button>`).join('')}`;
  }
  if (kind === 'models') {
    const tabs = [['', _t('本机')], ...S.hosts.map(h => [h.id, h.name])];
    if (!tabs.some(t => t[0] === S.popMachine) && !S.addingHost) S.popMachine = '';
    const head = `<div class="mtabs">${tabs.map(([id, n]) => `<button class="${(!S.addingHost && S.popMachine === id) || (S.addingHost && id && S.hostDraft.edit === id) ? 'on' : ''}" data-machine="${esc(id)}" ${id ? `data-tip="${_t('双击编辑名字和地址')}"` : ''}>${esc(n)}</button>`).join('')}
      <button class="${S.addingHost && !S.hostDraft.edit ? 'on' : ''}" data-new-host>${icon('plus')}${_t(`远程机器`)}</button></div>`;
    if (S.addingHost) {
      const d = S.hostDraft;
      return `<div class="pop-title">${_t(`模型`)}</div>${head}<div class="pop-body">
        <div class="hostform"><input id="hname" placeholder="${_t(`名字，比如 Mac mini`)}" value="${esc(d.name)}${_t(`"><input id="htarget" placeholder="用户名@IP，比如 me@192.168.1.20" value="`)}${esc(d.target)}${_t(`"><input id="hport" placeholder="端口" value="`)}${esc(d.port)}">
          <button class="primary" data-add-host ${S.importing !== false ? 'disabled' : ''}>${S.importing === 'new' ? _t('正在连接…') : S.hostError ? _t('再试一次') : d.edit ? _t('保存') : _t('连接')}</button>${d.edit ? `<button class="ghost" data-cancel-host>${_t('取消')}</button>` : ''}</div>
        ${S.hostError ? hostErrorBox(S.hostError) : _t('<div class="sub pad">用你配好的 SSH 免密登录，ADE 不保存密码。那台机器上的模型和代理，都按它自己的设置来。</div>')}</div>`;
    }
    const id = S.popMachine, h = hostOf(id);
    const busy = S.importing === id;
    const all = S.models.filter(m => (m.host ?? '') === id && m.kind !== 'none');
    const list = all.filter(usable), hidden = all.filter(m => !usable(m));
    const tried = list.some(m => m.works === true);
    const rows = list.map(m => {
      const open = S.openModel === m.id;
      const state = busy && (S.trying.has(m.id) || !S.trying.size) ? _t('<span class="trying"><i class="spin"></i>正在试</span>')
        : m.works ? _t('<span class="ok">● 能用</span>') : _t('<span class="no" data-tip="还没真试过，点「重新检测」">—</span>');
      const detail = open ? `<div class="mdetail">
          <div>${_t(`启动：`)}${esc(m.launch)}${m.path ? `，${esc(m.path)}` : ''}</div>
          <div>${_t(`代理：`)}${m.proxy ? `${esc(m.proxy)}${_t(`，来自`)} ${esc(m.proxy_from)}` : _t('不走代理')}</div>
          ${m.precheck ? `<div>${_t(`启动前先跑：`)}${esc(m.precheck)}</div>` : ''}
          <div>${_t(`测试地址：`)}${esc(m.endpoint || '—')}</div>
          ${m.works ? `<div>${_t(`试了一句，正常回复`)}${m.actual_model ? `${_t(`（实际模型`)} ${esc(m.actual_model.replace(/\[.*\]$/, ''))}）` : ''}</div>` : ''}</div>` : '';
      // 同一个 CLI 有好几行时，升级情况只放第一行
      const cli = m.id.split('@')[0], u = list.find(x => x.id.split('@')[0] === cli) === m ? cliUpdOf(cli, id || null) : null;
      return `<div class="mline"><button class="mrow ${open ? 'open' : ''}" data-model-row="${esc(m.id)}"><span class="mname"><span><b>${esc(m.name)}</b><span class="ver">${esc(u?.version || m.version || '')}</span></span>${cliUpdLine(u)}</span>
        <span class="px">${esc(m.proxy ? m.proxy.replace('（带账号）', '') : _t('直连'))}</span>${state}</button>${cliUpdBtn(u, id || null)}</div>${detail}`;
    }).join('') + (S.cliUpd ?? []).filter(u => (u.host ?? null) === (id || null) && !list.some(m => m.id.split('@')[0] === u.cli)).map(u => {
      // 装了、在升级表里，但没检测通过 / 没导入的 CLI：也给一行，写明「用不了」和为什么，不能跟能用的看着一样
      const bad = hidden.find(m => m.id.split('@')[0] === u.cli);
      const why = bad ? (bad.fail || _t('没回复')) : _t('还没检测');
      return `<div class="mline"><div class="mrow"><span class="mname"><span><b>${esc(u.name)}</b><span class="ver">${esc(u.version || '—')}</span></span><span class="mupd"><span class="cu-bad">${_t('用不了：')}${esc(why)}</span></span>${cliUpdLine(u)}</span><span class="px">${esc(bad?.proxy ? bad.proxy.replace('（带账号）', '') : '')}</span><span class="no bad" data-tip="${esc(why)}">${bad ? _t('用不了') : '—'}</span></div>${cliUpdBtn(u, id || null)}</div>`;
    }).join('')
      // 升级表里还没有的、检测没过的：也一行，红字写原因（以前只在页面最底下一句话，看不到）
      + hidden.filter(m => !(S.cliUpd ?? []).some(u => (u.host ?? null) === (id || null) && u.cli === m.id.split('@')[0])).map(m => {
        const why = m.fail || _t('没回复');
        return `<div class="mline"><div class="mrow"><span class="mname"><span><b>${esc(m.name)}</b><span class="ver">${esc(m.version || '')}</span></span><span class="mupd"><span class="cu-bad">${_t('用不了：')}${esc(why)}</span></span></span><span class="px">${esc(m.proxy ? m.proxy.replace('（带账号）', '') : '')}</span><span class="no bad" data-tip="${esc(why)}">${_t('用不了')}</span></div></div>`;
      }).join('');
    const okCount = list.filter(m => m.works).length;
    const actions = `<div class="mact"><span class="sub">${h ? esc(h.target) : _t('这台电脑')}　${busy ? (S.trying.size ? `${_t(`还有`)} ${S.trying.size} ${_t(`个在试`)}` : _t('正在查装了哪些…')) : tried || hidden.length ? `${okCount} ${_t(`个能用`)}${hidden.length ? `${_t('，')}${hidden.length} ${_t('个用不了')}` : ''}` : `${list.length} ${_t(`个模型`)}`}</span>
      ${cliUpdHead(id || null)}
      <button class="ghost sm" data-import="${esc(id)}" ${S.importing !== false ? 'disabled' : ''}>${busy ? _t('检测中…') : all.length || h ? _t('重新检测') : _t('一键导入')}</button>
      ${h ? `<button class="link" data-edit-host="${esc(id)}">${_t('编辑')}</button><button class="link danger" data-remove-host="${esc(id)}${_t(`">移除`)}</button>` : ''}</div>`
      + (h && S.hostErr?.[id] && !busy ? `<div class="herr"><b>${S.hostErr[id].kind === 'NET' ? _t('连不上这台机器，下面的结果都是旧的') : _t('这台机器检测失败')}</b><p>${S.hostErr[id].kind === 'NET' ? _t('那台机器关了、没连上内网，或者地址变了（组网工具会重新分 IP）。地址变了就点「改地址」。') : ''}</p><button class="ghost sm" data-edit-host="${esc(id)}">${_t('改地址')}</button><div class="raw">${esc(S.hostErr[id].raw)}</div></div>` : '');
    return `<div class="pop-title">${_t(`模型`)}</div>${head}${actions}
      <div class="pop-body">${id ? '' : helpersHtml()}${rows || `<div class="empty">${busy ? _t('正在给每个模型发一句话试，要十几秒到一分钟…') : hidden.length ? _t('这台机器上的模型现在都用不了') : h ? _t('这台机器上没找到模型') : _t('还没导入。点「一键导入」，会给本机装的每个模型发一句话试，能回上来的才列出来。')}</div>`}</div>
 <div class="pop-note">${busy || tried || !list.length ? _t('每次检测都会给每个模型发一句「只回复 ok」，回得上来才算能用。') : _t('这些是旧的检测结果，点「重新检测」真试一遍。')}${_t(`启动方式跟你在终端里敲命令一样，.zshrc 里的代理照样管用。`)}</div>`;
  }
  if (kind === 'roles') {
    if (S.editRole) return roleForm(S.editRole);
    const order = r => r.models.length ? r.models.map(m => esc(shortSpec(m))).join(' → ') : _t('跟主 agent 一样');
    return `<div class="pop-title">${_t(`角色`)}<span class="sub">${c ? c.roles.length : 0} ${_t(`个`)}</span><button class="primary" data-role-new>${icon('plus')}${_t(`新建角色`)}</button></div>
      <div class="pop-note">${_t(`每个角色按顺序用模型，第一个用不了就换下一个。`)}</div>
      <div class="pop-body">${(c?.roles ?? []).map(r => `<button class="pr rrow" data-role-edit="${esc(r.name)}"><div class="l1"><b>${esc(r.name)}</b>
        ${r.builtin ? (r.file ? _t('<span class="tag">改过</span>') : '') : _t('<span class="tag">自建</span>')}<span class="st order">${order(r)}</span></div><div class="sub">${esc(r.duty)}</div></button>`).join('')}</div>`;
  }
  if (kind === 'skills') return skillsHtml(c);
  return '';
}

// 技能：同名的只列一次（Claude Code、Codex 各有一份的算一个）；点一下在下面展开它的说明全文
function mergedSkills(c) {
  const m = new Map();
  for (const k of c?.skills ?? []) {
    const x = m.get(k.name) ?? {name: k.name, description: k.description, dirs: {}, };
    x.dirs[k.source] = k.dir; if (!x.description) x.description = k.description;
    m.set(k.name, x);
  }
  return [...m.values()].sort((a, b) => a.name.localeCompare(b.name));
}
// 技能说明一般很长（还带「触发场景：…」）：列表里只放第一句，全文点开看
function skillGist(d) {
  let t = (d || '').replace(/\s+/g, ' ').trim();
  // YAML 多行写法（description: > 或 |）读出来只剩一个符号：不显示符号，提示点开看
  if (/^[>|][-+]?$/.test(t)) return _t('点开看说明');
  const cut = (re, min) => { const m = t.slice(min).search(re); if (m >= 0) t = t.slice(0, min + m); };
  cut(/(触发场景|触发[:：]|用户说|Use when|Use this|Triggers? on|Trigger[:：])/i, 8);
  cut(/[。；;]|\. /, 8);
  return t.replace(/[\s,，、:：;；—–(（-]+$/, '');
}
function skillRows(list) {
  if (!list.length) return `<div class="skempty">${_t('没找到')}</div>`;
  // 「只装在 Codex」这种：大多数都是的就不每行写一遍（标题栏已经写了总数），只标少数几个不一样的
  const all = mergedSkills(S.catalog ?? {}), half = all.length / 2;
  const nCx = all.filter(k => !k.dirs.claude).length, nCl = all.filter(k => !k.dirs.codex).length;
  return list.map(k => {
    const on = S.skillOpen === k.name;
    const one = !k.dirs.claude ? (nCx > half ? '' : _t('只装在 Codex')) : !k.dirs.codex ? (nCl > half ? '' : _t('只装在 Claude Code')) : '';
    const bad = (S.skillHealth?.items ?? []).find(x => x.name === k.name && x.flags.some(f => SK_CLEAN.includes(f)));
    const ai = S.skillReview?.items?.[k.name];
    const up = upOf(k);
    const chip = (up ? `<button class="skh-chip skup-chip" data-skup-diff="${esc(up.dir)}" data-tip="${_t('点开对比')}">${_t('有新版本')}</button>` : '') + (bad ? `<span class="skh-chip">${_t(SK_WHY[bad.flags.find(f => SK_CLEAN.includes(f))])}</span>` : '')
      + (ai && ai.verdict !== 'keep' ? `<span class="skh-chip ai ${ai.verdict}" data-tip="${esc(ai.reason + (ai.overlap ? ' · ' + _t('跟') + ' ' + ai.overlap + ' ' + _t('重了') : ''))}">${_t(SK_AI[ai.verdict])}</span>` : '');
    return `<div class="skrow${on ? ' on' : ''}" data-skill="${esc(k.name)}"><b>${esc(k.name)}</b><span class="skg">${esc(skillGist(k.description))}</span>${chip}${one ? `<span class="tag">${one}</span>` : ''}${S.skillHealth ? `<button class="skdel" data-skh-delname="${esc(k.name)}" data-tip="${_t('删掉（进垃圾桶，能恢复）')}">${icon('trash')}</button>` : ''}</div>`;
  }).join('');
}
function skillsShown(c) {
  const q = (S.skillQ || '').trim().toLowerCase(), list = mergedSkills(c);
  return q ? list.filter(k => (k.name + ' ' + k.description).toLowerCase().includes(q)) : list;
}
function skillsHtml(c) {
  const list = mergedSkills(c);
  // 只有一家能用的：写清是哪一家、哪几个，点一下另一家也能用
  const only = [['Claude Code', list.filter(k => !k.dirs.codex)], ['Codex', list.filter(k => !k.dirs.claude)]].filter(([, l]) => l.length);
  const names = l => l.slice(0, 3).map(k => k.name).join('、') + (l.length > 3 ? _t(' 等 {0} 个', l.length) : '');
  const fix = only.length ? `<div class="skh skfix"><div class="skh-bar"><span class="skf-t">${only.map(([who, l]) => `<span><b>${_t('只有 {0} 能用', who)}</b>${esc(names(l))}</span>`).join('')}</span><span class="skh-sp"></span><button class="ghost sm" data-skill-unify data-tip="${_t('在另一家建个链接指过去，不复制文件，原来的不动')}">${icon('check-check')}${_t('让两家都能用')}</button></div></div>` : '';
  if (!S.skillHealth) loadSkillHealth();
  if (!S.skillReview) { S.skillReview = {items: {}}; loadSkillReview(); }
  if (S.skTab === 'rules') return rulesHtml(list.length);
  return `<div class="pop-title">${skTabs(list.length)}<input class="skq" data-skq placeholder="${_t('搜技能')}" value="${esc(S.skillQ || '')}"></div><div class="pop-body skbody">${skillUpHtml()}${fix}${skillHealthHtml()}<div class="sklist">${skillRows(skillsShown(c))}</div></div>`;
}
// ---------- 技能体检：过期、没人用、坏了的标出来，一键移到技能垃圾（能恢复）；说明太长的提醒一下（每次对话都要带上） ----------
const SK_WHY = {deprecated: '已废弃', backup: '备份', broken: '坏了', unused: '90 天没用'};
const SK_CLEAN = ['deprecated', 'backup', 'broken', 'unused'];
// AI 体检：读每个技能的说明和正文，判断是不是真有用（只给建议，删不删你点）
const SK_AI = {remove: 'AI：建议删', merge: 'AI：可合并', improve: 'AI：要改', keep: 'AI：有用'};
// 技能页的两个页签：技能 / 说明文件（CLAUDE.md、AGENTS.md）
function skTabs(n) {
  const todo = (S.rules?.files ?? []).reduce((a, f) => a + rvCount(f), 0);
  return `<div class="sktabs"><button class="${S.skTab === 'rules' ? '' : 'on'}" data-sktab="skills">${icon('blocks')}${_t('技能')}<i>${n}</i></button><button class="${S.skTab === 'rules' ? 'on' : ''}" data-sktab="rules" data-tip="${_t('每次对话都会带上的规矩：CLAUDE.md、AGENTS.md。AI 帮你看哪些该删、该改短')}">${icon('file')}${_t('说明文件')}<em>CLAUDE.md</em>${S.rules ? `<i class="${todo ? 'hot' : ''}">${todo || S.rules.files.length}</i>` : ''}</button></div>`;
}
// ---------- 说明文件体检：AI 逐份读，给一条条「删掉 / 改短」，像代码评审那样接受或忽略；改之前都有备份，能撤 ----------
const rvCount = f => f.drop ? 1 : (f.edits?.length ?? 0);
const rvBytes = L => new TextEncoder().encode(L.join('\n')).length + (L.length ? 1 : 0);
const rvSave = f => f.drop ? f.bytes : (f.edits ?? []).reduce((a, e) => a + rvBytes(e.old) - rvBytes(e.new), 0);
let rvLoading = null, rvAgain = false;
async function loadRules() {
  if (rvLoading) { rvAgain = true; return rvLoading; }
  rvLoading = (async () => { try { S.rules = await invoke('rules_status'); } catch (e) { S.rules = {files: [], history: [], err: String(e)}; } })();
  await rvLoading; rvLoading = null;
  S.rvText = null;   // 文件可能改过了，全文重新读
  if (rvAgain) { rvAgain = false; return loadRules(); }
  drawRules();
}
function drawRules() {
  if (S.pop?.kind !== 'skills') return;
  const top = $('#pop .rvbody')?.scrollTop; renderPop();
  if (top != null && $('#pop .rvbody')) $('#pop .rvbody').scrollTop = top;
}
T.event.listen('rules-review', () => { if (S.rules) loadRules(); });
const rvIcon = (ic, tip, attrs, cls = '', sub = '') => `<button class="icon-btn ${cls}" ${attrs} aria-label="${tip}" data-tip="${tip}"${sub ? ` data-tip-sub="${sub}"` : ''}>${icon(ic)}</button>`;
function rulesHtml(n) {
  const r = S.rules;
  if (!r) { loadRules(); return `<div class="pop-title">${skTabs(n)}</div><div class="pop-body skbody rvbody"><div class="sub rvnone">${_t('读取中…')}</div></div>`; }
  const hot = r.files.filter(rvCount), ok = r.files.filter(f => f.at && !rvCount(f)), raw = r.files.filter(f => !f.at);
  const rank = {global: 0, parent: 1, project: 2}, by = (a, b) => rank[a.scope] - rank[b.scope] || rvSave(b) - rvSave(a) || a.show.localeCompare(b.show);
  const total = hot.reduce((a, f) => a + rvCount(f), 0), save = hot.reduce((a, f) => a + rvSave(f), 0), size = r.files.reduce((a, f) => a + f.bytes, 0);
  const sum = r.running ? `<span class="spin"></span><b>${_t('AI 在看')} ${r.done}/${r.total || '…'}</b><span class="sub">${_t('看完一批出一批，可以先处理下面的')}</span>`
    : total ? `<b>${total} ${_t('条建议')}</b><span class="sub">${_t('全接受能省')} ${fmtSize(save)}${_t('，现在一共')} ${fmtSize(size)}</span>`
    : raw.length ? `<b>${r.files.length} ${_t('份')} · ${fmtSize(size)}</b><span class="sub">${_t('每次对话都会带上。让 AI 挑出现在用不着的、过时的、重复的')}</span>`
    : `<b>${_t('都看过了')}</b><span class="sub">${r.files.length} ${_t('份')} · ${fmtSize(size)}</span>`;
  const bar = `<div class="skh rvtop"><div class="skh-bar">${sum}<span class="skh-sp"></span>
    ${r.history.length ? rvIcon('history', _t('改过的，能撤销'), 'data-rv-hist', S.rvHist ? 'on' : '') : ''}
    ${total ? rvIcon('check-check', _t('全部接受'), 'data-rv-allfiles', 'go', _t('改之前都有备份，能撤销')) : ''}
    ${r.running ? '' : raw.length ? `<button class="ghost sm" data-rv-check>${icon('spark')}${_t('AI 检查')}</button>` : rvIcon('spark', _t('重新检查'), 'data-rv-check')}</div>
    ${r.err && !r.running ? `<div class="rverr">${icon('alert')}<span>${_t('有没检查成的：')}${esc(r.err)}</span></div>` : ''}
    ${S.rvHist && r.history.length ? `<div class="skh-list">${r.history.map(h => `<div class="skh-row"><b>${esc(h.show)}</b><span class="sub">${h.n ? `${h.n} ${_t('条')}` : _t('整份删掉')} · ${when(h.at)}</span><span class="skh-sp"></span>${h.can ? rvIcon('reset', _t('撤销'), `data-rv-undo="${h.id}"`) : `<span class="sub">${_t('后来又改过')}</span>`}</div>`).join('')}</div>` : ''}</div>`;
  const plain = (title, L, key) => L.length ? `<button class="rvfold${S['rv' + key] ? ' on' : ''}" data-rv-fold="${key}">${icon('right')}${title} ${L.length}</button>${S['rv' + key] ? L.sort(by).map(rvFile).join('') : ''}` : '';
  S.rvraw ??= !hot.length;
  return `<div class="pop-title">${skTabs(n)}</div><div class="pop-body skbody rvbody">${bar}${hot.sort(by).map(rvFile).join('')}${plain(_t('还没检查'), raw, 'raw')}${plain(_t('不用改'), ok, 'ok')}</div>`;
}
function rvFile(f) {
  const n = rvCount(f), open = n && S.rvOpen?.has(f.path), k = `data-rvp="${esc(f.path)}"`;
  const cut = f.show.lastIndexOf('/') + 1, scope = {global: _t('每个项目都带'), parent: _t('下面的项目都带')}[f.scope];
  return `<div class="rvf${open ? ' open' : ''}"><div class="rvh"><button class="rvname" ${k} ${n ? 'data-rv-open' : 'data-rv-view'}>${icon(n ? 'right' : 'file')}<em>${esc(f.show.slice(0, cut))}</em><span>${esc(f.show.slice(cut))}</span></button>
    ${scope ? `<span class="rvtag">${scope}</span>` : ''}${f.links.length ? `<span class="rvtag" data-tip="${esc(f.links.join('\n'))}">${_t('几个名字共用')}</span>` : ''}<span class="skh-sp"></span>
    <span class="sub">${n ? `${f.drop ? _t('建议整份删掉') : `${n} ${_t('条')}`} · ${_t('省')} ${Math.max(1, Math.round(rvSave(f) / f.bytes * 100))}%` : fmtSize(f.bytes)}</span>
    ${n ? rvIcon('file', _t('看全文'), `${k} data-rv-view`) : S.rules.running ? '' : rvIcon('spark', f.at ? _t('重新检查这份') : _t('只检查这份'), `${k} data-rv-check`)}
    ${n ? rvIcon('check-check', f.drop ? _t('删掉这份') : _t('这份全部接受'), `${k} data-rv-ok`, 'go') : ''}</div>
    ${open ? (f.drop ? `<div class="rvc"><div class="rvr"><span>${_t('整份删掉：')}${esc(f.drop)}</span>${rvIcon('x', _t('忽略'), `${k} data-rv-no`, '', _t('以后不再提'))}${rvIcon('check', _t('接受'), `${k} data-rv-ok`, 'go')}</div></div>` : rvDiff(f, k)) : ''}</div>`;
}
// 左边原稿、右边改完的样子，两边对齐；没改的地方折起来，点了展开
const rvLine = (l, ln, rt, rn, c = '') => `<div class="sd ${c}"><i>${ln || ''}</i><code class="${l == null ? 'nil' : c && 'del'}">${esc(l ?? '') || ' '}</code><i>${rn || ''}</i><code class="${rt == null ? 'nil' : c && 'ins'}">${esc(rt ?? '') || ' '}</code></div>`;
function rvDiff(f, k) {
  const text = (S.rvText ??= new Map()).get(f.path), edits = [...f.edits].sort((a, b) => a.from - b.from);
  if (text === undefined) { S.rvText.set(f.path, null); invoke('read_text_file', {path: f.path}).then(t => { S.rvText?.set(f.path, t.text.split('\n')); drawRules(); }).catch(() => {}); }
  // 全文还没读到，或者文件刚被改过对不上：只摆改动的那几行
  const L = text && edits.every(e => e.old.every((l, i) => l.trimEnd() === (text[e.from - 1 + i] ?? '').trimEnd())) ? text : null, CTX = 3;
  let at = 1, shift = 0, out = `<div class="sd sdh"><b>${_t('原稿')}</b><b>${_t('改完')}</b></div>`;
  const same = (to, last) => {   // 两处改动之间没动的行
    if (!L || to < at) return;
    const n = to - at + 1, first = at === 1, head = first ? 0 : CTX, tail = last ? 0 : CTX, id = `${f.path}:${at}`, all = S.rvLong?.has(id) || n <= head + tail + 2;
    const rows = (x, y) => { let h = ''; for (let i = x; i <= y; i++) h += rvLine(L[i - 1], i, L[i - 1], i + shift); return h; };
    out += all ? rows(at, to) : `${rows(at, at + head - 1)}<button class="rvmore" data-rv-long="${esc(id)}">${icon('chevron')}${_t('没改的 {0} 行', n - head - tail)}</button>${rows(to - tail + 1, to)}`;
    at = to + 1;
  };
  for (const e of edits) {
    same(e.from - 1);
    out += `<div class="rvr"><b>${e.new.length ? _t('改短') : _t('删掉')}</b><span>${esc(e.reason)}</span>${rvIcon('x', _t('忽略'), `${k} data-rv-no="${e.id}"`, '', _t('以后不再提'))}${rvIcon('check', _t('接受'), `${k} data-rv-ok="${e.id}"`, 'go')}</div>`;
    for (let i = 0; i < Math.max(e.old.length, e.new.length); i++) out += rvLine(e.old[i], i < e.old.length ? e.from + i : 0, e.new[i], i < e.new.length ? e.from + shift + i : 0, 'chg');
    shift += e.new.length - e.old.length; at = e.from + e.old.length;
  }
  if (L) same(L.at(-1) === '' ? L.length - 1 : L.length, true);
  return `<div class="sdiff">${out}</div>`;
}
// 接受一批：[[文件, [哪几条]]]；没改成的说原因，改成的能一起撤
async function rvApply(list) {
  if (S.rvBusy || !list.length) return;
  S.rvBusy = true;
  try {
    const n = list.reduce((a, [, e]) => a + (e.length || 1), 0), r = await invoke('rules_apply', {list});
    await loadRules();
    if (r.bad.length) toast(r.bad.slice(0, 3).join('\n'), true);
    if (r.ids.length) toastAct(list.length > 1 ? `${_t('改好了')} ${r.ids.length} ${_t('份')}` : `${_t('接受了')} ${n} ${_t('条')}`, _t('撤销'), () => rvUndo(r.ids));
  } catch (err) { toast(String(err), true); }
  finally { S.rvBusy = false; }
}
async function rvUndo(ids) {
  const bad = [];
  for (const id of [...ids].reverse()) await invoke('rules_undo', {id}).catch(e => bad.push(String(e)));
  await loadRules(); toast(bad[0] ?? _t('撤销了'), !!bad.length);
}
async function rulesClick(e) {
  const tab = e.target.closest('[data-sktab]');
  if (tab) { S.skTab = tab.dataset.sktab; if (S.skTab === 'rules') loadRules(); renderPop(); return true; }
  const b = e.target.closest('.rvbody button'); if (!b) return false;
  const d = b.dataset, path = d.rvp, f = S.rules?.files.find(x => x.path === path), flip = (s, k) => (s.has(k) ? s.delete(k) : s.add(k), drawRules());
  if ('rvOpen' in d) flip(S.rvOpen ??= new Set(), path);
  else if ('rvLong' in d) flip(S.rvLong ??= new Set(), d.rvLong);
  else if ('rvFold' in d) { S['rv' + d.rvFold] = !S['rv' + d.rvFold]; drawRules(); }
  else if ('rvHist' in d) { S.rvHist = !S.rvHist; drawRules(); }
  else if ('rvView' in d) {
    try { const t = (await invoke('read_text_file', {path})).text; openSide(f.show.split('/').pop(), f.show, md(t)); $('#fileview').classList.add('skill'); } catch (err) { toast(String(err), true); }
  }
  else if ('rvCheck' in d) {
    S.rules = {...S.rules, running: true, done: 0, total: 0, err: ''}; drawRules();
    invoke('rules_check', {paths: path ? [path] : []}).then(ok => { if (!ok) toast(_t('AI 已经在看了')); }).catch(err => { toast(String(err), true); loadRules(); });
  }
  else if ('rvAllfiles' in d) rvApply(S.rules.files.filter(rvCount).map(f => [f.path, f.drop ? [] : f.edits.map(x => x.id)]));
  else if ('rvOk' in d) rvApply([[path, d.rvOk ? [d.rvOk] : f.drop ? [] : f.edits.map(x => x.id)]]);
  else if ('rvNo' in d) { if (d.rvNo) f.edits = f.edits.filter(x => x.id !== d.rvNo); else { f.edits = []; f.drop = false; } drawRules(); try { await invoke('rules_skip', {path, ids: d.rvNo ? [d.rvNo] : []}); } catch (err) { toast(String(err), true); } loadRules(); }
  else if ('rvUndo' in d) rvUndo([d.rvUndo]);
  return true;
}
async function loadSkillReview() { try { S.skillReview = await invoke('skill_review'); } catch { S.skillReview = {items: {}}; } if ($('#pop .skbody')) renderPop(); }
T.event.listen('skill-review', () => loadSkillReview());
async function loadSkillHealth(rescan) {
  // 正在读：读完再读一遍（删完、撤销完要拿到最新的）
  if (S.skillHealthLoading) { S.skillHealthAgain = true; return S.skillHealthLoading; }
  S.skillHealthLoading = (async () => {
    try { S.skillHealth = await invoke('skill_health', {rescan: !!rescan}); }
    catch (e) { S.skillHealth = {items: [], trash: [], error: String(e)}; }
  })();
  await S.skillHealthLoading; S.skillHealthLoading = null;
  if (S.skillHealthAgain) { S.skillHealthAgain = false; return loadSkillHealth(); }
  renderSettings?.();
  if (S.pop?.kind === 'skills') renderPop();
}
T.event.listen('skill-health', () => { S.skillHealth = null; loadSkillHealth(); });
// 每天看一次（开着 ADE 就行）：缓存超过一天后台会重扫，扫完推 skill-health
setTimeout(() => loadSkillHealth(), 90_000); setInterval(() => loadSkillHealth(), 6 * 3600_000);
function skillCandidates() {
  return (S.skillHealth?.items ?? []).filter(x => x.flags.some(f => SK_CLEAN.includes(f)));
}
// 技能列表里那一行要删：同名的几份（Claude、Codex 各一份）一起
function skillDirsOf(name) { return [...new Set((S.skillHealth?.items ?? []).filter(x => x.name === name).map(x => x.dir))]; }
// 删技能先问一句：列出要删的；第一次删时多说一句删到哪、怎么找回来
function confirmTrash(dirs) {
  const names = [...new Set(dirs.map(d => (S.skillHealth?.items ?? []).find(x => x.dir === d)?.name ?? d.split('/').pop()))];
  let first = false; try { first = !localStorage.getItem('skill-trash-seen'); } catch {}
  return new Promise(done => {
    modal(`<h3>${names.length > 1 ? `${_t('删掉这')} ${names.length} ${_t('个技能？')}` : `${_t('删掉技能「')}${esc(names[0])}」？`}</h3>
      ${names.length > 1 ? `<div class="cf-list">${names.slice(0, 12).map(n => `<span>${esc(n)}</span>`).join('')}${names.length > 12 ? `<span class="sub">${_t('等')} ${names.length} ${_t('个')}</span>` : ''}</div>` : ''}
      ${first ? `<div class="cf-tip">${icon('help')}<div>${_t('删掉的技能挪进 ADE 的垃圾桶（~/.yolo/ade/skill-trash），Claude Code、Codex、agy 以后都不再加载它。')}<br>${_t('想要回来：技能页右上角「垃圾桶」里点「恢复」。')}</div></div>` : `<div class="pop-note">${_t('进垃圾桶，随时能恢复')}</div>`}
      <div class="foot"><span style="flex:1"></span><button class="ghost" data-cf-no>${_t('取消')}</button><button class="danger" data-cf-yes>${icon('trash')}${_t('删掉')}</button></div>`);
    const end = v => { closeModal(); if (v) { try { localStorage.setItem('skill-trash-seen', '1'); } catch {} } done(v); };
    $('[data-cf-yes]').onclick = () => end(true);
    $('[data-cf-no]').onclick = () => end(false);
    $('[data-cf-yes]').focus();
  });
}
async function trashSkills(dirs) {
  if (!dirs.length) return;
  if (!await confirmTrash(dirs)) return;
  try {
    const before = new Set((S.skillHealth?.trash ?? []).map(t => t.id));
    const n = await invoke('skill_trash', {dirs});
    S.skillHealth = null; S.catalog = normCatalog(await invoke('local_catalog')); await loadSkillHealth();
    const ids = (S.skillHealth?.trash ?? []).map(t => t.id).filter(id => !before.has(id));
    toastAct(`${_t('删了')} ${n} ${_t('个')}`, _t('撤销'), async () => {
      for (const id of ids) await invoke('skill_restore', {id}).catch(() => {});
      S.skillHealth = null; S.catalog = normCatalog(await invoke('local_catalog')); loadSkillHealth();
    });
  } catch (err) { toast(String(err)); }
}
function fmtSize(n) { return n > 1 << 20 ? `${(n / (1 << 20)).toFixed(0)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`; }
function skillHealthHtml() {
  const h = S.skillHealth;
  if (!h) return '';
  const cand = skillCandidates(), trash = h.trash ?? [];
  const tip = h.scanning ? _t('正在统计…') : `${_t('按最近 90 天的使用记录')}${h.scannedAt ? ' · ' + when(h.scannedAt) : ''}${_t('，点这里重新统计')}`;
  const bar = `<div class="skh-bar">
    ${cand.length ? `<b class="skh-n">${cand.length}</b><span>${_t('个用不上')}</span>
      <button class="primary sm" data-skh-all>${icon('trash')}${_t('全部删掉')}</button>
      <button class="ghost sm" data-skh-open>${S.skhOpen ? _t('收起') : _t('挑着删')}</button>`
      : `<span class="sub">${h.scanning ? _t('正在统计…') : _t('技能都在用')}</span>`}
    <span class="skh-sp"></span>
    ${trash.length ? `<button class="ghost sm" data-skh-trashopen>${_t('垃圾桶')} ${trash.length}</button>` : ''}
    <button class="icon-btn" data-skh-rescan data-tip="${esc(tip)}" ${h.scanning ? 'disabled' : ''}>${icon('reset')}</button></div>`;
  const rows = S.skhOpen && cand.length ? `<div class="skh-list">${cand.map(x => `<div class="skh-row"><b>${esc(x.name)}</b>${x.flags.filter(f => SK_WHY[f]).map(f => `<span class="skh-chip">${_t(SK_WHY[f])}</span>`).join('')}${x.size > 50 << 20 ? `<span class="skh-chip">${fmtSize(x.size)}</span>` : ''}<span class="skh-sp"></span><button class="ghost sm danger" data-skh-del="${esc(x.dir)}">${icon('trash')}${_t('删')}</button></div>`).join('')}</div>` : '';
  const tr = S.skhTrashOpen && trash.length ? `<div class="skh-list">${trash.map(t => `<div class="skh-row"><b>${esc(t.name)}</b><span class="sub">${when(t.at)}</span><span class="skh-sp"></span><button class="ghost sm" data-skh-restore="${esc(t.id)}">${_t('恢复')}</button></div>`).join('')}</div>` : '';
  return `<div class="skh">${bar}${rows}${tr}${skillAiHtml()}</div>`;
}
function skillAiHtml() {
  const r = S.skillReview ?? {items: {}}, items = r.items ?? {};
  const names = new Set(mergedSkills(S.catalog ?? {}).map(k => k.name));
  const got = Object.entries(items).filter(([n]) => names.has(n));
  const by = v => got.filter(([, x]) => x.verdict === v);
  const run = r.running ? `<span class="sub">${_t('AI 在看')} ${r.done ?? 0}/${r.total || '…'} ${_t('批')}</span>`
    : `<button class="ghost sm" data-skai-run>${icon('spark')}${got.length ? _t('重新体检') : _t('开始体检')}</button>`;
  const chips = got.length ? ['remove', 'merge', 'improve'].map(v => by(v).length ? `<button class="skh-chip ai ${v}${S.skaiOpen === v ? ' on' : ''}" data-skai-open="${v}">${_t(SK_AI[v].replace('AI：', ''))} ${by(v).length}</button>` : '').join('') + `<span class="sub">${_t('有用')} ${by('keep').length}</span>`
    : `<span class="sub">${_t('让 AI 读一遍每个技能，看写得清不清楚、能不能照着做、跟别的重没重、过没过时')}</span>`;
  const bar = `<div class="skh-bar skai-bar"><b>${_t('AI 体检')}</b>${chips}<span class="skh-sp"></span>${r.at && !r.running ? `<span class="sub">${when(r.at)}</span>` : ''}${run}</div>`;
  const open = S.skaiOpen ? by(S.skaiOpen) : [];
  const list = open.length ? `<div class="skh-list">${open.map(([n, x]) => {
    const dirs = skillDirsOf(n);
    return `<div class="skh-row skai-row"><b>${esc(n)}</b><span class="skai-why">${esc(x.reason)}${x.overlap ? ` · ${_t('跟')} <b>${esc(x.overlap)}</b> ${_t('重了')}` : ''}</span><span class="skh-sp"></span>${dirs.length ? `<button class="ghost sm danger" data-skh-delname="${esc(n)}">${icon('trash')}${_t('删')}</button>` : ''}</div>`;
  }).join('')}</div>` : '';
  return bar + (r.err && !r.running ? `<div class="rverr">${icon('alert')}<span>${_t('有没检查成的：')}${esc(r.err)}</span></div>` : '') + list;
}
document.addEventListener('input', e => {
  if (!e.target.matches?.('[data-skq]')) return;
  S.skillQ = e.target.value;
  const b = $('#pop .sklist'); if (b) b.innerHTML = skillRows(skillsShown(S.catalog));
});
async function toggleSkill(name) {
  if (S.skillOpen === name && !$('#fileview')?.hidden) { S.skillOpen = null; closeFile(); return renderPop(); }
  S.skillOpen = name; renderPop();
  const k = mergedSkills(S.catalog).find(x => x.name === name);
  const dir = k.dirs.claude || k.dirs.codex, show = t => {
    openSide(name, tilde(dir), t == null ? _t('<div class="sub">读取中…</div>') : md(t.replace(/^---[\s\S]*?\n---\n?/, '')));
    $('#fileview').classList.add('skill');
  };
  show(S.skillText[name]);
  if (S.skillText[name] != null) return;
  try { S.skillText[name] = (await invoke('read_text_file', {path: dir + '/SKILL.md'})).text; }
  catch (e) { S.skillText[name] = String(e); }
  if (S.skillOpen === name) show(S.skillText[name]);
}

// 放在锚点右侧，底边对齐锚点（设置在左下角，往上长）；放不下就往左、往下挪
// 列表重绘后原来的锚点元素会被换掉，按名字重新找
function popAnchor() {
  const a = S.pop.anchor;
  if (a.isConnected) return a;
  // 交叉评审的按钮在标签栏里，标签栏重画后按任务 id 再找一次
  if (S.pop.kind === 'review') return $(`#tabs [data-review="${S.review?.id}"]`) || $(`[data-review="${S.review?.id}"]`) || a;
  if (S.schedOf) return $('#schedpick [data-pop]') || a;
  return $(`#rail [data-pop="${S.pop.key}"]`) || $(`[data-pop="${S.pop.key}"]`) || a;
}

// 设置里的东西（模型、角色、技能、外观）开成紧靠左栏的抽屉，占一半宽；其他小面板还是在点的地方旁边弹出
const DRAWERS = ['sched', 'models', 'roles', 'skills', 'stats', 'theme', 'guide', 'twomac', 'mobile', 'habits', 'voice'];

function placePop(anchor = popAnchor()) {
  const pop = $('#pop');
  if (pop.classList.contains('drawer')) { pop.style.left = $('#rail').getBoundingClientRect().right + 'px'; pop.style.top = '0px'; return; }
  const r = anchor.getBoundingClientRect(), w = pop.offsetWidth, h = pop.offsetHeight;
  const inRail = anchor.closest('#rail');
  let left = inRail ? $('#rail').getBoundingClientRect().right + 8 : r.left;
  // 下面放不下、上面放得下（底栏上的按钮）：开在按钮上方，不盖住它
  let top = inRail ? r.bottom - h : r.bottom + 6 + h > innerHeight - 8 && r.top - h - 6 >= 8 ? r.top - h - 6 : r.bottom + 6;
  left = Math.max(8, Math.min(left, innerWidth - w - 8));
  top = Math.max(8, Math.min(top, innerHeight - h - 8));
  pop.style.left = left + 'px'; pop.style.top = top + 'px';
}

function openPop(kind, anchor) {
  if (S.pop?.kind === kind && S.pop.key === anchor.dataset.pop) return closePop();
  S.pop = {kind, anchor, key: anchor.dataset.pop};
  S.schedOf = kind === 'sched' && anchor.closest('#schedpick') ? S.sel : null;
  const pop = $('#pop');
  pop.className = 'pop pop-' + kind + (DRAWERS.includes(kind) && !S.schedOf ? ' drawer' : '');
  fillPop(); pop.hidden = false;
  placePop(anchor); renderSettings();
  if (kind === 'mobile') mobileAccess('status');
  if (kind === 'usage') loadCodexResets();
  if (kind === 'models') loadHelpers();
  if (kind === 'sched') loadScheds();
}
// 抽屉右上角多一个关闭按钮
function fillPop() {
  const pop = $('#pop');
  if (S.pop.kind === 'mobile' && $('#mobile-email') && !S.mobile?.enabled && document.activeElement?.closest('.pop-mobile') && !mobileBusy && $('#pop').dataset.mobileMode === (S.mobileMode || 'code')) return;
  $('#pop').dataset.mobileMode = S.mobileMode || 'code';
  const html = popHtml(S.pop.kind) + (pop.classList.contains('drawer') ? `<button class="icon-btn dclose" data-pop-close data-tip="${_t(`关闭`)}" data-tip-sub="Esc">${icon('x')}</button>` : '');
  keepUi(pop, () => { pop.innerHTML = html; });
  if (S.pop.kind === 'mobile') updateMailButton();
}
function renderPop() { if (!S.pop) return; fillPop(); placePop(); if (pk && !$(`[data-pick="${pk.key}"]`)) closePick(); }
// 抽屉右上角的关闭按钮

function closePop() { if (themeTry.on) tryTheme(null); if (S.pop?.kind === 'voice') VoiceOut.quiet();
  S.mobileQr = null;
  if (!S.pop) return;
  if (S.pop.kind === 'skills' && $('#fileview')?.classList.contains('skill')) { S.skillOpen = null; closeFile(); }
  S.pop = null; $('#pop').hidden = true; renderSettings(); placeSide();
}
addEventListener('resize', () => S.pop && placePop());
setInterval(() => {
  if (S.pop?.kind === 'mobile') {
    if (S.mobileQr && S.mobileQr.until <= Date.now()) { S.mobileQr = null; renderPop(); }
    if (S.mobile?.enabled) mobileAccess('status');
  }
}, 2500);

// ---------- 中栏 ----------
// 派出去的人：左边列表里一行，点了右边抽屉看他和主 agent 的来往（页面不换）；写清状态、第几轮、一共多久
function kidItem(c) {
  const f = mateFacts(c), all = S.overview?.conversations ?? [];
  return `<button class="item child kid ${S.mate === c.id ? 'on' : ''}" data-mate="${c.id}">
    <div class="l1">${stIconOf(c, shownStatus(c, all))}<span class="t">${esc(c.title)}</span>${probBadge(c.id)}</div>
    <div class="l2"><span class="kst ${f.cls}">${f.state}</span><span>${_t(`第`)} ${f.rounds} ${_t(`轮`)}</span>${(() => { const n = (S.overview?.conversations ?? []).filter(x => x.parent === c.id).length; return n ? `<span>${_t(`带`)} ${n} ${_t(`个帮手`)}</span>` : ''; })()}${
      f.busy ? `<span>${_t(`共 <time data-tick="`)}${f.from}">${dur(f.to - f.from)}</time></span>` : `<span>${_t(`共`)} ${dur(f.to - f.from)}</span>`}<span>${esc(shortSpec({cli: c.cli, model: c.model, effort: c.effort, host: c.host}))}</span></div>
    <div class="l3">${esc(f.last || ' ')}</div>
  </button>`;
}
// 以前的任务标题可能就是一串路径：只留文件名
function niceTitle(t) {
  const s = (t || '').trim();
  return /^(~\/|\/|\.\/)\S+$/.test(s) ? _t('看 ') + (s.replace(/\/+$/, '').split('/').pop() || s) : s;
}
function item(c, child) {
  if (child) return kidItem(c);
  // 任务在项目的子目录里时标出来
  const sub = c.cwd && c.cwd !== c.project && c.cwd.startsWith(c.project + '/') ? c.cwd.slice(c.project.length + 1) : '';
  // 会话名（如 nx-riskcontrol-98）和子目录重复时只留子目录
  const showName = c.name && !c.parent && !(sub && c.name.toLowerCase().startsWith(sub.split('/').pop().toLowerCase()));
  const tags = c.tags.map(t => `<span class="tag">${esc(t)}</span>`).join('');
  return `<button class="item ${child ? 'child' : ''} ${S.sel === c.id ? 'on' : ''}" data-open="${c.id}">
    <div class="l1">${stIconOf(c, c.status)}<span class="t">${esc(niceTitle(c.title))}</span>${probBadge(c.id)}${runsElsewhere(c.id) ? `<span class="tag elsewhere">${_t('在')} ${esc(runsElsewhere(c.id).name)} ${_t('跑')}</span>` : ''}${tags}${c.feishu ? _t('<span class="fs">飞书</span>') : ''}</div>
    ${c.doing ? `<div class="ldo" data-tip="${esc(c.doing)}">${esc(c.doing)}</div>` : ''}<div class="l2">${sub ? `<span class="sub-dir">${esc(sub)}/</span>` : ''}${c.role ? `<span class="role">${esc(c.role)}</span>` : ''}${c.model || c.effort || c.parent ? `<span>${esc(shortSpec({cli: c.cli, model: c.model, effort: c.effort, host: c.host}))}</span>` : ''}${c.host ? `<span>${_t(`在`)} ${esc(hostOf(c.host)?.name ?? _t('远程'))} ${_t(`上`)}</span>` : ''}${c.background_runs ? `<span>${_t(`飞书后台`)} ${c.background_runs} ${_t(`次`)}</span>` : ''}${c.jobs?.length ? `<span class="jobs" data-tip="${_t(`后台在跑`)} ${c.jobs.length} ${_t(`条命令`)}">${icon('terminal')}${c.jobs.length}</span>` : ''}${working(c) && S.live[c.id]?.started ? `<time data-tick="${S.live[c.id].started}">${dur(Date.now() - S.live[c.id].started)}</time>` : `<time data-at="${c.last_at}">${when(c.last_at)}</time>`}</div>
  </button>`;
}

function renderItems() {
  const ov = S.overview; if (!ov) return;
  const p = projectOf(S.project);
  if (!p) {
    $('#colhead').innerHTML = _t('<div class="tt"><h2>任务</h2></div>');
    $('#chips').hidden = true;
    setHtml($('#list'), _t('<div class="empty">先在左边建个项目</div>'));
    return;
  }
  let convs = ov.conversations.filter(c => c.project === p.id);
  // 栏标题只写项目名；目录放到鼠标停上去的提示里
  const ptip = [(p.host ? (hostOf(p.host)?.name ?? _t('远程')) + '：' : '') + p.path_display, ...(p.dirs ?? [])].join('　');
  $('#colhead').innerHTML = `<div class="tt" data-tip="${esc(ptip)}"${p.dirs?.length ? ` data-tip-sub="${p.dirs.length} ${_t('个关联目录')}"` : ''}><h2>${esc(p.name)}</h2></div>
    <button class="icon-btn newbtn" data-new data-tip="${_t(`新任务`)}" data-tip-sub="⌘N">${icon('plus')}</button>`;
  const tags = [...new Set(convs.flatMap(c => c.tags))].sort();
  $('#chips').innerHTML = tags.map(t => `<button class="chip ${S.tag === t ? 'on' : ''}" data-tag="${esc(t)}">${esc(t)}</button>`).join('');
  $('#chips').hidden = !tags.length;
  if (S.tag) convs = convs.filter(c => c.tags.includes(S.tag));
  const top = convs.filter(c => !c.parent || !convs.some(x => x.id === c.parent));
  // 一个任务和它下面有事的角色是一组，组和组之间有分隔
  const tgroup = c => `<div class="tgroup">${item(c)}${subLines(c)}${kids(c.id)}</div>`;
  // 卡片下面只列「现在有事」的角色（在干活 / 在问你 / 出问题），一行一个；其余的在卡片第二行的小标签里
  // 6 小时前就做完的角色收起来，只留一行「还有 N 个早做完的」，点了再显示
  const kids = id => {
    const groups = roleGroups(id), showAll = S.showOld.has(id);
    const gone = ([r, g]) => g.every(staleKid) && !keepsReview(id, r);
    const old = groups.filter(gone), shown = showAll ? groups : groups.filter(x => !gone(x));
    return shown.map(([r, g]) => roleLine(r, g) + helperLines(g)).join('')
      + (old.length ? `<button class="rmore" data-kold="${id}">${showAll ? _t('收起早做完的') : `${_t(`还有`)} ${old.length} ${_t(`个早做完的`)}`}</button>` : '');
  };

  // 任务不多（≤3 个）时不分组：每行前面的图标已经说了状态，分组标题只是多占地方
  const few = top.filter(c => !c.archived).length <= 3;
  const pinT = S.pins?.tasks ?? {};
  const pinned = top.filter(c => pinT[c.id] && !c.archived).sort((a, b) => pinT[b.id] - pinT[a.id]);
  const pinHtml = pinned.length ? `<div class="gtitle pin">${icon('pin')}${_t('置顶')}<span>${pinned.length}</span></div>` + pinned.map(c => tgroup(c)).join('') : '';
  // 按标签筛完、主任务不在了的子任务也排在顶层：它们的「交回了 / 在问主任务 / 停下了」也要有一组，不然整行不见
  const html = Object.entries(STATUS_ALL).map(([st, label]) => {
    const list = top.filter(c => c.status === st && !c.archived && !pinT[c.id]);
    if (few) return list.map(c => tgroup(c)).join('');
    return list.length ? `<div class="gtitle">${stIcon(st)}${label}<span>${list.length}</span></div>` + list.map(c => tgroup(c)).join('') : '';
  }).join('');
  // 换了厂商的旧任务：新任务里能翻到它的对话，列表里不再单独占一行
  const arch = top.filter(c => c.archived && !S.moved?.[c.id]);
  const archHtml = arch.length ? `<button class="gtitle fold" data-show-arch>${icon(S.showArch ? 'chevron' : 'right')}${_t(`已归档`)}<span>${arch.length}</span></button>` + (S.showArch ? arch.map(c => tgroup(c)).join('') : '') : '';
  // 回收站：删掉的任务放 7 天，能拿回来
  const trashN = (S.trash ?? []).filter(t => !S.project || t.project === S.project).length;
  const trashHtml = trashN ? `<button class="gtitle fold" data-trash>${icon('right')}${_t('回收站')}<span>${trashN}</span></button>` : '';
  // 列表最后一行就是「新任务」：不用记快捷键、也不用先关掉右边的任务
  const newRow = `<button class="newrow ${S.sel === 'new' ? 'on' : ''}" data-new>${icon('plus')}<span>${_t(`新任务`)}</span><kbd>⌘N</kbd></button>`;
  // 新建在栏标题右边的 ＋（⌘N）；列表下面不再重复一个大按钮，只有还没有任务时摆一个
  setHtml($('#list'), pinHtml + html + archHtml + trashHtml || `<div class="empty">${_t(`还没有任务`)}</div>${newRow}`);
}

// ---------- 右栏 ----------
function tabTitle(id) {
  if (id === 'new') return _t('新任务');
  return convOf(id)?.title ?? _t('任务');
}

// 项目里最近动过的一个任务（不算归档的和子任务）
const latestTask = project => (S.overview?.conversations ?? [])
  .filter(c => c.project === project && !c.archived && !c.parent)
  .sort((a, b) => b.last_at - a.last_at)[0]?.id;

// 当前项目开着的标签页（「新任务」跟着当前项目走）
// 子任务在主任务的标签页里打开：它属于哪个标签页
const tabOf = id => { const p = convOf(id)?.parent; return p && convOf(p) ? p : id; };
const projectTabs = () => S.tabs.filter(id => id === 'new' || (convOf(id)?.project ?? S.project) === S.project);

// ---------- 交叉评审：换一个模型独立审这个任务（主任务或子任务）的产出，审完交回给主 agent ----------
function reviewDefault(cli) {
  const others = S.models.filter(m => usable(m) && !m.host && cliOf(m) !== cli);
  const pick = others.find(m => cliOf(m) === (cli === 'codex' ? 'claude' : 'codex')) ?? others[0] ?? S.models.find(m => usable(m) && !m.host);
  return pick ? {cli: cliOf(pick), model: pick.default_variant ?? null, effort: 'high', host: null} : {cli: 'claude', model: null, effort: 'high', host: null};
}
async function reviewPop(id, anchor) {
  const c = convOf(id); if (!c) return;
  const main = c.parent ?? c.id;
  // 这个任务选过评审模型就用选过的（输入框下面「交叉评审」那个胶囊是同一个设置）
  if (!S.revSpec[main]) { const saved = await invoke('get_review_spec', {id: main}).catch(() => null); if (saved) S.revSpec[main] = {...saved, forced: true}; }
  S.review = {id, main, spec: S.revSpec[main]?.forced ? (({forced, ...x}) => x)(S.revSpec[main]) : reviewDefault(c.cli), pre: null, focus: ''};
  openPop('review', anchor);
  // 先给你看：审的是什么、对照你的哪些要求、这段时间改了哪些文件
  const pre = await invoke('review_preview', {target: id}).catch(e => ({error: String(e)}));
  if (S.review?.id === id) { S.review.pre = pre; if (S.pop?.kind === 'review') renderPop(); }
}
function reviewHtml() {
  const r = S.review, c = r && convOf(r.id); if (!c) return '';
  return `<div class="pop-title">${_t(`交叉评审`)}</div><div class="pop-body review">
    <div class="sub">${_t(`换一个模型独立审「`)}${esc((c.parent ? subTitle(c) : niceTitle(c.title)).slice(0, 40))}${_t(`」的产出（它用的是`)} ${esc(shortSpec({cli: c.cli, model: c.model, effort: c.effort}))}${_t(`），按「必须改 / 建议改」列问题，审完交回给主 agent。`)}</div>
    ${reviewPreHtml(r.pre)}
    <textarea class="rvfocus" data-rv-focus rows="2" placeholder="${_t('想让它重点看什么（不写就对照你的要求全面看）')}">${esc(r.focus || '')}</textarea>
    <div class="rline"><span>${_t(`用哪个模型审`)}</span>${pill(r.spec, 'review')}</div>
    <div class="foot"><button class="primary" data-review-go="${c.id}${_t(`">开始评审`)}</button></div></div>`;
}
// 审什么：交回的话、对照的要求、改了哪些文件（多的收起来）
function reviewPreHtml(p) {
  if (!p) return `<div class="rvpre muted">${_t('在看要审的内容…')}</div>`;
  if (p.error) return `<div class="rvpre muted">${esc(p.error)}</div>`;
  const files = p.files ?? [], commits = p.commits ?? [];
  const sec = (title, body, open) => `<details class="rvsec" ${open ? 'open' : ''}><summary>${title}</summary>${body}</details>`;
  return `<div class="rvpre">
    ${sec(`${_t('审的是')}：${esc(p.label)}`, `<pre>${esc((p.excerpt || _t('（没有内容）')).replace(/\[([^\]]+)\]\((?:file:\/\/|https?:\/\/)[^)]+\)/g, '$1').replace(/`/g, ''))}</pre>`, true)}
    ${sec(`${_t('改动')}：${files.length ? `${files.length} ${_t('个文件')}` : _t('没看到改动')}${commits.length ? ` · ${commits.length} ${_t('个提交')}` : ''}<em>${esc(p.dir || '')}</em>`,
      `${commits.length ? `<div class="rvlist">${commits.map(x => `<code>${esc(x)}</code>`).join('')}</div>` : ''}<div class="rvlist">${files.map(f => `<code>${esc(f)}</code>`).join('')}</div>`, files.length && files.length <= 8)}
    ${sec(`${_t('对照你的要求')}${p.latest?.length ? `（${_t('最初的 + 后来说的')} ${p.latest.length} ${_t('条')}）` : ''}`,
      `<pre>${esc(p.asked)}</pre>${(p.latest ?? []).map(x => `<pre class="later">${esc(x)}</pre>`).join('')}`, false)}
  </div>`;
}
document.addEventListener('input', e => { if (e.target.matches?.('[data-rv-focus]') && S.review) S.review.focus = e.target.value; });
async function startReview(id) {
  try {
    const kid = await invoke('cross_review', {target: id, spec: S.review.spec, focus: S.review.focus || null});
    closePop(); closePick();
    toast(_t('交叉评审派出去了，审完会交回给主 agent'));
    lastOverview = ''; await refreshOverview(); ensureTerm?.(kid);
  } catch (e) { toast(String(e)); }
}

// 当前任务的状态、标签、交接按钮放在标签栏右边，正文里只留标题
function tabCtx() {
  const c = S.detail?.conversation;
  if (!c || S.sel !== c.id) return '';
  const p = projectOf(c.project);
  const away = runsElsewhere(c.id);
  // 接待页自己写着「接待中」：右上角按普通任务算的「没在跑」会跟它打架
  return `${c.role === RECEPT_ROLE ? '' : `<span class="pill ${c.status}">${STATUS_ALL[c.status] ?? ''}</span>`}${away ? `<span class="tag elsewhere" data-tip="${_t('那台机器上开着它的终端；在这边接着发，两边的对话会分叉')}">${_t('正在')} ${esc(away.name)} ${_t('上跑')}</span>` : ''}${c.tags.map(t => `<span class="tag">${esc(t)}</span>`).join('')}<button class="tool" data-tags="${c.id}" data-tip="${_t('改标签')}">${icon('tag')}</button>${c.host ? '' : `<button class="tool" data-pop="review" data-review="${c.id}" data-tip="${_t('交叉评审')}" data-tip-sub="${_t('换一个模型审它的产出')}">${icon('scan-search')}</button>`}${handoffButton(c, p)}`;
}
function renderTabs() {
  // 正在标签栏里改标签：先不重画，免得打的字没了
  if (document.activeElement?.classList.contains('taginput') && document.activeElement.closest('#tabs')) return;
  S.tabs = S.tabs.filter(id => id === 'new' || convOf(id) || terms.has(id));
  const mine = projectTabs();
  if (S.sel && !mine.includes(tabOf(S.sel))) S.sel = mine.at(-1) || null;
  const focus = document.body.classList.contains('focus');
  // 只换变了的那一块：整条重画的话，鼠标按下和松开之间刚好刷新一次，按钮被换掉，这次点击就丢了
  const bar = $('#tabs');
  if (!bar.querySelector(':scope > .tablist')) bar.innerHTML = '<div class="tablist"></div><div class="tabctx"></div><div class="tabtools"></div>';
  setHtml(bar.querySelector('.tablist'), `${mine.map(id => {
    const kid = S.sel !== id && convOf(S.sel)?.parent === id ? convOf(S.sel) : null;
    return `<button class="${S.sel === id || kid ? 'on' : ''}" data-open="${id}" title="${esc(tabTitle(id))}"><span class="t">${esc(tabTitle(id))}</span>${kid ? `<span class="tkid">› ${esc(kid.role || _t('子任务'))}</span>` : ''}${kid ? `<span class="x" data-tip="${_t(`回到主任务`)}">${icon('x')}</span>` : `<span class="x" data-close="${id}${_t(`" data-tip="关闭">`)}${icon('x')}</span>`}</button>`;
  }).join('')}`);
  setHtml(bar.querySelector('.tabctx'), tabCtx());
  setHtml(bar.querySelector('.tabtools'), `${hudButton()}<button class="tool ${S.pilot?.on() ? 'on' : ''}" data-pilot="open" data-tip="${_t('语音模式：一直听着，说什么它就在 ADE 里替你做什么')}" data-tip-sub="${_t('双击右 ⌘')}">${icon('audio-lines')}</button><button class="tool ${$('#drawer') && !$('#drawer').hidden ? 'on' : ''}${_t(`" data-drawer data-tip="终端" data-tip-sub="⌘J">`)}${icon('term')}</button><button class="tool" data-focus data-tip="${focus ? _t('退出专注') : _t('专注模式')}" data-tip-sub="${focus ? 'Esc' : '⌘\\'}">${icon(focus ? 'unfocus' : 'focus')}</button>`);
}
// 子任务的标题去掉前面的「角色：」
const subTitle = c => c.role && c.title.startsWith(c.role + '：') ? c.title.slice(c.role.length + 1) : c.title;

function renderBody() {
  const b = $('#body'), live = $('#live'), resume = $('#resume');
  if (document.activeElement?.classList.contains('taginput')) return; // 正在改标签时不打断
  // 输入框只在不是任务页时藏起来；任务页刷新时一直在，不然对话区会先变高再变矮，WebView 会把中间那一下画出来（页面跳）
  live.hidden = true;
  const noTask = () => { resume.hidden = true; };
  if (!S.overview) { noTask(); b.innerHTML = _t('<div class="welcome">加载中…</div>'); return; }
  if (!S.overview.projects.length) {
    noTask();
    if (b.dataset.key !== 'welcome') { b.dataset.key = 'welcome'; b.innerHTML = welcome(); mountProjectForm(); }
    return;
  }
  if (S.sel === 'new') {
    noTask();
    restoreDrawer();
    if (b.dataset.key !== 'new') { b.dataset.key = 'new'; b.innerHTML = composePage(); $('#prompt')?.focus(); }
    return;
  }
  const d = S.detail;
  // 没开任务：右边就是输入框，直接打字开新任务（每个项目一份，轮询刷新时不重画、打的字不丢）
  if (!S.sel) {
    const k = 'home:' + S.project;
    noTask(); restoreDrawer();
    if (b.dataset.key !== k) { b.dataset.key = k; b.innerHTML = composePage(); $('#prompt')?.focus(); }
    return;
  }
  if (!d) return;

  const c = d.conversation;
  if (c.id !== S.sel) return;   // 刚切过来、它的内容还没到：先不动
  const key = c.id;
  if (c.role === RECEPT_ROLE) { renderReception(c); return; }
  restoreDrawer();

  // 只改变了的地方：换任务才整页重画；同一个任务里消息只往后加，标题、进展有变化才换，页面不跳
  const firstOpen = b.dataset.key !== key;
  if (firstOpen) stick = true;
  b.dataset.key = key;
  const bg = d.background.length ? `<details class="bg"><summary>${_t(`飞书后台处理　最近`)} ${d.background.length} ${_t(`次（共`)} ${c.background_runs} ${_t(`次）`)}</summary>${
    d.background.map(r => `<div class="r"><time>${when(r.at)}</time><span>${esc((r.said || _t('没有回复内容')).replace(/\*\*|`/g, ''))}</span></div>`).join('')}</details>` : '';
  if (firstOpen) b.innerHTML = `<div class="page"><div id="stickq" hidden></div><div id="attnbox"></div><div id="head"></div><div id="bgbox"></div><div id="earlier"></div><div id="moreup"></div><div class="msgs" id="msgs"></div><div id="pendbox"></div></div>`;
  setHtml($('#head'), headHtml(d));
  const tc = $('#tabs .tabctx'); if (tc && !tc.querySelector('.taginput')) setHtml(tc, tabCtx());
  setHtml($('#bgbox'), bg);
  renderEarlier(c);
  renderMsgs(d, c, firstOpen);
  maybeSuggest(c);
  setHtml($('#pendbox'), pendHtml(c.id));
  refreshSug(); showNudge();
  renderAttn(c);

  resume.hidden = false;
  // 本机的任务底下一直有输入框：在跑就打进它的终端，停了就接上之前的对话再说；它在终端里问选项时，选项出在输入框上面
  if (!c.host) {
    if (resume.dataset.key !== c.id) {
      resume.dataset.key = c.id; resume.className = 'replying'; menuSig = null;
      resume.innerHTML = `<div class="rbox"><div id="secretcard"></div><div id="apcards"></div><div id="attnnear"></div><div id="swapbar"></div><div id="feedbox"></div><div id="menucard" hidden></div><div id="todocard" hidden></div><div class="composer"><div id="qprompts" class="qprompts"></div><div class="atts" hidden></div><textarea id="reply" rows="3" placeholder="${_t(`接着跟它说…（回车发送，Shift+回车换行）`)}"></textarea>
        <div class="bar"><span class="lp"><span id="tpick">${pill(taskSpec(c), 'task:' + c.id)}</span><span id="ppick">${permPill(c.id, c.cli)}</span>${c.parent ? '' : `<span id="tgtpick">${tgtPill(c.id)}</span><span id="kpick">${kidPill(c.id)}</span><span id="rvpick">${revPill(c.id)}</span><span id="trpill">${trPill(c.id)}</span><span id="rcpill">${taskReceptPill(c)}</span><span id="schedpick">${schedPill(c.id)}</span>`}</span><span class="rp">${c.parent ? '' : awayBtn(c.id)}<span id="ctxhud"></span><span id="stashpick">${stashBtn(c.id)}</span>${expertBtn('reply')}<button class="micbtn" id="micbtn" data-mic data-tip="${_t('语音输入')}" data-tip-sub="${_t('按住右 ⌘ 说话')}">${icon('mic')}</button><button class="sendbtn stop" id="stopbtn" data-task-act="interrupt" data-id="${c.id}" data-tip="${_t('打断它手上这一步')}" hidden>${icon('stop')}</button><button class="sendbtn" id="sendbtn" data-send="${c.id}${_t(`" data-tip="发送" data-tip-sub="回车">`)}${icon('up')}</button></span></div></div></div>`;
      renderQuick();
      // 没发出去的草稿：换回这个任务时原样放回去
      const ta = $('#reply'), dr = drafts()[c.id];
      if (ta && dr) { ta.value = dr; autoGrow(ta); syncQuick(); }
      renderAtts();
    }
    loadTaskOpts(c);
    loadSecrets(c.id);
    loadApprovals(c.id);
    // 开没开、有几个，随时会在别处变（开了接待、派了子任务、建了定时）：每次都照现在的样子画，没变就不动
    for (const [at, html] of [['#tgtpick', tgtPill], ['#kpick', kidPill], ['#rcpill', () => taskReceptPill(c)], ['#schedpick', schedPill]]) if ($(at)) setHtml($(at), html(c.id));
    // 进展面板钉在输入框上面、高度固定：步骤一条条来、这一轮做完、出错，对话区都不动
    setHtml($('#feedbox'), feedHtml(c));
    renderAttn(c);
    setHtml($('#ctxhud'), ctxHtml(d.context)); setHtml($('#swapbar'), swapHtml(d));
    setTodo(d, c);
    if (c.terminal) pollMenu(c.id); else $('#menucard').hidden = true;
    syncSendBtn();
    follow();
    return;
  }
  resume.dataset.key = ''; resume.className = '';
  // 只剩远程机器上的任务走到这里
  resume.innerHTML = c.terminal ? `<span>${_t(`这个任务在`)} ${esc(hostOf(c.host)?.name ?? _t('远程机器'))} ${_t(`上跑，在下面的终端里跟它说（⌘J）。`)}</span>`
    : `<span>${_t(`这个任务在`)} ${esc(hostOf(c.host)?.name ?? _t('远程机器'))} ${_t(`上，已经结束。`)}</span>`;
  follow();
}

const tilde = p => { const h = S.overview?.projects.find(x => p?.startsWith(x.path)); return h ? p.replace(h.path, h.path_display) : p; };

// 交接按钮：Claude 任务、项目是带远端的 git 仓库、加过远程机器、装了 mini-handoff 才能用
function handoffButton(c, p) {
  if (!S.hosts.length || p?.host || c.host) return '';
  const g = S.git[p?.path];
  const why = !g ? _t('正在检查这个项目…')
    : !g.handoff ? _t('没装 mini-handoff')
    : !g.repo ? _t('这个项目不是 git 仓库，交接要靠 git 同步代码，交不了')
    : !g.remote ? _t('这个仓库没配远端（origin），代码推不上去，交不了')
    : (c.cli || 'claude') !== 'claude' ? _t('目前只有 Claude 的任务能交接（交接说明得由它来写）') : '';
  // 用不了就不放（一个点不了的图标看不懂是干啥的）；能用时提示说清楚是做什么
  if (why) return '';
  const to = S.hosts.length === 1 ? S.hosts[0].name : _t('其他机器');
  return `<button class="ghost sm hbtn" data-pop="handoff" data-tip="${_t('交给')} ${esc(to)} ${_t('接着做')}" data-tip-sub="${_t('代码推上去，那台机器接着跑，随时能收回')}">${icon('send')}<span class="hl">${_t(`交给`)}${S.hosts.length === 1 ? ' ' + esc(S.hosts[0].name) : _t('其他机器')}</span></button>`;
}

// 远程机器上这个仓库的交接状态条
function handoffBar(c, p) {
  const st = S.handoff[p?.path];
  if (!st || !st.show) return '';
  const h = hostOf(st.host);
  return `<div class="hbar ${st.running ? 'run' : ''}"><div class="t"><b>${st.running ? `${_t(`正在`)} ${esc(h?.name)} ${_t(`上接着做`)}` : `${esc(h?.name)} ${_t(`停下了`)}${st.status ? `（${esc({working: _t('还没做完'), paused: _t('暂停了'), done: _t('做完了'), blocked: _t('卡住了')}[st.status] ?? st.status)}）` : ''}`}</b>
      <span class="sub">${esc(st.last || '')}</span>${st.branch ? `<div class="sub">${esc(st.branch)}</div>` : ''}</div>
    <div class="ops"><button class="primary sm" data-hand="take" data-host="${esc(st.host)}${_t(`">收回本机`)}</button>
      ${st.running ? `<button class="ghost sm" data-hand="take-wait" data-host="${esc(st.host)}${_t(`">跑完这轮再收`)}</button><button class="ghost sm" data-hand="stop" data-host="${esc(st.host)}${_t(`">暂停`)}</button>` : ''}
      <button class="link" data-hand="log" data-host="${esc(st.host)}${_t(`">看日志`)}</button></div></div>`;
}

// 一个人的工作区头部：他是谁、在干嘛；手上这件、同时在做的、交回过的（点了换到那件的对话）、它找的帮手
function personHead(c, parent, d) {
  const all = S.overview?.conversations ?? [];
  // 帮手的工作区：上一级是他的负责人
  const boss = parent.parent ? parent : null, main = boss ? convOf(boss.parent) : parent;
  const role = c.role || _t('子任务');
  const g = boss ? all.filter(x => x.parent === boss.id) : kidsOf(main.id).filter(k => (k.role || _t('子任务')) === role);
  const f = mateFacts(c), L = S.live[c.id];
  const now = f.busy && clockOf(L) ? `　${_t(`本轮 <time data-tick="`)}${L.started}">${dur(Date.now() - L.started)}</time>` : '';
  const others = g.filter(k => k.id !== c.id);
  const busyOthers = others.filter(k => working(k) || k.report?.kind === 'ask');
  // 交回过：真交回了（done）的；其余（停在半路、要你处理…）跟在干的放一起，不混进「交回过」
  const doneOthers = others.filter(k => !busyOthers.includes(k) && k.report?.kind === 'done' && !working(k));
  const leftOthers = others.filter(k => !busyOthers.includes(k) && !doneOthers.includes(k));
  const chip = k => `<button class="jchip" data-open="${k.id}">${stIcon(shownStatus(k, all))}${esc(subTitle(k))}</button>`;
  const helpers = all.filter(x => x.parent === c.id);
  return `<div class="crumbs"><button class="crumb" data-open="${main.id}">${icon('left')}<span>${esc(main.title)}</span></button>${boss ? `<span class="crumbrole">›</span><button class="crumb" data-open="${boss.id}"><span>${esc(boss.role || '')}</span></button>` : ''}</div>
    <div class="phead"><b class="prole">${esc(boss ? role + _t(' 的帮手') : role)}</b><span class="kst ${f.cls}">${f.state}</span><span class="pm">${_t(`第`)} ${f.rounds} ${_t(`轮`)}　${esc(shortSpec({cli: c.cli, model: c.model, effort: c.effort, host: c.host}))}${now}</span></div>
    <div class="pjob"><span class="pl">${_t(`手上这件`)}</span><b>${esc(subTitle(c))}</b></div>
    ${busyOthers.length ? `<div class="pjob"><span class="pl">${_t(`同时在做`)}</span><span class="jchips">${busyOthers.map(chip).join('')}</span></div>` : ''}
    ${leftOthers.length ? `<div class="pjob"><span class="pl">${_t(`没交回的`)}</span><span class="jchips">${leftOthers.map(chip).join('')}</span></div>` : ''}
    ${doneOthers.length ? `<details class="pjob pdone"><summary><span class="pl">${_t(`交回过`)}</span>${doneOthers.length} ${_t(`件`)} ${icon('right')}</summary><span class="jchips">${doneOthers.map(chip).join('')}</span></details>` : ''}
    ${helpers.length ? `<div class="pjob"><span class="pl">${_t(`它的帮手`)}</span><span class="jchips">${helpers.map(chip).join('')}</span></div>` : ''}`;
}

// ---------- 主任务的「协作」：每个角色现在怎样；展开是主 agent 和各个人的来往，按时间倒着排 ----------
function collabOpen() { try { return localStorage.getItem('collab-open') === '1'; } catch { return false; } }
function collabHtml(c) {
  const groups = roleGroups(c.id); if (!groups.length) return '';
  const all = S.overview?.conversations ?? [];
  const summary = groups.map(([r, g]) => {
    const cur = currentOf(g), f = mateFacts(cur);
    // 在返工：写上主 agent 最后让它改什么
    const why = f.state === _t('在返工') ? (f.th.filter(x => x.who !== 'kid').at(-1)?.text ?? '').replace(/\s+/g, ' ').slice(0, 18) : '';
    return `<button class="cchip" data-open="${cur.id}">${stIcon(shownStatus(cur, all))}<b>${esc(r)}</b><span class="kst ${f.cls}">${f.state}</span>${why ? `<em>${esc(why)}…</em>` : ''}</button>`;
  }).join('');
  const open = collabOpen();
  let list = '';
  if (open) {
    const ev = groups.flatMap(([r, g]) => g.flatMap(k => (S.threads[c.id]?.[k.id] ?? []).map(it => ({...it, role: r, kid: k}))))
      .sort((a, b) => b.at - a.at).slice(0, 12);
    const arrow = it => it.who === 'kid' ? `<b>${esc(it.role)}</b> ${_t(`→ 主 agent`)}` : it.who === 'user' ? `${_t(`你 →`)} <b>${esc(it.role)}</b>` : `${_t(`主 agent →`)} <b>${esc(it.role)}</b>`;
    const verb = it => it.who === 'kid' ? (KIND[it.kind] ?? _t('说')) : it.kind === 'dispatch' ? _t('派活') : _t('让它改');
    list = `<div class="clist">${ev.map(it => `<button class="cev" data-open="${it.kid.id}"><time>${hm(it.at)}</time><span class="ca">${arrow(it)}</span><span class="cv">${verb(it)}</span><span class="ct">${esc(briefless(it.text).replace(/\s+/g, ' ').slice(0, 90))}</span></button>`).join('') || _t('<div class="sub">还没有来往</div>')}</div>`;
  }
  return `<div class="collab${open ? ' open' : ''}"><div class="crow"><button class="ctoggle" data-collab>${icon('right')}${_t(`协作`)}</button><span class="cchips">${summary}</span></div>${list}</div>`;
}
// 派活时 ADE 在前面加的「你在这个任务里的角色是…」去掉，只看真正派的活
const briefless = t => t.startsWith('你在这个任务里的角色是') && t.includes('\n\n') ? t.slice(t.indexOf('\n\n') + 2) : t;
const hm = at => { const d = new Date(at), t = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`; return new Date().toDateString() === d.toDateString() ? t : `${d.getMonth() + 1}-${d.getDate()} ${t}`; };

function headHtml(d) {
  const c = d.conversation, p = projectOf(c.project);
  const meta = [p?.name, c.host && `${_t(`在`)} ${hostOf(c.host)?.name ?? _t('远程机器')} ${_t(`上`)}`, c.name, c.cli !== 'claude' ? modelName(c.cli) : d.model?.replace(/^claude-/, ''), c.feishu && `${_t(`飞书分身：`)}${c.feishu}`].filter(Boolean).map(esc).join('　');
  // 以前存的标题截过（带「…」）：用第一句话写全
  const first = d.messages.find(m => m.role === 'user')?.text.split('\n')[0];
  const title = c.title.endsWith('…') && first?.startsWith(c.title.slice(0, -1)) ? first : c.title;
  const parent = c.parent && convOf(c.parent);
  if (parent) return personHead(c, parent, d);
  // 标题在标签页上、各人的状态在左栏：页面顶上不再重复，只留要操作的（交接到别的机器时的条）
  void title; void meta;
  return handoffBar(c, p);
}

const cliOf = m => m.id.split('@')[0];
const modelName = cli => S.models.find(m => cliOf(m) === cli)?.name ?? {claude: 'Claude Code', codex: 'Codex', agy: 'Gemini（Antigravity）', gemini: 'Gemini CLI', kimi: 'Kimi', 'cursor-agent': 'Cursor Agent'}[cli] ?? cli;
const hostOf = id => S.hosts.find(h => h.id === id);
// 某个项目能用的模型：本机项目用本机的，远程项目用那台机器的
// 真发一句话试过、回不上来的模型不显示（没登录、额度用完、中转成了别家模型…）
const usable = m => m.kind !== 'none' && m.works !== false;


// ---------- 「用哪个模型」：CLI + 型号 + 档位 + 机器，新任务和角色都用这一套 ----------
const modelOf = (cli, host) => S.models.find(m => cliOf(m) === cli && (m.host ?? null) === (host ?? null));
// 型号的显示名：列表里有就用列表的；claude-fable-5-2 这种自己填的完整型号转成「Fable 5.2」
const prettyModel = id => {
  const m = /^claude-(opus|sonnet|haiku|fable)-(\d+)(?:-(\d{1,2}))?$/.exec(id ?? '');
  if (/^(opus|sonnet|haiku|fable)$/.test(id ?? '')) return id[0].toUpperCase() + id.slice(1);
  return m ? `${m[1][0].toUpperCase()}${m[1].slice(1)} ${m[2]}${m[3] ? '.' + m[3] : ''}` : id;
};
// 列表里找这个型号；老设置里存的是别名（opus），对到同一系列最新的那个
const findVariant = (variants, id) => id && (variants.find(x => x.id === id) ?? variants.find(x => x.id.includes(`-${id}-`)));
const variantName = (s) => findVariant(modelOf(s.cli, s.host)?.variants ?? [], s.model)?.name || prettyModel(s.model);
// 老数据里角色的模型只存了名字（"codex"），统一成 {cli}
const normCatalog = c => ({...c, roles: (c?.roles ?? []).map(r => ({...r, models: (r.models ?? []).map(m => typeof m === 'string' ? {cli: m} : m)}))});
const specLabel = s => [modelName(s.cli), s.model && variantName(s), s.effort, s.host && (hostOf(s.host)?.name ?? s.host)].filter(Boolean).join(' · ');

// ---------- 选模型：一个胶囊「Opus 5.5 高」，点开是一张小卡片：大字档位 + 滑块，点型号名换模型 ----------
const EFFORT_CN = {none: _t('不思考'), low: _t('低'), medium: _t('中'), high: _t('高'), xhigh: _t('很高'), max: _t('最高'), ultra: _t('全力')};
const effortCN = e => EFFORT_CN[e] ?? e;

// ---------- 后台帮忙的小模型：语音用哪个、各个用处用了多少 ----------
const HELPS = {voice: _t('语音输入'), prompt: _t('写成专业 prompt'), doing: _t('任务进展'), translate: _t('翻译'), reception: _t('接待')};
const loadHelpers = () => invoke('helpers', {id: S.sel && S.sel !== 'new' ? S.sel : ''}).then(h => { S.helpers = h; if (S.pop?.kind === 'models') renderPop(); if (pk) renderPick(); }).catch(() => {});
const helpUsed = (what, k) => (S.helpers?.used ?? []).filter(u => u.what === what).reduce((n, u) => n + u[k].input + u[k].output, 0);
function helpersHtml() {
  const h = S.helpers; if (!h?.voice) return '';
  const names = what => [...new Set(h.used.filter(u => u.what === what).map(u => prettyModel(u.model || modelName(u.cli))))].join(_t('、'));
  const row = what => `<div class="hrow"><b>${HELPS[what]}</b><span class="hm">${what === 'voice' ? pill(h.voice, 'voice') : esc(names(what))}</span><span class="ht">${tok(helpUsed(what, 'today'))}</span><span class="ht">${tok(helpUsed(what, 'all'))}</span></div>`;
  const rest = Object.keys(HELPS).filter(k => k !== 'voice' && helpUsed(k, 'all'));
  return `<div class="helps"><div class="hrow head"><span>${_t('后台小模型')}${qm(_t('语音改错字、写任务进展这些小事用的模型。语音默认跟任务的主 agent 用同一家，点模型名可以换；写 prompt、任务进展也跟主 agent，翻译在任务的「转翻译」里换'))}</span><span class="hm"></span><span class="ht">${_t('今天')}</span><span class="ht">${_t('近 14 天')}</span></div>${['voice', ...rest].map(row).join('')}</div>`;
}
// 点任务的模型时，下面写一行语音用的是哪个
const voiceFoot = () => S.helpers?.voice ? `<div class="pk-foot"><span>${_t('语音输入用')}</span><button class="link keep" data-pk-voice>${esc(shortSpec(S.helpers.voice))}</button><span>${_t('今天')} ${tok(helpUsed('voice', 'today'))} token</span></div>` : '';

// 这个用法现在的型号、能选的档位、生效的档位（没选就是 CLI 自己的默认）
function specInfo(s) {
  const m = modelOf(s.cli, s.host), variants = m?.variants ?? [];
  // 记着的型号对不上任何一个（比如只记了个「Gemini」）：按这家自己的默认型号显示，别只写厂商名
  let vid = s.model ?? m?.default_variant ?? null;
  if (s.model && variants.length && !findVariant(variants, s.model) && m?.default_variant && (s.model === modelName(s.cli) || !/[-\d]/.test(s.model))) vid = m.default_variant;
  const v = findVariant(variants, vid);
  // 自己填的型号不在列表里：档位按同一个 CLI 的第一项来
  const efforts = v?.efforts ?? (vid && variants[0]?.efforts) ?? (variants.length === 1 ? variants[0].efforts : []);
  const eff = s.effort ?? m?.default_effort ?? null;
  // Gemini 的型号名前面不再写「Gemini」（跟 Claude 只写「Opus 5.5」一样；是哪家看图标和分组）
  const name = ((v?.id ? v.name : null) || (vid ? prettyModel(vid) : modelName(s.cli))).replace(/^Gemini\s+(?=\S)/, s.cli === 'agy' && (v?.id || vid) ? '' : 'Gemini ');
  return {variants, efforts, eff, name};
}
// 「Opus 5.5 高」：只写模型和档位，不写厂商、CLI 名
function shortSpec(s) {
  const {eff, name} = specInfo(s);
  return eff ? `${name} ${effortCN(eff)}` : name;
}
// CLI 自己换了型号（安全检查拦下来那种）：胶囊写现在真用的那个，输入框上面说清楚从哪换到哪、怎么换回
const swapOf = id => { const d = S.detail; return d?.swap && d.conversation?.id === id && S.swapBack?.[id] !== d.swap.at ? d.swap : null; };
function swapHtml(d) {
  const id = d.conversation.id, w = swapOf(id); if (!w || S.swapHide?.[id] === w.at) return '';
  const [a, b] = [prettyModel(w.from), prettyModel(w.to)];
  return `<div class="swapbar">${icon('shield')}<span>${_t('{0} 的安全检查拦了一下，已自动换成 {1} 接着回答', esc(a), esc(b))}${w.auto ? _t('，这轮结束后自动换回') : ''}</span>${d.conversation.terminal ? `<button class="icon-btn" data-swap-back="${esc(id)}" aria-label="${_t('换回 {0}', esc(a))}" data-tip="${_t('换回 {0}', esc(a))}" data-tip-sub="${_t('等它停下来就换；再次被拦会再换过来')}">${icon('reset')}</button>` : ''}<button class="icon-btn" data-swap-hide="${esc(id)}" aria-label="${_t('知道了')}" data-tip="${_t('知道了')}">${icon('x')}</button></div>`;
}
// 哪个任务被换了型号都提醒一声；反复被拦、不再自动换回的，点进去自己定
T.event.listen('model-swapped', ({payload: p}) => {
  const c = convOf(p.id); lastDetail = ''; if (S.sel === p.id) refreshDetail();
  const what = _t('「{0}」被安全检查换成了 {1}', niceTitle(c?.title ?? '').slice(0, 24), prettyModel(p.to));
  toastAct(what + (p.auto ? _t('，这轮结束后自动换回') : _t('，已连续几次，不再自动换回')), _t('去看看'), () => goTask(p.id), 'attn');
});
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-swap-back],[data-swap-hide]'), w = S.detail?.swap; if (!b || !w) return;
  const id = b.dataset.swapBack ?? b.dataset.swapHide, paint = () => { if (S.detail?.conversation?.id !== id) return; setHtml($('#swapbar'), swapHtml(S.detail)); setHtml($('#tpick'), pill(taskSpec(S.detail.conversation), 'task:' + id)); };
  if (b.dataset.swapHide) { (S.swapHide ??= {})[id] = w.at; return paint(); }
  try { const note = await invoke('model_swap_back', {id}); (S.swapBack ??= {})[id] = w.at; toast(_t(note)); paint(); } catch (err) { toast(_t(String(err)), true); }
});
function pill(s, key) {
  const {eff, name: set} = specInfo(s), swap = key.startsWith('task:') ? swapOf(key.slice(5)) : null, name = swap ? prettyModel(swap.to) : set;
  const host = s.host && (hostOf(s.host)?.name ?? s.host);
  return `<button class="mpill${swap ? ' swapped' : ''}" data-pick="${key}"${swap ? ` data-tip="${_t('你选的是 {0}，现在由 {1} 回答', esc(set), esc(name))}"` : ''}>${host ? `<span class="mh">${esc(host)}</span>` : ''}${esc(name)}${eff ? `<em>${esc(effortCN(eff))}</em>` : ''}${S.ultra?.[ultraId(key)] && canUltra(s) ? '<em>Ultracode</em>' : ''}</button>`;
}
// ---------- 权限模式（只有 Claude Code 和 Codex 有）、子任务一律用的模型 ----------
const PERMS = [
  ['auto', _t('自动'), _t('安全的直接做，有风险的才问你')],
  ['manual', _t('先问我'), _t('改文件、跑命令前都先问')],
  ['acceptEdits', _t('自动改文件'), _t('改文件不问，跑命令还是先问'), ['claude', 'agy']],
  ['plan', _t('只出方案'), _t('只看不改，先给方案')],
  ['bypassPermissions', _t('全放开'), _t('什么都不问，直接做（小心）')],
];
function permPill(id, cli) {
  if (!['claude', 'codex', 'agy'].includes(cli)) return '';
  const p = PERMS.find(x => x[0] === (S.perm[id] ?? (cli === 'agy' ? 'bypassPermissions' : 'auto')));
  return `<button class="mpill perm${p[0] === 'bypassPermissions' ? ' warn' : ''}" data-perm="${id}" data-cli="${cli}${_t(`" data-tip="权限模式">`)}${icon('shield-check')}<span class="val">${p[1]}</span></button>`;
}
function permMenu(btn) {
  document.querySelector('.menu')?.remove();
  const id = btn.dataset.perm, cur = S.perm[id] ?? (btn.dataset.cli === 'agy' ? 'bypassPermissions' : 'auto');
  const m = Object.assign(document.createElement('div'), {className: 'menu permmenu'});
  m.innerHTML = PERMS.filter(x => !x[3] || x[3].includes(btn.dataset.cli)).map(x => `<button data-perm-set="${x[0]}" data-perm-id="${id}" class="${x[0] === cur ? 'on' : ''}"><b>${x[1]}</b><span>${x[2]}</span></button>`).join('')
    + (id === 'new' ? '' : _t('<div class="mnote">正在跑的任务：下次接着跑时生效；现在就要换，在终端里按 Shift+Tab</div>'));
  const r = btn.getBoundingClientRect();
  m.style.left = r.left + 'px'; m.style.bottom = (innerHeight - r.top + 6) + 'px';
  document.body.append(m);
}
// 交叉评审用哪个模型：默认用和被审的不一样的工具；选了就一律用选的
function revPill(id) {
  if (S.revOff?.[id]) return `<button class="mpill kid off" data-rev-on="${id}${_t(`" data-tip="点一下打开：改动较大时自动交给另一个模型审，小改动不审">`)}${icon('clipboard-check')}<span class="pre">${_t(`交叉评审：`)}</span><span class="val">${_t('关')}</span></button>`;
  const s = S.revSpec[id];
  if (!s?.forced) return `<button class="mpill kid ${S.revOff?.[id] === false ? 'on' : ''}" data-pick="rev:${id}${_t(`" data-tip="每个大模块做完，主 agent 会让这个模型交叉评审">`)}${icon('clipboard-check')}<span class="pre">${_t(`交叉评审：`)}</span><span class="val">${_t('另一个模型')}</span></button>`;
  const {eff, name} = specInfo(s);
  return `<span class="kidwrap"><button class="mpill kid on" data-pick="rev:${id}${_t(`" data-tip="交叉评审一律用这个">`)}${icon('clipboard-check')}<span class="pre">${_t(`交叉评审：`)}</span><span class="val">${esc(name)}${eff ? `<em>${esc(effortCN(eff))}</em>` : ''}</span></button><button class="kidreset" data-rev-reset="${id}${_t(`" data-tip="改回默认：用和被审的不一样的模型">`)}${icon('x')}</button></span>`;
}
// 输入框发给谁：默认主 agent；派出去的人正在做的活，可以直接发给他（主 agent 不用再转一遍，省一轮）
S.sendTo = {};
const liveKids = id => kidsOf(id).filter(k => k.terminal && !k.archived);
function sendTarget(id) {
  const k = S.sendTo[id] && convOf(S.sendTo[id]);
  if (!k || !k.terminal || k.parent !== id) { delete S.sendTo[id]; return null; }
  return k;
}
function tgtPill(id) {
  const kids = liveKids(id); if (!kids.length) return '';
  const k = sendTarget(id);
  return `<button class="mpill kid ${k ? 'on' : ''}" data-tgt-menu="${id}" data-tip="${_t('输入框里的话发给谁：直接发给正在做这件事的人，主 agent 不用再转一遍')}">${icon('at-sign')}<span class="pre">${_t('发给：')}</span><span class="val">${k ? esc(k.role || _t('子任务')) : _t('主 agent')}</span></button>`;
}
// 暂存：写了一半的话先放一边（⌘S 或点「暂存」），输入框空出来说别的；之后点「暂存」挑一条取回。每个任务各存各的，存在本机，重开 ADE 也在
const stashAll = () => savedMap('stash');
const stashList = id => stashAll()[id] ?? [];
function setStash(id, list) {
  const all = stashAll();
  if (list.length) all[id] = list.slice(0, 20); else delete all[id];
  localStorage.setItem('stash', JSON.stringify(all));
  setHtml($('#stashpick'), stashBtn(id));
  syncStash();
}
// 「暂存」：框里没字、也没存过东西时不出现；写了字（或者有存着的可以取回）才出现，挨着发送按钮
function syncStash() {
  const sp = $('#stashpick'), ta = $('#reply'); if (!sp || !ta) return;
  const id = $('#resume')?.dataset.key;
  sp.hidden = !ta.value.trim() && !(id && stashList(id).length);
}
function stashBtn(id) {
  const n = stashList(id).length;
  return `<button class="mpill stashbtn${n ? ' has' : ''}" data-stash="${esc(id)}" data-tip="${n ? _t('暂存了的话：点开取回') : _t('把输入框里的话先存起来，空出来说别的')}" data-tip-sub="⌘S">${icon('archive')}<span><span class="lbl">${_t('暂存')}</span>${n ? ` ${n}` : ''}</span></button>`;
}
function stashNow(id) {
  const ta = $('#reply'); if (!ta?.value.trim()) return false;
  setStash(id, [{text: ta.value, at: Date.now()}, ...stashList(id)]);
  ta.value = ''; ta.dispatchEvent(new Event('input', {bubbles: true})); ta.focus();
  toast(_t('暂存了，点输入框下面的「暂存」取回'));
  return true;
}
function stashMenu(el, id) {
  document.querySelector('.menu')?.remove();
  const r = el.getBoundingClientRect(), list = stashList(id), ta = $('#reply'), has = !!ta?.value.trim();
  const m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu stashmenu'});
  m.innerHTML = `<button data-stash-now ${has ? '' : 'disabled'}>${icon('archive')}${_t('暂存输入框里的话')}<span class="msub">⌘S</span></button>`
    + (list.length ? `<div class="msep"></div><div class="mhead">${_t('点一条放回输入框')}${has ? _t('（输入框里的会先存起来）') : ''}</div>` : `<div class="mhead">${_t('还没有暂存的话')}</div>`)
    + list.map((x, i) => `<div class="srow"><button data-stash-take="${i}" data-tip="${esc(x.text.slice(0, 300))}"><span class="stext">${esc(x.text.replace(/\s+/g, ' ').slice(0, 40))}</span><span class="msub">${when(x.at)}</span></button><button class="sdel" data-stash-del="${i}" data-tip="${_t('删掉')}">${icon('x')}</button></div>`).join('');
  document.body.append(m);
  m.style.left = Math.max(8, Math.min(r.right - m.offsetWidth, innerWidth - m.offsetWidth - 8)) + 'px';
  m.style.top = Math.max(8, r.top - m.offsetHeight - 6) + 'px';
  m.addEventListener('click', e => {
    const b = e.target.closest('button'); if (!b || b.disabled) return;
    e.stopPropagation();
    const cur = stashList(id);
    if ('stashNow' in b.dataset) { m.remove(); return stashNow(id); }
    if (b.dataset.stashDel != null) { cur.splice(+b.dataset.stashDel, 1); setStash(id, cur); m.remove(); if (cur.length) stashMenu($('#stashpick button') ?? el, id); return; }
    if (b.dataset.stashTake != null) {
      m.remove();
      const [x] = cur.splice(+b.dataset.stashTake, 1); if (!x) return;
      // 输入框里有字：先把它存起来，再放回选的那条（两条互换，谁都不丢）
      if (ta?.value.trim()) cur.unshift({text: ta.value, at: Date.now()});
      setStash(id, cur);
      if (ta) { ta.value = x.text; ta.dispatchEvent(new Event('input', {bubbles: true})); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
    }
  });
  setTimeout(() => addEventListener('click', ev => { if (!m.contains(ev.target)) m.remove(); }, {once: true}), 0);
}
function tgtMenu(el, id) {
  document.querySelector('.menu')?.remove();
  const r = el.getBoundingClientRect(), cur = sendTarget(id)?.id ?? '';
  const opts = [['', _t('主 agent'), _t('它来决定怎么做、派给谁')], ...liveKids(id).map(k => [k.id, k.role || _t('子任务'), subTitle(k)])];
  const m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu'});
  m.innerHTML = `<div class="mhead">${_t('输入框里的话发给')}</div>` + opts.map(([v, n, sub]) => `<button data-tgt="${v}" class="${v === cur ? 'on' : ''}"><b>${esc(n)}</b> <span class="msub">${esc(sub.slice(0, 24))}</span>${v === cur ? icon('check') : ''}</button>`).join('');
  document.body.append(m);
  m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)) + 'px';
  m.style.top = Math.max(8, r.top - m.offsetHeight - 6) + 'px';
  m.addEventListener('click', e => {
    const b = e.target.closest('[data-tgt]'); if (!b) return;
    m.remove();
    if (b.dataset.tgt) S.sendTo[id] = b.dataset.tgt; else delete S.sendTo[id];
    setHtml($('#tgtpick'), tgtPill(id));
    const ta = $('#reply'); if (ta) { ta.placeholder = sendTarget(id) ? `${_t('直接跟「')}${sendTarget(id).role || _t('子任务')}${_t('」说…（回车发送）')}` : _t('接着跟它说…（回车发送，Shift+回车换行）'); ta.focus(); }
  });
  setTimeout(() => addEventListener('click', ev => { if (!m.contains(ev.target)) m.remove(); }, {once: true}), 0);
}
// 任务底栏的「接待」：没开过点了就开一个；开过的点了进它的页面。本机还没装消息桥：点了说明怎么接上
function taskReceptPill(c) {
  if (c.host) return '';
  if (!S.bridge) return rcSetupPill(c.id);
  const r = (S.overview?.conversations ?? []).find(x => x.parent === c.id && x.role === '接待' && !x.archived);
  return r ? `<button class="mpill kid on" data-open-recept="${r.id}" data-tip="${_t('看接待收到的消息、改设置、停止')}">${icon('headset')}<span class="pre">${_t('接待：')}</span><span class="val">${esc(niceTitle(r.title))}</span></button>`
    : `<button class="mpill kid" data-recept-add="${c.id}" data-tip="${_t('开始接待：机器人收到、分到这个任务的消息，由它查完替你回复')}">${icon('headset')}<span class="pre">${_t('接待：')}</span><span class="val">${_t('不开')}</span></button>`;
}
document.addEventListener('click', e => { const b = e.target.closest?.('[data-open-recept]'); if (b) open(b.dataset.openRecept); });

function kidPill(id) {
  // 新任务一个 agent loop、不派角色：没派过人就不放「子任务用什么模型」（老任务派过的照旧能改）
  if (!kidsOf(id).length && !S.kidSpec?.[id]?.forced) return '';
  const s = S.kidSpec[id];
  if (!s?.forced) return `<button class="mpill kid" data-pick="kid:${id}${_t(`" data-tip="派出去的人用什么模型">`)}${icon('network')}<span class="pre">${_t(`子任务：`)}</span><span class="val">${_t('跟主 agent')}</span></button>`;
  const {eff, name} = specInfo(s);
  return `<span class="kidwrap"><button class="mpill kid on" data-pick="kid:${id}${_t(`" data-tip="派出去的人一律用这个">`)}${icon('network')}<span class="pre">${_t(`子任务：`)}</span><span class="val">${esc(name)}${eff ? `<em>${esc(effortCN(eff))}</em>` : ''}</span></button><button class="kidreset" data-kid-reset="${id}${_t(`" data-tip="改回跟主 agent">`)}${icon('x')}</button></span>`;
}
// ---------- 转翻译：我说的转成英文发出去，它说的转成中文给我看；两头各开各的，每个任务一份 ----------
S.tr = {};
const trRoot = id => convOf(id)?.parent || id;
const trConf = id => S.tr[trRoot(id)] ?? {};
const trOut = () => LANG === 'en' ? 'English' : '中文';
function trPill(id) {
  if (convOf(id)?.host) return '';
  const t = trConf(id), on = t.in || t.out;
  const now = [t.in && _t('我说的转英文'), t.out && _t('它说的转') + trOut()].filter(Boolean).join('，');
  return `<button class="mpill kid ${on ? 'on' : ''}" data-tr-menu="${esc(id)}" data-tip="${on ? now : _t('转翻译：没开')}">${icon('languages')}<span class="pre">${_t('转翻译：')}</span><span class="val">${on ? now : _t('关')}</span></button>`;
}
async function trSave(id, patch) {
  const k = trRoot(id), old = S.tr[k] ?? {};
  S.tr[k] = {...old, ...patch}; setHtml($('#trpill'), trPill(id));
  const {forced, ...spec} = S.tr[k].spec ?? {};
  try { S.tr[k] = await invoke('translate_set', {id, conf: {in: !!S.tr[k].in, out: !!S.tr[k].out, spec: S.tr[k].spec && forced !== false ? {...spec, host: null} : null}}); }
  catch (e) { S.tr[k] = old; toast(String(e)); }
  setHtml($('#trpill'), trPill(id));
  lastDetail = ''; refreshDetail();
}
function trMenu(el, id) {
  document.querySelector('.menu')?.remove();
  const r = el.getBoundingClientRect(), m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu trmenu'});
  const row = (k, name, sub) => `<button data-tr-on="${k}" role="switch" aria-checked="${!!trConf(id)[k]}" class="${trConf(id)[k] ? 'on' : ''}"><span class="trn"><b>${name}</b><em>${sub}</em></span><i class="trsw"></i></button>`;
  const draw = () => {
    const t = trConf(id);
    m.innerHTML = `<div class="mhead">${_t('转翻译')}</div>${row('in', _t('我说的转英文'), _t('你照常打中文，发给它的是英文'))}${row('out', _t('它说的转') + trOut(), _t('点消息上的翻译图标能看原文'))}<div class="msep"></div>
      <button data-tr-model><span class="trn"><b>${_t('用哪个模型翻')}</b><em>${t.spec && t.spec.forced !== false ? esc(shortSpec(t.spec)) : _t('自动：剩得最多那家的小模型，最快')}</em></span>${icon('right')}</button>`;
    m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)) + 'px';
    m.style.top = Math.max(8, r.top - m.offsetHeight - 6) + 'px';
  };
  document.body.append(m); draw();
  m.addEventListener('click', e => {
    const b = e.target.closest('button'); if (!b) return;
    e.stopPropagation();
    if (b.dataset.trOn) { trSave(id, {[b.dataset.trOn]: !trConf(id)[b.dataset.trOn]}); draw(); return; }
    m.remove(); openPick('trn:' + trRoot(id), $('#trpill button') ?? el);
  });
  setTimeout(() => { const off = ev => { if (m.contains(ev.target)) return; m.remove(); removeEventListener('click', off); }; addEventListener('click', off); }, 0);
}
document.addEventListener('click', e => {
  const x = e.target.closest?.('[data-trn-reset]'); if (x) { closePick(); trSave(x.dataset.trnReset, {spec: null}); }
});
// 要发的话先翻成英文；没开、本来就是英文、是命令的原样发。按发的先后排队，前一句没翻完后一句不会抢先
async function trSend(id, text) {
  if (!trConf(id).in || !/[\u3400-\u9fff]/.test(text) || /^\s*!/.test(text) || isSlash(text)) return text;
  const q = S.trQ ??= {}, go = () => invoke('translate_in', {id, text});
  return q[id] = (q[id] ?? Promise.resolve()).then(go, go);
}
async function loadTaskOpts(c) {
  loadSlash(c.cli, c.cwd);
  loadPrefs(c.id);
}

// 任务自己的模型（左下角那个胶囊改的就是它）
function taskSpec(c) {
  return S.taskSpec[c.id] ??= {cli: c.cli || 'claude', model: c.model ?? null, effort: c.effort ?? null, host: c.host ?? null};
}
function specTarget(key) {
  if (key === 'coord') { if (S.coord && coordNow() !== S.coord) S.coord = {...coordNow()}; return S.coord; }
  // 子任务一律用的模型：第一次点开从主 agent 的模型起步
  if (key.startsWith('rev:')) { const id = key.slice(4), c = convOf(id); return S.revSpec[id] ??= {...reviewDefault(c?.cli ?? 'claude')}; }
  if (key.startsWith('kid:')) { const id = key.slice(4), c = convOf(id); return S.kidSpec[id] ??= c ? {cli: c.cli, model: c.model ?? null, effort: c.effort ?? null, host: null} : {cli: 'claude', model: null, effort: null, host: null}; }
  if (key.startsWith('trn:')) { const t = S.tr[key.slice(4)] ??= {}; return t.spec ??= {cli: 'claude', model: 'haiku', effort: null, host: null, forced: false}; }
  if (key.startsWith('rc:')) { const id = key.slice(3), s = rcInfos.get(id)?.spec; return S.rcSpec[id] ??= s && {...s}; }
  if (key === 'review') return S.review?.spec;
  if (key === 'voice') return S.helpers?.voice;
  if (key.startsWith('task:')) return S.taskSpec[key.slice(5)];
  if (key.startsWith('role:')) return S.editRole?.models[+key.slice(5)];
}

let pk = null;   // {key, anchor, view: 'effort' | 'models'}
function openPick(key, anchor) {
  if (pk?.key === key) return closePick();
  if (key.startsWith('role:')) syncRoleForm();
  pk = {key, anchor, view: 'effort'};
  renderPick();
  if (key === 'coord' || key.startsWith('task:')) loadHelpers();
}
function closePick() { if (pk?.key.startsWith('rc:')) delete S.rcSpec[pk.key.slice(3)]; pk = null; $('#pick').hidden = true; }
function renderPick() {
  const el = $('#pick'), s = pk && specTarget(pk.key);
  if (!s) return closePick();
  // 开着的时候会被后台的同步反复重画：没变就不动，变了也留住滚到哪
  const html = (pk.view === 'models' ? pickModels(s) : pickEffort(s))
    + (pk.key.startsWith('rev:') ? `<div class="pk-foot"><button class="link" data-rev-off="${pk.key.slice(4)}${_t(`">不交叉评审`)}</button><span>${_t(`改动较大时也不再自动审`)}</span></div>` : '')
    + (pk.key.startsWith('trn:') && s.forced !== false ? `<div class="pk-foot"><button class="link keep" data-trn-reset="${pk.key.slice(4)}">${_t('改回自动')}</button><span>${_t('用剩得最多那家的小模型，最快')}</span></div>` : '')
    + (pk.key.startsWith('rc:') ? `<div class="pk-foot">${s.own ? `<button class="link keep" data-rc-model-reset="${esc(pk.key.slice(3))}">${_t('改回跟主任务')}</button>` : ''}<span>${_t('下一条消息开始用')}</span></div>` : '')
    + (pk.key === 'voice' ? `<div class="pk-foot">${S.helpers.chosen ? `<button class="link keep" data-voice-reset>${_t('改回跟主 agent')}</button>` : ''}<span>${S.helpers.chosen ? '' : _t('跟主 agent 用同一家')}</span></div>` : '')
    + (pk.view === 'effort' && (pk.key === 'coord' || pk.key.startsWith('task:')) ? voiceFoot() : '')
    // 工具条上只有图标，改回默认放在这里
    + (s.forced && /^(kid|rev):/.test(pk.key) ? `<div class="pk-foot"><button class="link keep" data-${pk.key.slice(0, 3)}-reset="${pk.key.slice(4)}">${pk.key.startsWith('kid:') ? _t('改回跟主 agent') : _t('改回默认')}</button><span>${pk.key.startsWith('kid:') ? _t('派出去的人跟主 agent 用一样的模型') : _t('用和被审的不一样的模型')}</span></div>` : '');
  setHtml(el, html);
  el.hidden = false;
  // 贴着胶囊放：下面放得下放下面，放不下放上面
  const a = (pk.anchor.isConnected ? pk.anchor : $(`[data-pick="${pk.key}"]`) ?? pk.anchor).getBoundingClientRect();
  const w = el.offsetWidth, h = el.offsetHeight;
  el.style.left = Math.max(8, Math.min(a.left, innerWidth - w - 8)) + 'px';
  el.style.top = (a.bottom + 8 + h < innerHeight ? a.bottom + 8 : Math.max(8, a.top - h - 8)) + 'px';
}
function pickEffort(s) {
  const {efforts, eff, name} = specInfo(s);
  const i = efforts.indexOf(eff), n = efforts.length;
  const frac = n > 1 && i >= 0 ? i / (n - 1) : 0;
  return `<div class="pk-head"><span></span>
      <div class="pk-title"><b>${eff ? esc(effortCN(eff)) + (EFFORT_CN[eff] && effortCN(eff).toLowerCase() !== eff ? `<small>${esc(eff)}</small>` : '') : _t('默认')}</b><button class="pk-model" data-pk-view="models">${esc(name)}${icon('right')}</button></div>
      <button class="icon-btn" data-pk-reset data-tip="${_t(`恢复默认`)}">${icon('reset')}</button></div>
    ${n > 1 ? `<div class="pk-slider ${i < 0 ? 'unset' : ''}" data-pk-slider style="--p:${frac}">
        <i class="fill"></i>${efforts.map((e, j) => `<span class="dot ${j <= i ? 'on' : ''}" style="--x:${j / (n - 1)}"></span>`).join('')}<i class="knob"></i></div>
      <div class="pk-ticks">${efforts.map((e, j) => `<span class="${j === i ? 'on' : ''}" style="--x:${j / (n - 1)}" data-tip="${esc(e)}">${esc(effortCN(e))}</span>`).join('')}</div>`
      : `<div class="pk-none">${_t(`这个模型不分档位`)}</div>`}${ultraRow(s)}`;
}
// Claude 的 Ultracode：跟档位分开的开关，只管这一个任务（派出去的人、评审、翻译这些不需要）
const ultraId = key => key === 'coord' ? 'new' : key.startsWith('task:') ? key.slice(5) : null;
const canUltra = s => s?.cli === 'claude' && specInfo(s).efforts.includes('xhigh');
function ultraRow(s) {
  const id = ultraId(pk.key); if (!id || !canUltra(s)) return '';
  const on = !!S.ultra?.[id];
  return `<button class="pk-ultra ${on ? 'on' : ''}" role="switch" aria-checked="${on}" data-pk-ultra="${esc(id)}"><span class="trn"><b>Ultracode</b><em>${_t('每件事都可以拆成多个 agent 一起做，做得更细，也更费额度')}</em></span><i class="trsw"></i></button>`;
}
function setUltra(id, on) {
  const old = !!S.ultra?.[id]; (S.ultra ??= {})[id] = on;
  document.querySelectorAll(`[data-pick="${pk.key}"]`).forEach(b => { b.outerHTML = pill(specTarget(pk.key), pk.key); });
  renderPick();
  if (id !== 'new') invoke('set_task_ultra', {id, on}).then(toast).catch(e => { S.ultra[id] = old; toast(String(e)); if (pk) renderPick(); });
}
function pickModels(s) {
  const machines = [['', _t('本机')], ...S.hosts.map(h => [h.id, h.name])];
  const inTask = pk.key.startsWith('task:');
  // 本机的主任务也能选别家：选了就走交接（开新任务接着做），不是当场换
  const tc = inTask ? convOf(pk.key.slice(5)) : null, canSwitch = tc && !tc.parent && !tc.host;
  const inRc = pk.key.startsWith('rc:');   // 接待回消息只能用 Claude
  const inVoice = pk.key === 'voice', only = c => !inVoice || ['claude', 'codex', 'agy'].includes(c);   // 语音要一直开着，这三家才行
  const clis = inRc || (inTask && !canSwitch) ? [s.cli] : [...new Set(S.models.filter(m => usable(m) && (m.host ?? '') === (s.host ?? '')).map(cliOf))].filter(only);
  const cur = specInfo(s);
  const rows = clis.map(cli => {
    const vs = modelOf(cli, s.host)?.variants?.filter(v => v.id) ?? [];
    const list = vs.length ? vs : [{id: '', name: _t('默认')}];
    // 自己填过、不在列表里的型号也列出来
    const custom = s.cli === cli && s.model && !findVariant(vs, s.model) ? [{id: s.model, name: prettyModel(s.model)}] : [];
    const isOn = v => s.cli === cli && ((s.model ?? '') === v.id || findVariant(vs, s.model)?.id === v.id || (!s.model && v.name === cur.name));
    // 检测时这个型号回不上来（套餐里没有、下线了）：收进「用不了的」，点开才看见、也选不了；正在用的那个照样显示
    const okList = [...list, ...custom].filter(v => v.works !== false || isOn(v)), badList = list.filter(v => v.works === false && !isOn(v));
    const open = pk.showBad?.has(cli);
    return `<div class="pk-group">${esc(modelName(cli))}</div>` + okList.map(v => {
      const on = isOn(v);
      return `<button class="pk-row ${on ? 'on' : ''}" data-pk-model="${esc(cli)}|${esc(v.id)}">${esc(v.name || v.id)}${v.works === false ? `<span class="pk-bad">${_t('用不了')}</span>` : ''}${on ? icon('check') : ''}</button>`;
    }).join('') + (badList.length ? `<button class="pk-row more" data-pk-bad="${esc(cli)}">${_t('用不了的')} ${badList.length} ${_t('个')} ${icon(open ? 'up' : 'down')}</button>`
      + (open ? badList.map(v => `<div class="pk-row off" data-tip="${esc(v.fail || '')}">${esc(v.name || v.id)}<span class="pk-bad">${esc((v.fail || _t('没回复')).slice(0, 24))}</span></div>`).join('') : '') : '') + (pk.custom === cli
      ? `<div class="pk-custom"><input id="pkcustom" data-cli="${esc(cli)}${_t(`" placeholder="填完整型号，比如 claude-fable-5-2" autocomplete="off" spellcheck="false">`)}</div>`
      : `<button class="pk-row more" data-pk-custom="${esc(cli)}${_t(`">其他型号…`)}</button>`);
  }).join('');
  // 整家用不了的（检测没过）：收在最下面，点开看为什么，选不了
  const badClis = inRc || (inTask && !canSwitch) ? [] : S.models.filter(m => !usable(m) && m.kind !== 'none' && (m.host ?? '') === (s.host ?? '') && !clis.includes(cliOf(m)) && only(cliOf(m)));
  const badOpen = pk.showBad?.has('*');
  const badRows = badClis.length ? `<button class="pk-row more" data-pk-bad="*">${_t('用不了的')} ${badClis.length} ${_t('家')} ${icon(badOpen ? 'up' : 'down')}</button>`
    + (badOpen ? badClis.map(m => `<div class="pk-row off" data-tip="${esc(m.fail || '')}">${esc(m.name)}<span class="pk-bad">${esc((m.fail || _t('没回复')).slice(0, 24))}</span></div>`).join('') : '') : '';
  return `<div class="pk-head"><button class="icon-btn" data-pk-view="effort">${icon('left')}</button><b class="pk-h">${_t(`选模型`)}</b><span></span></div>
    ${inTask || inRc || inVoice ? '' : S.hosts.length ? `<div class="seg2 full pk-hosts">${machines.map(([id, nm]) => `<button class="${(s.host ?? '') === id ? 'on' : ''}" data-pk-host="${esc(id)}">${esc(nm)}</button>`).join('')}</div>` : ''}
    <div class="pk-list">${rows || _t('<div class="pk-none">这台机器上没有能用的模型</div>')}${badRows}</div>`;
}
// 改完：协调用的模型马上存，角色的等点保存；胶囊跟着变
function pickChanged() {
  if (pk.key === 'coord') {
    invoke('set_coordinator', {spec: S.coord}).catch(e => toast(String(e)));
    // 换了模型：权限胶囊跟着换（Gemini 默认是「全放开」，不能还显示「自动」）
    document.querySelectorAll('#ppick').forEach(pp => { if (pp.querySelector('[data-perm="new"]')) pp.innerHTML = permPill('new', S.coord.cli); });
  }
  // 交叉评审弹窗里选的模型：记成这个任务的评审模型，下次直接用
  if (pk.key === 'review' && S.review?.main) {
    const main = S.review.main, spec = {...S.review.spec, host: null};
    S.revSpec[main] = {...spec, forced: true};
    invoke('set_review_spec', {id: main, spec}).catch(e => toast(String(e)));
    document.querySelectorAll('#rvpick').forEach(el => { el.innerHTML = revPill(main); });
  }
  if (pk.key.startsWith('rev:')) {
    const id = pk.key.slice(4);
    S.revSpec[id].forced = true;
    const {forced, ...spec} = S.revSpec[id];
    invoke('set_review_spec', {id, spec: {...spec, host: null}}).catch(e => toast(String(e)));
    document.querySelectorAll('#rvpick').forEach(el => { el.innerHTML = revPill(id); });
    return renderPick();
  }
  if (pk.key === 'voice') {
    S.helpers.chosen = true;
    voiceSave({...S.helpers.voice, host: null});
  }
  if (pk.key.startsWith('trn:')) {
    const id = pk.key.slice(4);
    delete S.tr[id].spec.forced;
    trSave(id, {});
    return renderPick();
  }
  if (pk.key.startsWith('rc:')) {
    const id = pk.key.slice(3), s = S.rcSpec[id];
    s.own = !!(s.model || s.effort);
    rcSetModel(id, s);
    return renderPick();
  }
  if (pk.key.startsWith('kid:')) {
    const id = pk.key.slice(4);
    S.kidSpec[id].forced = true;
    const {forced, ...spec} = S.kidSpec[id];
    invoke('set_kid_spec', {id, spec: {...spec, host: null}}).catch(e => toast(String(e)));
    document.querySelectorAll('#kpick').forEach(el => { el.innerHTML = kidPill(id); });
    return renderPick();
  }
  if (pk.key.startsWith('task:')) {
    const s = specTarget(pk.key), id = pk.key.slice(5), c = convOf(id);
    // 选了型号（不是只调档位）：不再写 CLI 自己换成的那个
    if (swapOf(id) && ((c?.model ?? null) !== (s.model ?? null) || (c?.effort ?? null) === (s.effort ?? null))) { (S.swapBack ??= {})[id] = S.detail.swap.at; setHtml($('#swapbar'), swapHtml(S.detail)); }
    invoke('set_task_model', {id, model: s.model, effort: s.effort}).then(toast).catch(e => toast(String(e)));
  }
  document.querySelectorAll(`[data-pick="${pk.key}"]`).forEach(b => { b.outerHTML = pill(specTarget(pk.key), pk.key); });
  renderPick();
}
const voiceSave = spec => invoke('helper_choose', {spec}).catch(e => toast(String(e))).then(loadHelpers);
document.addEventListener('click', e => {
  if (e.target.closest?.('[data-voice-reset]')) { closePick(); voiceSave(null); return; }
  const b = e.target.closest?.('[data-pk-voice]'); if (b) { const a = pk?.anchor; e.stopPropagation(); closePick(); openPick('voice', a); }
}, true);
// 先照选的显示；没存上就说一声，再按存着的画回来
function rcSetModel(sub, s) {
  const info = rcInfos.get(sub), el = $(`#rc-head [data-pick="rc:${sub}"]`);
  if (info && s) info.spec = {...s};
  if (el && s) el.outerHTML = rcPill(sub, s);
  return invoke('reception_model', {sub, model: s?.model ?? null, effort: s?.effort ?? null}).catch(e => toast(String(e))).then(() => { const c = convOf(sub); if (c && S.sel === sub) renderReception(c); });
}
function setEffortAt(x) {
  const s = specTarget(pk.key), {efforts} = specInfo(s), r = $('#pick [data-pk-slider]').getBoundingClientRect();
  const j = Math.round(Math.min(1, Math.max(0, (x - r.left) / r.width)) * (efforts.length - 1));
  if (s.effort !== efforts[j]) { s.effort = efforts[j]; pickChanged(); }
}
// 自己填型号：一个词（字母、数字和 . _ : / - [ ]），回车生效
document.addEventListener('keydown', e => {
  if (e.target.id !== 'pkcustom' || e.key !== 'Enter' || composing(e)) return;
  e.preventDefault();
  const v = e.target.value.trim(), s = specTarget(pk.key);
  if (!/^[A-Za-z0-9._:\/\[\]-]{1,80}$/.test(v)) return toast(_t('型号只能是一个词，比如 claude-fable-5-2'));
  s.cli = e.target.dataset.cli; s.model = v; pk.custom = null; pk.view = 'effort';
  if (s.effort && !specInfo(s).efforts.includes(s.effort)) s.effort = null;
  pickChanged();
});
document.addEventListener('pointerdown', e => {
  const sl = e.target.closest('#pick [data-pk-slider], #pick .pk-ticks'); if (!sl) return;
  e.preventDefault(); setEffortAt(e.clientX);
  const move = ev => setEffortAt(ev.clientX);
  const up = () => { removeEventListener('pointermove', move); removeEventListener('pointerup', up); };
  addEventListener('pointermove', move); addEventListener('pointerup', up);
});
document.addEventListener('click', e => {
  const t = e.target.closest('[data-pick],[data-pk-view],[data-pk-reset],[data-pk-model],[data-pk-host],[data-pk-custom],[data-pk-bad],[data-pk-ultra]');
  if (!t) { if (pk && !e.target.closest('#pick')) closePick(); return; }
  const d = t.dataset;
  if (d.pick) { e.stopPropagation(); return openPick(d.pick, t); }
  if (!pk) return;
  const s = specTarget(pk.key);
  if (d.pkView) { pk.view = d.pkView; return renderPick(); }
  if (d.pkCustom) { pk.custom = d.pkCustom; renderPick(); return $('#pkcustom')?.focus(); }
  if (d.pkBad) { pk.showBad ??= new Set(); pk.showBad.has(d.pkBad) ? pk.showBad.delete(d.pkBad) : pk.showBad.add(d.pkBad); return renderPick(); }
  if (d.pkUltra) return setUltra(d.pkUltra, !S.ultra?.[d.pkUltra]);
  if ('pkReset' in d) { s.effort = null; return pickChanged(); }
  if ('pkHost' in d) {
    s.host = d.pkHost || null;
    if (!modelOf(s.cli, s.host)) s.cli = cliOf(S.models.find(m => usable(m) && (m.host ?? null) === s.host) ?? {id: 'claude'});
    s.model = null; s.effort = null; return pickChanged();
  }
  if (d.pkModel) {
    const [cli, id] = d.pkModel.split('|');
    const tc = pk.key.startsWith('task:') ? convOf(pk.key.slice(5)) : null;
    if (tc && cli !== tc.cli) {
      // 换厂商：各家的对话接不上，只能交接，先问一句
      const to = {cli, model: id || null, effort: null, host: null};
      closePick();
      return modal(`<h3>${_t(`换成`)} ${esc(modelName(cli))} ${_t(`接着做？`)}</h3>
        <p>${_t(`各家的对话记录接不上，所以是`)}<b>${_t(`交接`)}</b>：</p>
        <ul class="swlist"><li>${_t(`ADE 把最初的要求、最近的对话、派出去的人、代码现状写成交接说明`)}</li>
        <li>${_t(`用`)} ${esc(modelName(cli))} ${_t(`开一个新任务读交接、接着做（之前的细节它只知道交接里写的）`)}</li>
        <li>${_t(`派出去的人转到新任务下；这个任务停下、归档，对话都还在，随时能回来看`)}</li></ul>
        <div class="actions"><button class="ghost" data-close-modal>${_t(`先不换`)}</button><button class="primary" data-switch-go="${tc.id}" data-switch-spec="${esc(JSON.stringify(to))}${_t(`">换`)}</button></div>`);
    }
    s.cli = cli; s.model = id || null;
    const ok = specInfo(s).efforts;
    if (s.effort && !ok.includes(s.effort)) s.effort = null;
    pk.view = 'effort'; return pickChanged();
  }
}, true);

// ---------- 用量：顶上一个小表，显示最紧张的那个账号；点开看各账号 ----------
const maxUsed = () => Math.max(-1, ...(S.usage ?? []).flatMap(u => u.windows.map(w => w.used)));
const level = p => p >= 85 ? 'hot' : p >= 60 ? 'warm' : '';
// 顶上直接摆出各账号：标志 + 最紧的那个额度用了多少；点开看每个窗口和重置时间
// 各家标志直接内嵌 SVG（页面的安全策略不让加载 data: 图片）；跟着字色的部分（Cursor、Kimi）随文字颜色
const brand = cli => BRANDS[cli] ? BRANDS[cli].replace('<svg ', '<svg class="vlogo" ') : icon('cpu');
function hudButton() {
  const list = (S.usage ?? []).filter(u => u.windows.length);
  if (!list.length) return `<button class="tool hud" data-pop="usage" data-tip="${_t(`各账号用量`)}">${icon('gauge')}</button>`;
  return `<button class="tool hud" data-pop="usage">${list.map(u => {
    // 顶栏只看每周的（有好几个每周的，比如 Gemini / 其他模型，取最高的那个）；没有每周的才看别的
    const wk = u.windows.filter(w => /周|week/i.test(w.label));
    const top = (wk.length ? wk : u.windows).reduce((a, w) => w.used > a.used ? w : a);
    const tip = `${modelName(u.cli)}：${u.windows.map(w => `${w.label} ${Math.round(w.used)}%`).join('，')}`;
    return `<span class="hu ${level(top.used)}" data-tip="${esc(tip)}">${brand(u.cli)}<span>${Math.round(top.used)}%</span></span>`;
  }).join('')}</button>`;
}
function resetText(t) {
  if (!t) return '';
  // 真过了重置时间才写「已重置」（还剩几十秒时别提前说）
  if (t <= Date.now()) return _t('已重置');
  const mins = Math.max(1, Math.round((t - Date.now()) / 60000));
  if (mins < 60) return `${mins} ${_t(`分钟后重置`)}`;
  if (mins < 24 * 60) return `${Math.round(mins / 60)} ${_t(`小时后重置`)}`;
  const d = new Date(t);
  return `${_t(`周`)}${_t('日一二三四五六')[d.getDay()]} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')} ${_t(`重置`)}`;
}
// token 数：1.2M、345K
const tok = n => n >= 1e9 ? `${(n / 1e9).toFixed(1)}B` : n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}K` : String(n);
const tokSum = t => t.input + t.output + t.cache_read + t.cache_write;
// 用量弹窗顶上：在 ADE 里开的任务今天、全部用了多少 token，点进统计面板
function adeTokensHtml() {
  const a = S.stats; if (!a) return '';
  return `<button class="urow tk" data-pop="stats">${icon('chart')}<span class="tkl"><b>${_t(`YOLO ADE 里用掉的 token`)}</b><span class="sub">${_t(`今天`)} ${tok(tokSum(a.total.today))}　${_t(`近 14 天`)} ${tok(tokSum(a.total.d14))}　${_t(`全部`)} ${tok(tokSum(a.total.all))}</span></span>${icon('right')}</button>`;
}
// 折线、柱子的横轴写哪几格：钟点每 3 小时一个，30 天每 5 天一个，14 天每天一个
function axisLabel(at, i, n, r) {
  const d = new Date(at);
  if (r === 'today') return d.getHours() % 3 ? '' : `${d.getHours()}${_t('点')}`;
  return r === 'all' && i % 5 && i !== n - 1 ? '' : `${d.getMonth() + 1}-${d.getDate()}<em${d.getDay() % 6 ? '' : ' class="we"'}>${WD()[d.getDay()]}</em>`;
}
const slotName = (at, byHour) => { const d = new Date(at); return byHour ? `${d.getHours()} ${_t(`点`)}` : `${d.getMonth() + 1}-${d.getDate()} ${WD()[d.getDay()]}`; };
ICONS.commit = '<circle cx="12" cy="12" r="3.6"/><path d="M2.5 12h5.9M15.6 12h5.9"/>';
ICONS.minus = '<path d="M5 12h14"/>';
const num = v => v.toLocaleString('en-US');
// GitHub 上提交了几次、改了多少行：四个数、每天的柱子、一周里几点提交得多、各仓库。没装 gh 就不显示；没登录、没读成时说清楚
function githubHtml(g, r) {
  if (!g) return '';
  const why = g.err === 'login' ? _t('gh 还没登录：在终端运行 gh auth login，登录后这里会显示') : g.err ? `${_t('这次没读到，稍后会再试：')}${g.err}` : '';
  if (!g.at) return `<div class="card"><div class="empty sm">${why ? esc(why) : `${g.busy ? '<i class="spin"></i>' : ''}${_t('第一次要读最近 30 天的，大约一分钟')}`}</div></div>`;
  const t = g.total[r], rows = g.repos.map(([k, v]) => [k, v[r]]).filter(([, v]) => v.commits).sort((x, y) => y[1].commits - x[1].commits);
  const state = `<div class="sub gh-at">${g.busy ? `<i class="spin"></i>${_t('正在读取')}` : `${esc(g.login)} · ${when(g.at)}${_t('读取')}`}</div>`;
  const note = `<div class="sub snote">${why ? `${esc(why)}<br>` : ''}${_t('粗略统计：按你的 GitHub 账号算，每个仓库看最近更新的 20 个分支，不含合并提交；自动生成的文件也算在行数里。')}</div>`;
  const days = {today: 1, d14: 14, all: 30}[r], top = rows[0];
  const tile = (ic, cls, name, v, sub) => `<div class="kpi ${cls}"><span class="kl"><i class="kic">${icon(ic)}</i>${name}</span><b>${v}</b><span class="ks">${sub}</span></div>`;
  const tiles = `<div class="kpis4">${tile('commit', 'main', _t('提交次数'), num(t.commits), r === 'today' ? _t('昨天 {0} 次', num(g.days.at(-2)[1].commits)) : _t('平均每天 {0} 次', num(Math.round(t.commits / days))))}
    ${tile('plus', 'add', _t('新增行数'), '+' + num(t.add), t.commits ? _t('平均每次提交 {0} 行', num(Math.round(t.add / t.commits))) : '')}
    ${tile('minus', 'del', _t('删除行数'), '−' + num(t.del), t.add ? _t('是新增的 {0}%', Math.round(t.del / t.add * 100)) : '')}
    ${tile('folder', '', _t('提交过的仓库'), num(rows.length), top ? esc(`${top[0].split('/').pop()} ${_t('占')} ${Math.round(top[1].commits / t.commits * 100)}%`) : '')}</div>`;
  if (!rows.length) return `<div class="ghx">${tiles}<div class="card"><div class="empty sm">${_t('这段时间没有提交')}</div></div>${state}${note}</div>`;
  return `<div class="ghx">${tiles}<div class="gh-two">${ghTrend(g, r)}${r === 'today' ? '' : ghPunch(g.punch[r])}</div>${ghRepos(rows, r, g.at)}${state}${note}</div>`;
}
// 个别日子搬进来几十万行生成的文件，会把别的日子压成一条线：高得太多的截断，数字写在柱子上
function barTop(list) { const l = list.filter(Boolean).sort((a, b) => a - b), max = l.at(-1) ?? 1, p = l[Math.floor(l.length * .9)] ?? 1; return max > p * 2.5 ? p * 1.25 : max; }
// 上面是提交次数，下面是行数：新增往上、删除往下，用同一个刻度
function ghTrend(g, r) {
  const byHour = r === 'today', series = byHour ? g.hours : g.days.slice(r === 'd14' ? -14 : 0), v = series.map(x => x[1]);
  const most = Math.max(1, ...v.map(x => x.commits)), up = barTop(v.map(x => x.add)), down = barTop(v.map(x => x.del)), LINES = 130, px = LINES / (up + down);
  const peak = v.findIndex(x => x.commits === most), high = Math.max(...v.map(x => x.add));
  const bar = (k, n, h) => n ? `<i class="${k}" style="height:${h}"></i>` : '';
  const cols = series.map(([at, x], i) => `<div class="gt-c" data-tip="${esc(_t('{0}：{1} 次提交', slotName(at, byHour), num(x.commits)))}" data-tip-sub="+${num(x.add)}　−${num(x.del)}">
    <div class="gt-n">${i === peak ? `<em>${num(x.commits)}</em>` : ''}${bar('', x.commits, `${x.commits / most * 100}%`)}</div>
    <div class="gt-l" style="height:${Math.round(up * px)}px">${x.add && (x.add > up || x.add === high) ? `<em>${tok(x.add)}</em>` : ''}${bar(x.add > up ? 'add cut' : 'add', x.add, `${Math.min(1, x.add / up) * 100}%`)}</div>
    <div class="gt-l d" style="height:${Math.round(down * px)}px">${bar(x.del > down ? 'del cut' : 'del', x.del, `${Math.min(1, x.del / down) * 100}%`)}</div>
    <span class="gt-x">${axisLabel(at, i, series.length, r)}</span></div>`).join('');
  return `<div class="card"><div class="ctitle">${byHour ? _t('今天每小时') : r === 'd14' ? _t('最近 14 天（每天）') : _t('最近 30 天（每天）')}<span class="legend"><i class="n"></i>${_t('提交次数')}<i class="a"></i>${_t('新增行数')}<i class="d"></i>${_t('删除行数')}</span></div><div class="gt">${cols}</div></div>`;
}
// 一周里几点提交得多：颜色越深越多
function ghPunch(p) {
  const all = p.flat(), max = Math.max(1, ...all), at = all.indexOf(max), name = i => `${WD()[(Math.floor(i / 24) + 1) % 7]} ${i % 24} ${_t('点')}`;
  return `<div class="card"><div class="ctitle">${_t('提交时段')}<span class="cmax">${_t('最多：{0}', name(at))}</span></div><div class="gp">${p.map((row, d) => `<span>${WD()[(d + 1) % 7]}</span>${row.map((n, h) => `<i data-tip="${esc(_t('{0}：{1} 次提交', name(d * 24 + h), num(n)))}"${n ? ` style="--v:${Math.round(14 + (n / max) ** .8 * 86)}%"` : ''}></i>`).join('')}`).join('')}<span></span>${[0, 6, 12, 18].map(h => `<span class="gp-x">${h}${_t('点')}</span>`).join('')}</div></div>`;
}
const GH_TOP = 8;
function ghRepos(rows, r, at) {
  const most = rows[0][1].commits, more = rows.length - GH_TOP;
  const repo = ([k, v]) => {
    const key = 'g:' + k, open = S.statsOpen.get(key), [owner, name] = k.split('/');
    return `<details class="ghrepo" data-key="${esc(key)}"${open ? ' open' : ''}><summary class="ghr"><span class="sn">${icon('right')}<b>${esc(name)}</b><small>${esc(owner)}</small></span><span class="sbar"><i style="width:${(v.commits / most * 100).toFixed(1)}%"></i></span><b>${num(v.commits)}</b><i class="add">+${num(v.add)}</i><i class="del">−${num(v.del)}</i></summary>${open ? ghCommitsHtml(k, r, at) : ''}</details>`;
  };
  return `<div class="card gh"><div class="ctitle">${_t('按仓库')}<span class="cmax">${_t('点开看每次提交')}</span></div>
    <div class="ghr thead"><span class="sn">${_t('仓库')}</span><span></span><span>${_t('提交次数')}</span><span>${_t('新增行数')}</span><span>${_t('删除行数')}</span></div>
    ${rows.slice(0, S.ghAll ? undefined : GH_TOP).map(repo).join('')}${more > 0 ? `<button class="ghost sm gh-all" data-gh-all>${S.ghAll ? _t('收起') : _t('显示其余 {0} 个仓库', more)}</button>` : ''}</div>`;
}
// 展开一个仓库：每次提交的说明、时间、行数，点了在浏览器里看改动。GitHub 重新读过、换了时间范围就再取
const ghCommits = new Map();
function ghCommitsHtml(repo, r, at) {
  const key = repo + '|' + r, had = ghCommits.get(key), l = had?.list;
  if (had?.at !== at) {
    const shown = had?.shown ?? 100;   // 一个月上千次的仓库，一次全画出来会卡
    ghCommits.set(key, {at, list: l, shown});   // 新的取到之前先显示旧的
    invoke('github_commits', {repo, days: {today: 1, d14: 14, all: 30}[r], tzMs: -new Date().getTimezoneOffset() * 60000}).catch(() => l ?? []).then(list => { ghCommits.set(key, {at, list, shown: ghCommits.get(key).shown}); if (S.pop?.kind === 'stats') renderPop(); });
  }
  if (!l) return `<div class="ghcs"><div class="empty sm"><i class="spin"></i></div></div>`;
  const more = l.length - had.shown;
  return `<div class="ghcs">${l.slice(0, had.shown).map(c => `<button class="ghr ghc" data-gh-commit="${esc(`${repo}/commit/${c.oid}`)}" data-tip="${esc(c.title ?? '')}" data-tip-sub="${_t('点击在浏览器中查看改动')}"><span class="sn">${esc(c.title ?? c.oid.slice(0, 7))}</span><span class="sub">${esc(when(c.at))}</span><i class="add">${c.lines ? '+' + num(c.lines[0]) : ''}</i><i class="del">${c.lines ? '−' + num(c.lines[1]) : ''}</i></button>`).join('')}${more > 0 ? `<button class="ghost sm" data-gh-more="${esc(key)}">${_t('显示更多（还有 {0} 次）', num(more))}</button>` : ''}</div>`;
}
// 用量统计面板：顶上切 今天 / 近 14 天 / 全部，下面所有数字跟着变
const RANGES = [['today', _t('今天')], ['d14', _t('近 14 天')], ['all', _t('全部')]];
function statsRange() { try { const k = localStorage.getItem('statsRange'); return k === 'week' ? 'd14' : k || 'today'; } catch { return 'today'; } }
const PARTS = [['input', _t('输入')], ['output', _t('输出')], ['cache_write', _t('写缓存')], ['cache_read', _t('读缓存')]];
function statsHtml() {
  const a = S.stats, r = statsRange();
  const seg = `<div class="seg">${RANGES.map(([k, l]) => `<button class="${r === k ? 'on' : ''}" data-stats-range="${k}">${l}</button>`).join('')}</div>`;
  if (!a) return `<div class="pop-title">${_t(`用量统计`)}${seg}</div><div class="pop-body"><div class="empty"><i class="spin"></i>${_t(`在算…`)}</div></div>`;
  // 没装 gh 就没有第二个标签
  const code = a.github && localStorage.getItem('statsTab') === 'code';
  const tabs = a.github ? `<div class="seg2 gd-tabs">${[['token', _t('Token 用量')], ['code', _t('GitHub 代码量')]].map(([k, l]) => `<button class="${(k === 'code') === !!code ? 'on' : ''}" data-stats-tab="${k}">${l}</button>`).join('')}</div>` : '';
  if (code) return `<div class="pop-title">${_t(`用量统计`)}${seg}</div><div class="pop-body stats2">${tabs}${githubHtml(a.github, r)}</div>`;
  const T = a.total[r], all = tokSum(T) || 1, pct = v => Math.round(v / all * 100);
  const fresh = T.input + T.output + T.cache_write;
  const kpis = `<div class="kpis4">
    <div class="kpi main"><span class="kl">${_t(`合计`)}</span><b>${tok(tokSum(T))}</b><span class="ks">${a.top.filter(t => tokSum(t[r])).length} ${_t(`个任务用过`)}</span></div>
    <div class="kpi"><span class="kl">${_t(`输入`)}</span><b>${tok(T.input)}</b><span class="ks">${_t(`发给模型、没走缓存的`)}</span></div>
    <div class="kpi"><span class="kl">${_t(`输出`)}</span><b>${tok(T.output)}</b><span class="ks">${_t(`模型写出来的`)}</span></div>
    <div class="kpi"><span class="kl">${_t(`缓存`)}</span><b>${tok(T.cache_read + T.cache_write)}</b><span class="ks">${_t(`读`)} ${tok(T.cache_read)} · ${_t(`写`)} ${tok(T.cache_write)}，${_t(`占`)} ${pct(T.cache_read + T.cache_write)}%</span></div></div>`;
  const mix = `<div class="mix">${PARTS.map(([k]) => `<i class="p-${k}" style="width:${pct(T[k])}%"></i>`).join('')}</div>
    <div class="mixl">${PARTS.map(([k, l]) => `<span><i class="p-${k}"></i>${l} ${tok(T[k])}<em>${pct(T[k])}%</em></span>`).join('')}</div>`;
  // 趋势：折线。今天按小时（24 个点，还没到的钟点不画），近 14 天、全部按天（14 / 30 个点）
  // 读缓存占了九成以上，跟「新算的」放一个刻度上新算的就是一条贴地的线：两条线各用各的刻度（左边合计、右边新算的）
  const series = r === 'today' ? a.hours : r === 'd14' ? a.days.slice(-14) : a.days;
  const byHour = r === 'today';
  const fr = t => t.input + t.output + t.cache_write;
  const max = Math.max(1, ...series.map(([, t]) => tokSum(t))), fmax = Math.max(1, ...series.map(([, t]) => fr(t)));
  const label = at => slotName(at, byHour);
  const W = 1000, H = 200, n = series.length, x = i => n > 1 ? i / (n - 1) * W : W / 2;
  const ya = v => (H - v / max * (H - 8)).toFixed(1), yf = v => (H - v / fmax * (H - 8)).toFixed(1);
  const drawn = series.filter(([at]) => at <= Date.now()), lastX = x(drawn.length - 1).toFixed(1);
  const line = f => drawn.map(([, t], i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)} ${f(t)}`).join('');
  const totalPath = line(t => ya(tokSum(t))), freshPath = line(t => yf(fr(t)));
  // 每个点画个圆点（svg 是拉伸的，圆点用 html 放上去才不会变扁）
  const dots = drawn.map(([, t], i) => [[ya(tokSum(t)), ''], [yf(fr(t)), ' f']].map(([y, c]) => `<i class="ld${c}" style="left:${(x(i) / W * 100).toFixed(2)}%;top:${(y / H * 100).toFixed(2)}%"></i>`).join('')).join('');
  // 横轴：分隔线 + 钟点或日期
  const ticks = series.map(([at], i) => [i, axisLabel(at, i, n, r)]).filter(x => x[1]);
  const gridl = ticks.map(([i]) => `<line x1="${x(i).toFixed(1)}" x2="${x(i).toFixed(1)}" y1="0" y2="${H}" class="lg"/>`).join('')
    + [0.25, 0.5, 0.75].map(f => `<line x1="0" x2="${W}" y1="${(H * f).toFixed(1)}" y2="${(H * f).toFixed(1)}" class="lg h"/>`).join('');
  const hits = drawn.map(([at, t], i) => `<rect x="${(x(i) - W / n / 2).toFixed(1)}" y="0" width="${(W / n).toFixed(2)}" height="${H}" class="hit" data-tip="${esc(`${label(at)}：${tok(tokSum(t))}`)}" data-tip-sub="${esc(`${_t('不算缓存')} ${tok(fr(t))} · ${_t('读缓存')} ${tok(t.cache_read)} · ${_t('输出')} ${tok(t.output)}`)}"/>`).join('');
  const chart = `<div class="lchart${byHour ? '' : ' wd'}"><svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">${gridl}
      <path d="${totalPath}L${lastX} ${H}L${x(0).toFixed(1)} ${H}Z" class="la"/><path d="${totalPath}" class="lt"/><path d="${freshPath}" class="lf"/>${hits}</svg>
      <div class="lds">${dots}</div>
      <div class="lx">${ticks.map(([i, t]) => `<span style="left:${(x(i) / W * 100).toFixed(2)}%">${t}</span>`).join('')}</div>
      <div class="ly l">${[1, 0.75, 0.5, 0.25, 0].map(f => `<span style="top:${((1 - f) * 100).toFixed(1)}%">${f ? tok(max * f) : '0'}</span>`).join('')}</div>
      <div class="ly r">${[1, 0.5, 0].map(f => `<span style="top:${((1 - f) * 100).toFixed(1)}%">${f ? tok(fmax * f) : ''}</span>`).join('')}</div></div>`;
  const trend = `<div class="card"><div class="ctitle">${r === 'today' ? _t('今天每小时') : r === 'd14' ? _t('最近 14 天（每天）') : _t('最近 30 天（每天）')}<span class="legend"><i class="lt"></i>${_t('合计')}<i class="lf"></i>${_t('不算缓存（右边刻度）')}</span><span class="cmax">${_t('最高')} ${tok(max)} · ${_t('不算缓存最高')} ${tok(fmax)}</span></div>${chart}</div>`;
  // 按工具、按项目：份额条
  const share = (title, rows, name) => {
    const list = rows.map(([k, v]) => [k, tokSum(v[r])]).filter(([, n]) => n).sort((x, y) => y[1] - x[1]);
    return `<div class="card"><div class="ctitle">${title}</div>${list.length ? list.map(([k, n]) => `<div class="share"><span class="sn">${name(k)}</span><span class="sbar"><i style="width:${(n / all * 100).toFixed(1)}%"></i></span><b>${tok(n)}</b><em>${pct(n)}%</em></div>`).join('') : _t('<div class="empty sm">没有</div>')}</div>`;
  };
  // 按项目在下面的「按项目、任务」里，这里只放按工具
  // 这段时间没用、但近 14 天用过的工具也写出来，免得以为没统计
  const idleTools = r !== 'today' ? [] : a.tools.filter(([, v]) => !tokSum(v[r]) && tokSum(v.d14)).map(([k]) => modelName(k));
  const grid = share(_t('按工具'), a.tools, k => `${brand(k)}${esc(modelName(k))}`).replace(/<\/div>$/, idleTools.length ? `<div class="sub snote">${_t(`今天没用：`)}${esc(idleTools.join('、'))}${_t(`（看近 14 天有）`)}</div></div>` : '</div>');
  // 按模型：哪个模型花了多少（Claude 每条回复记着模型，Codex 每一轮记着）
  const mrows = (a.models ?? []).map(([k, v]) => [k, v[r]]).filter(([, u]) => tokSum(u)).sort((x, y) => tokSum(y[1]) - tokSum(x[1]));
  const byModel = `<div class="card"><div class="ctitle">${_t(`按模型`)}</div>
    <div class="trow thead"><span>${_t(`模型`)}</span><span>${_t(`输入`)}</span><span>${_t(`输出`)}</span><span>${_t(`读缓存`)}</span><span>${_t(`合计`)}</span></div>
    ${mrows.map(([k, u]) => { const n = tokSum(u); return `<div class="trow"><span class="tn"><span class="t mname">${brand(/^claude|^<|opus|sonnet|haiku|fable/i.test(k) ? 'claude' : /^gpt|^o\d|codex/i.test(k) ? 'codex' : '')}${esc(/^gpt/i.test(k) ? k.replace(/^gpt/i, 'GPT').replace(/-([a-z])/g, (_, c) => '-' + c.toUpperCase()) : prettyModel(k))}</span><span class="sub">${esc(k)}</span></span>
      <span>${tok(u.input)}</span><span>${tok(u.output)}</span><span>${tok(u.cache_read)}</span><span class="tt"><b>${tok(n)}</b><span class="sbar"><i style="width:${(n / all * 100).toFixed(1)}%"></i></span></span></div>`; }).join('') || _t('<div class="empty sm">这段时间没有</div>')}</div>`;
  // 按项目 → 任务：项目一行（合计），展开是它的任务；主任务的合计含它派出去的人，人缩进列在下面
  const used = a.top.filter(t => tokSum(t[r]));
  const add = (x, y) => ({input: x.input + y.input, output: x.output + y.output, cache_read: x.cache_read + y.cache_read, cache_write: (x.cache_write ?? 0) + (y.cache_write ?? 0)});
  const zero = {input: 0, output: 0, cache_read: 0, cache_write: 0};
  const groups = new Map();
  for (const t of used) {
    const g = groups.get(t.project) ?? {name: t.project, u: zero, mains: new Map()};
    g.u = add(g.u, t[r]);
    const mainId = t.parent && used.some(x => x.id === t.parent) ? t.parent : t.id;
    const m = g.mains.get(mainId) ?? {main: null, kids: [], u: zero};
    if (mainId === t.id) m.main = t; else m.kids.push(t);
    m.u = add(m.u, t[r]);
    g.mains.set(mainId, m); groups.set(t.project, g);
  }
  const gl = [...groups.values()].sort((x, y) => tokSum(y.u) - tokSum(x.u));
  const cells = (u, bar) => `<span>${tok(u.input)}</span><span>${tok(u.output)}</span><span>${tok(u.cache_read)}</span><span class="tt"><b>${tok(tokSum(u))}</b>${bar ? `<span class="sbar"><i style="width:${(tokSum(u) / all * 100).toFixed(1)}%"></i></span>` : ''}</span>`;
  const taskRow = (t, u, cls, extra = '') => `<button class="trow ${cls}" data-open="${t.id}"><span class="tn"><span class="t">${esc(t.title)}</span><span class="sub">${brand(t.cli)}${esc(modelName(t.cli))}${extra}</span></span>${cells(u)}</button>`;
  const table = `<div class="card"><div class="ctitle">${_t(`按项目、任务`)}<span class="cmax">${_t(`主任务的数字包含它派出去的人；点任务可以打开`)}</span></div>
    <div class="trow thead"><span>${_t(`项目 / 任务`)}</span><span>${_t(`输入`)}</span><span>${_t(`输出`)}</span><span>${_t(`读缓存`)}</span><span>${_t(`合计`)}</span></div>
    ${gl.map((g, i) => `<details class="pgrp" data-key="p:${esc(g.name || '')}"${(S.statsOpen.get('p:' + (g.name || '')) ?? i < 3) ? ' open' : ''}><summary class="trow prow"><span class="tn"><span class="t">${icon('right')}${esc(g.name || _t('（没有项目）'))}</span><span class="sub">${g.mains.size} ${_t(`个任务`)}${(() => { const n = [...g.mains.values()].reduce((a, m) => a + m.kids.length, 0); return n ? `${_t(`，派出去`)} ${n} ${_t(`人`)}` : ''; })()}</span></span>${cells(g.u, true)}</summary>${
      [...g.mains.values()].sort((x, y) => tokSum(y.u) - tokSum(x.u)).map(m => {
        const kids = m.kids.sort((x, y) => tokSum(y[r]) - tokSum(x[r])).map(k => taskRow(k, k[r], 'krow')).join('');
        if (!m.main) return kids;
        if (!m.kids.length) return taskRow(m.main, m.main[r], 'mainrow');
        // 主任务带着它派出去的人：默认收起，点箭头或空白处展开；点任务名打开任务
        return `<details class="mgrp" data-key="m:${m.main.id}"${S.statsOpen.get('m:' + m.main.id) ? ' open' : ''}><summary class="trow mainrow"><span class="tn"><span class="t">${icon('right')}<a class="tlink" data-open="${m.main.id}">${esc(m.main.title)}</a></span><span class="sub">${brand(m.main.cli)}${esc(modelName(m.main.cli))}　${_t(`派出去`)} ${m.kids.length} ${_t(`人，自己`)} ${tok(tokSum(m.main[r]))}</span></span>${cells(m.u)}</summary>${kids}</details>`;
      }).join('')}</details>`).join('') || _t('<div class="empty sm">这段时间没有任务用过</div>')}</div>`;
  const note = `<div class="sub snote">${_t(`只算在 YOLO ADE 里开的本机 Claude Code、Codex、Gemini 任务，数字来自它们自己的对话记录；「今天」按这台电脑的时区算。读缓存是每一步把上下文重新读一遍，量大但一般按输入价的十分之一算。`)}${a.missing ? `${_t(`另有`)} ${a.missing} ${_t(`个任务没算进来（远程机器上的、还没开始就关掉的，或 Kimi、Cursor 这类还读不到记录的）。`)}` : ''}</div>`;
  return `<div class="pop-title">${_t(`用量统计`)}${seg}</div><div class="pop-body stats2">${tabs}${kpis}${mix}${trend}${byModel}${grid}${table}${note}</div>`;
}
function usagePop() {
  const list = S.usage ?? [];
  return `<div class="pop-title">${_t(`用量`)}</div><div class="pop-body">${adeTokensHtml()}${list.map(u => `<div class="urow"><div class="uh">${brand(u.cli)}<b>${esc(modelName(u.cli))}</b>${u.plan ? `<span class="tag">${esc(u.plan)}</span>` : ''}${u.at ? `<span class="sub">${esc(when(u.at))}${_t(`的数据`)}</span>` : ''}</div>
      ${u.windows.map(w => `<div class="ubar ${level(w.used)}"><span class="l">${esc(w.label)}</span><span class="bar"><i style="width:${Math.min(100, w.used)}%"></i></span><span class="p">${Math.round(w.used)}%</span><span class="r">${esc(resetText(w.resets_at))}</span></div>`).join('')}
      ${u.cli === 'codex' ? resetsHtml() : ''}${u.note ? `<div class="sub">${esc(u.note)}</div>` : ''}</div>`).join('') || _t('<div class="empty">还没有模型</div>')}</div>`;
}
// 用量表里各组展开 / 收起：记住，定时重画时不变
S.statsOpen = new Map();
document.addEventListener('toggle', e => { const d = e.target; if (d.matches?.('details.pgrp,details.mgrp,details.ghrepo') && d.dataset.key) S.statsOpen.set(d.dataset.key, d.open); }, true);
// 点的那一下就把新状态记下：抽屉里别的点击会重画，等浏览器自己切换时元素已经被换掉了，状态会丢（点了合不上）
document.addEventListener('click', e => {
  const sm = e.target.closest('details.pgrp > summary, details.mgrp > summary, details.ghrepo > summary');
  if (!sm || e.target.closest('[data-open]')) return;
  const d = sm.parentElement; if (d.dataset.key) S.statsOpen.set(d.dataset.key, !d.open);
  if (d.matches('.ghrepo')) { e.preventDefault(); e.stopPropagation(); d.open = !d.open; renderPop(); }   // 里面的提交展开时才去取，要马上重画；重画后不往下传，免得被当成点了外面
}, true);
// Codex 送的免费重置：有就列出来，点「重置」先确认再用
function resetsHtml() {
  const r = S.codexResets;
  if (r === undefined) return '';
  if (r?.loading) return `<div class="sub">${_t('免费重置：在读…')}</div>`;
  if (S.codexLogin) return `<div class="sub">${_t('在浏览器里登录 Codex，登录完这里会自己刷新')}</div>`;
  // 读不到：不贴一大段原始报错（鼠标停上去看），说人话，给能直接点的按钮
  if (r?.error) {
    // 「Unexpected token in JSON」不是登录过期：只认明确的登录失效说法
    const auth = /\b401\b|token (has )?expired|invalid[_ ]token|refresh[_ ]token|expired|unauthori[sz]ed|not logged in|log ?in again|login required/i.test(r.error) && !/unexpected token/i.test(r.error);
    return `<div class="ufail"><span data-tip="${esc(r.error.slice(0, 600))}">${auth ? _t('免费重置：读不到，Codex 的登录过期了') : _t('免费重置：这次没读到')}</span>`
      + `${auth ? `<button class="primary sm" data-codex-login>${_t('重新登录 Codex')}</button>` : ''}<button class="ghost sm" data-codex-reread>${_t('再读一次')}</button></div>`;
  }
  const list = (r?.credits ?? []).filter(c => c.status === 'available');
  if (!list.length) return `<div class="sub">${_t(`免费重置：没有`)}</div>`;
  return list.map(c => `<div class="ureset">${icon('reset')}<span>${_t(`免费重置 ·`)} ${esc(c.title || 'Full reset')}${c.expiresAt ? `<em>${esc(new Date(c.expiresAt * 1000).toLocaleDateString('zh-CN', {month: 'numeric', day: 'numeric'}))} ${_t(`前有效`)}</em>` : ''}</span><button class="primary sm" data-codex-reset="${esc(c.id)}${_t(`">重置`)}</button></div>`).join('');
}
async function codexLogin() {
  S.codexLogin = true; if (S.pop?.kind === 'usage') renderPop();
  try { await invoke('codex_login'); toast(_t('Codex 重新登录好了')); }
  catch (e) { toast(String(e)); }
  S.codexLogin = false; S.codexResets = {loading: true}; if (S.pop?.kind === 'usage') renderPop();
  await loadCodexResets(true); refreshUsage();
}
async function loadCodexResets(force) {
  if (!(S.usage ?? []).some(u => u.cli === 'codex')) return;
  try { S.codexResets = await invoke('codex_resets', {force: !!force}); } catch (e) { S.codexResets = {error: String(e)}; }
  if (S.pop?.kind === 'usage') renderPop();
  // 刚从服务端读到了额度：用量条马上换成服务端的（不等下一分钟的刷新，不然还挂着本地记录里昨天的数）
  if (!S.codexResets?.error) refreshUsage();
}
function askCodexReset(id) {
  // 说的是周额度：挑「每周」那个窗口（没写就挑重置得最晚的），不是 5 小时那个
  const ws = (S.usage ?? []).find(u => u.cli === 'codex')?.windows ?? [];
  const w = ws.find(x => /周|week/i.test(x.label)) ?? [...ws].sort((a, b) => (b.resets_at ?? 0) - (a.resets_at ?? 0))[0];
  closePop();
  modal(`<h3>${_t(`用掉这次免费重置？`)}</h3><div class="meta" style="margin-top:8px">${_t(`Codex 的周额度会清零重来`)}${w ? `${_t(`（现在用了`)} ${Math.round(w.used)}${_t(`%，原本`)} ${esc(resetText(w.resets_at))}）` : ''}${_t(`。这次机会只有一次，用了就没了。`)}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t(`先不用`)}</button><button class="primary" data-codex-reset-ok="${esc(id)}${_t(`">重置`)}</button></div>`);
}
async function useCodexReset(id) {
  const b = $('[data-codex-reset-ok]'); if (b) { b.disabled = true; b.textContent = _t('在重置…'); }
  try {
    const out = await invoke('codex_reset_use', {creditId: id});
    closeModal();
    toast({reset: _t('Codex 周额度已重置'), nothingToReset: _t('现在没用掉额度，不用重置（次数没扣）'), noCredit: _t('这次重置已经没了'), alreadyRedeemed: _t('这次重置之前已经用过了'), unknown: _t('发出去了，但 Codex 没说结果；看一下用量变了没有')}[out] ?? `${_t(`结果：`)}${out}`);
  } catch (e) { closeModal(); toast(_t('重置没成功：') + e); }
  S.codexResets = undefined; await refreshUsage(); loadCodexResets(true);
}
async function refreshUsage() {
  if (document.hidden) return;
  S.usage = await invoke('usage').catch(() => S.usage);
  S.stats = await invoke('ade_stats', {tzMs: -new Date().getTimezoneOffset() * 60000}).catch(() => S.stats);
  renderSettings();
  if (S.pop?.kind === 'stats') {
    renderPop();
    // GitHub 那边还在读：开着面板时隔几秒看一眼
    clearTimeout(refreshUsage.again);
    if (S.stats?.github?.busy) refreshUsage.again = setTimeout(refreshUsage, 5000);
  }
  renderTabs(); if (S.pop?.kind === 'usage') renderPop();
}

// ---------- 新任务：输入框 + 左下角选模型（记住上次选的，存在 S.coord） ----------
// 记住的模型在这台机器上用不了（没登录、检测没过）：新任务先用第一个能用的；记住的不改，能用了又换回来
function coordNow() {
  const c = S.coord ?? {cli: 'claude'};
  if (!S.models?.length) return c;
  const m = modelOf(c.cli, c.host);
  if (m && usable(m)) return c;
  const ok = S.models.find(x => !x.host && usable(x));
  return ok ? {cli: cliOf(ok), model: ok.default_variant ?? null, effort: ok.default_effort ?? null, host: null} : c;
}
function refreshPick() { const b = $('#mpick'); if (b) b.innerHTML = pill(coordNow(), 'coord'); }


function composePage() {
  const p = projectOf(S.project);
  if (p && !p.host && !S.git[p.path]) loadGit(p.path);
  // 标题、输入框、几句建议是一块（640 宽），放在工作区偏上的位置，不再标题在顶、输入框沉底
  const hints = `<div class="hints">${[_t('看一下这个项目的结构，讲给我听'), _t('排查一个问题：'), _t('整理一下最近的改动，写个说明')].map(h => `<button data-hint="${esc(h)}">${esc(h)}</button>`).join('')}</div>`;
  return `<div class="compose-page"><div class="cp-block"><h3>${S.sel === 'new' ? _t('新任务') : esc(p?.name ?? _t('新任务'))}</h3>
    <div class="composer"><div class="atts" hidden>${attsHtml('new')}</div><textarea id="prompt" rows="3" placeholder="${_t(`想让它做什么？（回车开始，Shift+回车换行）`)}">${esc(drafts()['new:' + (S.project ?? '')] ?? '')}</textarea>
      <div class="bar"><span id="mpick">${pill(coordNow(), 'coord')}</span><span id="ppick">${permPill('new', coordNow().cli)}</span><span id="rcpick">${S.bridge ? receptPill() : rcSetupPill('')}</span><span style="flex:1"></span>
        ${expertBtn('prompt')}<button class="sendbtn" data-start="prompt" data-tip="${_t(`开始`)}" data-tip-sub="${_t(`回车`)}">${icon('up')}</button></div></div>
    ${hints}</div>
</div>`;
}


// 有从没真试过的模型（老版本导入的），打开时自动试一遍，只这一次；一台一台来
let checkedOnce = false;
async function checkUntested() {
  if (checkedOnce) return;
  checkedOnce = true;
  const machines = [...new Set(S.models.filter(m => m.kind !== 'none' && m.works == null).map(m => m.host ?? ''))];
  for (const h of machines) if (!h || hostOf(h)) await importModels(h, true);
}

async function importModels(host, quiet) {
  S.importing = host; renderPop();
  try {
    S.models = await invoke('import_models', {host: host || null});
    const here = S.models.filter(m => (m.host ?? '') === (host || '') && m.kind !== 'none');
    const bad = here.filter(m => !usable(m)).length;
    toast(`${quiet ? `${_t(`自动试了一遍`)}${host ? hostOf(host)?.name ?? '' : _t('本机')}${_t(`的模型`)}` : _t('试完了')}：${here.length - bad} ${_t(`个能用`)}${bad ? `，${bad} ${_t(`个用不了，已隐藏`)}` : ''}`);
    if (host && S.hostErr) delete S.hostErr[host];
  } catch (e) {
    const [kind, ...rest] = String(e).split('|');
    if (host) (S.hostErr ??= {})[host] = rest.length ? {kind, raw: rest.join('|')} : {kind: 'OTHER', raw: String(e)};
    toast(_t('检测失败：') + (rest.length ? rest.join('|') : e));
  }
  S.importing = false; S.trying = new Set(); renderPop(); renderSettings();
  // 新任务页只换模型那一行，正在打的字不丢
  refreshPick();
}

// 连不上时按原因给出下一步；需要输密码、确认指纹的，一键在系统终端里打开
function hostErrorBox({kind, raw}) {
  const d = S.hostDraft;
  const tips = {
    AUTH: [_t('这台机器还没给你开免密登录'), `${_t(`点「在终端里配置」，会打开系统终端运行`)} <code>ssh-copy-id -p ${esc(d.port)} ${esc(d.target)}</code>${_t(`，输一次那台机器的登录密码就行。弄好了回来点「再试一次」。`)}`, _t('在终端里配置')],
    HOSTKEY: [_t('第一次连这台机器，要先确认它的指纹'), _t('点「在终端里确认」，看到 “Are you sure you want to continue connecting” 时输入 yes 回车。弄好了回来点「再试一次」。'), _t('在终端里确认')],
    HOSTKEY_CHANGED: [_t('这台机器的指纹变了'), _t('可能重装过系统或换了机器。确认是你自己的机器后，点下面按钮清掉旧记录、重新确认一次。'), _t('在终端里处理')],
    NET: [_t('连不到这个地址'), _t('看看：地址写对了没有；那台机器开着没有；Tailscale 这类组网工具连上没有；那台机器的「系统设置 → 通用 → 共享 → 远程登录」打开没有。')],
    FORMAT: [_t('地址格式不对'), _t('写成 用户名@IP，比如 me@192.168.1.20。')],
    SHELL: [_t('连上了，但那台机器的环境不对'), _t('那台机器的登录 shell 得是 zsh（macOS 默认就是）。')],
  }[kind] ?? [_t('连接失败'), _t('看下面 ssh 报的原始错误。')];
  return `<div class="herr"><b>${tips[0]}</b><p>${tips[1]}</p>${tips[2] ? `<button class="ghost sm" data-fix-host="${kind}">${tips[2]}</button>` : ''}
    <div class="raw">${esc(raw)}</div></div>`;
}

async function addHost() {
  syncHostDraft();
  const {name, target} = S.hostDraft, port = parseInt(S.hostDraft.port, 10) || 22;
  if (!target) { $('#htarget').focus(); return toast(_t('填一下 用户名@IP')); }
  S.importing = 'new'; S.hostError = null; renderPop();
  try {
    const edit = S.hostDraft.edit;
    S.models = edit ? await invoke('set_host_target', {id: edit, name, target, port}) : await invoke('add_host', {name, target, port});
    S.hosts = await invoke('hosts');
    if (edit) { S.popMachine = edit; if (S.hostErr) delete S.hostErr[edit]; }
    S.addingHost = false; S.hostDraft = {name: '', target: '', port: '22'};
    toast(edit ? _t('改好了') : _t('连上了，那台机器上的模型也查好了'));
    refreshProjectForm(); renderRail();
  } catch (e) {
    const [kind, ...rest] = String(e).split('|');
    S.hostError = rest.length ? {kind, raw: rest.join('|')} : {kind: 'OTHER', raw: String(e)};
  }
  S.importing = false; S.trying = new Set(); renderPop(); renderSettings();
}

function syncHostDraft() {
  if (!$('#htarget')) return;
  S.hostDraft = {name: $('#hname').value.trim(), target: $('#htarget').value.trim(), port: $('#hport').value.trim() || '22', edit: S.hostDraft.edit};
}

async function fixHost(kind) {
  syncHostDraft();
  try {
    await invoke('fix_host_in_terminal', {kind, target: S.hostDraft.target, port: parseInt(S.hostDraft.port, 10) || 22});
    toast(_t('终端已经打开了，弄好了回来点「再试一次」'));
  } catch (e) { toast(String(e)); }
}

function removeHost(id) {
  const h = hostOf(id);
  closePop();
  modal(`<h3>${_t(`移除「`)}${esc(h?.name)}」？</h3><div class="meta" style="margin-top:8px">${_t(`只是 ADE 不再连它，那台机器上的东西都不动。以后想用，再加回来就行。`)}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary" style="background:var(--red)" data-remove-host-ok="${esc(id)}${_t(`">移除`)}</button></div>`);
}

async function removeHostNow(id) {
  closeModal();
  const draw = () => { renderSettings(); renderRail(); refreshProjectForm(); };
  S.hosts = S.hosts.filter(h => h.id !== id); S.models = S.models.filter(m => m.host !== id); draw();
  try { await invoke('remove_host', {id}); } catch (e) { toast(String(e)); }
  [S.hosts, S.models] = await Promise.all([invoke('hosts'), invoke('local_models')]); draw();
}

// ---------- 角色编辑 ----------
const ALL_CLIS = ['claude', 'codex', 'agy', 'gemini', 'kimi', 'cursor-agent'];
function roleForm(r) {
  return `<div class="pop-title">${r.isNew ? _t('新建角色') : `${_t(`编辑「`)}${esc(r.old)}」`}</div><div class="pop-body rform">
    <label>${_t(`名字<input id="rname" value="`)}${esc(r.name)}${_t(`" placeholder="比如：数据分析">`)}</label>
    <label>${_t(`一句话职责<input id="rduty" value="`)}${esc(r.duty)}${_t(`" placeholder="比如：拉数、出报表、找异常">`)}</label>
    <div class="lbl">${_t(`用哪些模型`)}<span class="sub">　${_t(`从上往下用，第一个用不了就换下一个`)}</span></div>
    <div class="morder">${r.models.map((m, i) => `<div class="mo"><span class="n">${i + 1}</span>${pill(m, 'role:' + i)}<span class="mo-cli">${specInfo(m).name === modelName(m.cli) ? '' : esc(modelName(m.cli))}</span>
        <span class="ops"><button data-mo-up="${i}" ${i ? '' : 'disabled'} ${_t(`data-tip="上移">↑`)}</button><button data-mo-down="${i}" ${i < r.models.length - 1 ? '' : 'disabled'} ${_t(`data-tip="下移">↓`)}</button><button data-mo-del="${i}${_t(`" data-tip="去掉">✕`)}</button></span></div>`).join('') || _t('<div class="sub">没选：跟这个任务的主 agent 用一样的模型（工具、型号、档位都一样）</div>')}
      <button class="ghost sm moadd" data-mo-add>${icon('plus')}${_t(`再加一个`)}</button></div>
    <label>${_t(`详细说明`)}<textarea id="rprompt" rows="4" placeholder="${_t(`开任务时会加在你的问题前面，比如：先看 README 和 docs/，改代码前先讲方案`)}">${esc(r.prompt)}</textarea></label>
    <div class="foot">${r.isNew ? '' : r.builtin ? (r.file || r.custom ? _t('<button class="link danger" data-role-del>恢复默认</button>') : '') : _t('<button class="link danger" data-role-del>删除角色</button>')}
      <span style="flex:1"></span><button class="ghost" data-role-cancel>${_t(`取消`)}</button><button class="primary" data-role-save>${_t(`保存`)}</button></div></div>`;
}
function syncRoleForm() {
  const r = S.editRole; if (!r || !$('#rname')) return;
  r.name = $('#rname').value; r.duty = $('#rduty').value; r.prompt = $('#rprompt').value;
}
async function saveRole() {
  syncRoleForm();
  const r = S.editRole;
  if (!r.name.trim()) { $('#rname').focus(); return toast(_t('给角色起个名字')); }
  try {
    await invoke('save_role', {old: r.isNew ? null : r.old, name: r.name, duty: r.duty, prompt: r.prompt, models: r.models});
    S.editRole = null; await reloadCatalog(); toast(_t('已保存'));
  } catch (e) { toast(_t('保存失败：') + e); }
}
async function deleteRole() {
  const r = S.editRole;
  await invoke('delete_role', {name: r.old});
  S.editRole = null; await reloadCatalog(); toast(r.builtin ? _t('已恢复默认') : _t('已删除'));
}
async function reloadCatalog() {
  S.catalog = normCatalog(await invoke('local_catalog')); renderPop(); renderSettings();
}
// 按角色的模型顺序，挑这个项目那台机器上第一个装了且通的

// ---------- 交接动作 ----------
// 交出去、收回来要写交接文档、核对改动，交给任务里的 Claude（它装了 mini-handoff）；暂停、看日志 ADE 直接跑 handoff.sh
async function tellClaude(c, text) {
  if (c.terminal) {
    await invoke('pty_write', {id: c.id, data: text});
    setTimeout(() => invoke('pty_write', {id: c.id, data: '\r'}), 200);
  } else {
    await invoke('resume_conversation', {id: c.id, cwd: c.cwd, prompt: text});
    ensureTerm(c.id);
  }
  lastOverview = ''; lastDetail = ''; $('#body').dataset.key = '';
  refreshOverview(); refreshDetail();
}

// 交给远程机器时用哪个模型：任务自己的模型在那边能用就用它；用不了（那边没装、没登录、检测没过，
// 或者那边的接力脚本不支持这家）就要用户换一个那边能用的。本机任务的模型不动，收回来接着用原来的
const HANDOFF_ENGINES = ['agy', 'codex'];
function remoteChoices(hostId) {
  return S.models.filter(m => m.host === hostId && usable(m) && HANDOFF_ENGINES.includes(cliOf(m)))
    .flatMap(m => { const vs = (m.variants ?? []).filter(v => v.id && v.works !== false); return vs.length ? vs.map(v => ({cli: cliOf(m), model: v.id, label: `${modelName(cliOf(m))} · ${v.name || v.id}`})) : [{cli: cliOf(m), model: '', label: modelName(cliOf(m))}]; });
}
function handoffFit(c, hostId) {
  const cli = c?.cli || 'claude', model = c?.model || '';
  const m = S.models.find(x => x.host === hostId && cliOf(x) === cli);
  const name = specInfo({cli, model, effort: c?.effort}).name || modelName(cli);
  if (!HANDOFF_ENGINES.includes(cli)) return {ok: false, why: `${modelName(cli)} ${_t('在那边接不了')}`};
  if (!m) return {ok: false, why: `${_t('那边没装')} ${modelName(cli)}`};
  if (!usable(m)) return {ok: false, why: `${_t('那边的')} ${modelName(cli)} ${_t('用不了')}${m.fail ? '：' + m.fail : ''}`};
  const v = model && findVariant(m.variants ?? [], model);
  if (model && (m.variants ?? []).length && (!v || v.works === false)) return {ok: false, why: `${_t('那边的')} ${modelName(cli)} ${_t('没有')} ${name}`};
  return {ok: true, cli, model: v?.id || model, label: name};
}
function handoffPick(c, h, why) {
  const ch = remoteChoices(h.id);
  modal(`<h3>${_t('交给')} ${esc(h.name)}：${_t('换个模型')}</h3>
    <p class="sub">${esc(why)}${_t('，按原来的模型交过去那边跑不起来。选一个那边能用的；本机这个任务的模型不变，收回来还用原来的。')}</p>
    <p class="sub">${_t('换了模型，之前的缓存用不上：那边第一轮要从头读交接说明和代码，会慢一点、多花点额度。')}</p>
    <div class="hpick">${ch.length ? ch.map(x => `<button class="pr rrow" data-hand-pick="${esc(x.cli)}|${esc(x.model)}" data-host="${esc(h.id)}"><b>${esc(x.label)}</b></button>`).join('') : `<div class="empty">${_t('那边现在没有能用的模型，先去「模型」里给那台机器重新检测')}</div>`}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t('取消')}</button></div>`);
}
async function handoffSend(c, h, spec) {
  const p = projectOf(c.project);
  const env = `${_t(`（运行 handoff.sh 时加环境变量 HANDOFF_MINI=`)}${h.target}）`;
  const flags = `-e ${spec.cli}${spec.model ? ' -m ' + spec.model : ''}`;
  await tellClaude(c, `${_t(`用 mini-handoff 把这个任务交给`)} ${h.name}${env}${_t(`：按 SKILL 的模板写好 .handoff/HANDOFF.md，再 handoff.sh send`)} ${flags}${_t(`，最后告诉我提交号和那边开始了没有。`)}`);
  toast(`${_t('交给')} ${h.name}${_t('，那边用')} ${spec.label}`);
  setTimeout(() => pollHandoff(p.path, true), 20000);
}
async function handoffAction(action, hostId) {
  const c = S.detail?.conversation, p = projectOf(c?.project), h = hostOf(hostId);
  if (!c || !h) return;
  const env = `${_t(`（运行 handoff.sh 时加环境变量 HANDOFF_MINI=`)}${h.target}）`;
  closePop();
  try {
    if (action === 'send') {
      const fit = handoffFit(c, h.id);
      if (!fit.ok) return handoffPick(c, h, fit.why);
      await handoffSend(c, h, fit);
    } else if (action === 'take' || action === 'take-wait') {
      await tellClaude(c, `${_t(`用 mini-handoff 把`)} ${h.name} ${_t(`上的活收回本机`)}${env}${action === 'take-wait' ? _t('，等它跑完当前这轮再收（take -w）') : ''}${_t(`：按 SKILL 的「收回来」核实它做的改动，然后跟我汇报做了什么、有没有卡住、接下来本机做什么。`)}${_t('本机接着用这个任务原来的模型')}（${specInfo({cli: c.cli, model: c.model, effort: c.effort}).name || modelName(c.cli)}）${_t('，不要换成那边用的。')}`);
      toast(_t('已经让 Claude 去收回了'));
    } else if (action === 'stop') {
      toast(`${_t(`正在暂停`)} ${h.name}…`);
      const out = await invoke('handoff', {project: p.path, host: hostId, action: 'stop'});
      toast(out.includes('已停') ? `${h.name} ${_t(`已暂停`)}` : _t('暂停了')); pollHandoff(p.path, true);
    } else if (action === 'log') {
      // 先弹出来再去那台机器上取，不让人干等
      modal(`<h3>${esc(h.name)} ${_t(`的交接日志`)}</h3><pre class="hlog">${_t('正在取…')}</pre><div class="foot"><button class="primary" data-close-modal>${_t(`关闭`)}</button></div>`);
      const box = $('#modal .hlog');
      box.textContent = await invoke('handoff', {project: p.path, host: hostId, action: 'log'}).then(o => o.trim() || _t('还没有日志'), String);
    }
  } catch (e) { toast(String(e)); }
}

// 读那台机器上这个仓库的交接状态（handoff.sh status 的输出）
function parseHandoff(out, host) {
  const lines = out.trim().split('\n').map(l => l.trim()).filter(Boolean);
  if (!lines.length || lines[0].includes('没有') || /错误|error/i.test(lines[0])) return {host, show: false};
  const front = k => lines.find(l => l.startsWith(k + ':'))?.slice(k.length + 1).trim();
  const running = lines[0] === '运行中';
  const branch = lines.find(l => l.startsWith('--- 分支'))?.replace(/^--- 分支:\s*/, _t('分支 '));
  const last = lines.slice(1).filter(l => !l.startsWith('---') && !/^(owner|status|branch|updated):/.test(l) && !/^(tail|zsh|fatal|bash|cd):/.test(l)).pop();
  const owner = front('owner');
  return {host, running, branch, last, status: front('status'), show: running || (owner && owner !== 'local')};
}

const handoffPolled = {};
async function pollHandoff(project, force) {
  const g = S.git[project];
  if (!g?.repo || !g.remote || !g.handoff || !S.hosts.length) return;
  if (!force && Date.now() - (handoffPolled[project] || 0) < 30000) return;
  handoffPolled[project] = Date.now();
  for (const h of S.hosts) {
    const out = await invoke('handoff', {project, host: h.id, action: 'status'}).catch(() => '');
    const st = parseHandoff(out, h.id);
    if (st.show || S.handoff[project]?.host === h.id) S.handoff[project] = st;
    if (st.show) break;
  }
  if (S.detail && projectOf(S.detail.conversation.project)?.path === project) { $('#head') && ($('#head').innerHTML = headHtml(S.detail)); }
}

// Git 信息隔一阵再查一次（后来才配上远端、才 git init 的，按钮跟着变）；查失败的 30 秒后再试
async function loadGit(project) {
  if (!project || S.overview?.projects.some(p => p.path === project && p.host)) return;
  const g = S.git[project];
  if (g && Date.now() - (g.at ?? 0) < (g.failed ? 30_000 : 300_000)) return;
  // 查着的时候别再发第二次
  S.gitLoading ??= new Set();
  if (S.gitLoading.has(project)) return;
  S.gitLoading.add(project);
  const fresh = await invoke('git_info', {project}).then(x => ({...x, at: Date.now()})).catch(() => ({repo: false, remote: false, handoff: false, failed: true, at: Date.now()}));
  S.gitLoading.delete(project);
  const changed = !g || JSON.stringify({...g, at: 0}) !== JSON.stringify({...fresh, at: 0});
  S.git[project] = fresh;
  pollHandoff(project, true);
  return changed;
}

const expandHome = d => d.startsWith('~/') && S.home ? S.home + d.slice(1) : d;

async function pickDirInto(list, rerender) {
  const paths = await invoke('pick_folders').catch(e => { toast(String(e)); return []; });
  for (const p of paths) if (!list.includes(p)) list.push(p);
  rerender();
}

// ---------- 底部终端：每个项目一个普通 shell，⌘J 开关 ----------
function drawerHeight(h) {
  if (h) { document.documentElement.style.setProperty('--drawer', h + 'px'); try { localStorage.setItem('drawer-h', h); } catch {} }
}
// 开着在 ADE 里跑的任务时，抽屉里是它的终端（模型本身的界面）；否则是项目的 shell
function drawerTask() {
  const c = S.sel && S.detail?.conversation;
  return c && c.id === S.sel && c.terminal ? c : null;
}
// 终端放下面还是右边：没选过时，窗口宽（工作区 ≥ 1500）放右边，否则放下面；点「换位置」记住你的选择
const dockPref = () => { try { return localStorage.getItem('dock') || 'auto'; } catch { return 'auto'; } };
function applyDock() {
  const pref = dockPref(), w = $('#work')?.clientWidth ?? 0;
  const right = pref === 'right' || (pref === 'auto' && w >= 1500);
  document.body.classList.toggle('dock-r', right);
  document.querySelectorAll('[data-dock]').forEach(b => { b.innerHTML = right ? '⬓' : '◨'; b.dataset.tip = right ? _t('放到下面') : _t('放到右边'); });
}
new ResizeObserver(() => applyDock()).observe(document.getElementById('work'));
document.addEventListener('click', e => {
  if (!e.target.closest?.('[data-dock]')) return;
  const next = document.body.classList.contains('dock-r') ? 'bottom' : 'right';
  try { localStorage.setItem('dock', next); } catch {}
  applyDock();
});
try { const w = localStorage.getItem('drawer-w'); if (w) document.documentElement.style.setProperty('--drawerw', w + 'px'); } catch {}
// 终端开没开：每个任务（没开任务时每个项目）各记各的，切回来照原样；默认不开
const drawerKey = () => S.sel && S.sel !== 'new' ? 't:' + S.sel : 'p:' + S.project;
function saveDrawerOpen(on, k = drawerKey()) {
  const m = savedMap('drawer-open');
  if (on) m[k] = 1; else delete m[k];
  saveMap('drawer-open', m);
}
let drawerFor = null;
// 换了任务 / 项目：照它上次的样子开或关；没换就只让开着的抽屉跟着内容走
function restoreDrawer() {
  const k = drawerKey(), dr = $('#drawer'); if (!dr) return;
  if (k === drawerFor) { if (!dr.hidden) followDrawer(); return; }
  const want = !!savedMap('drawer-open')[k], p = projectOf(S.project);
  if (want && (!p || (p.host && !drawerTask()))) { dr.hidden = true; return; }   // 现在还开不了（项目没读到、远程的任务还没连上）：先收着，能开了再照上次的开
  drawerFor = k;
  if (want) { if (dr.hidden) toggleDrawer(true, true); else followDrawer(); }
  else if (!want && !dr.hidden) { dr.hidden = true; renderTabs(); }
  else if (!dr.hidden) followDrawer();
}
// 打开终端总是只有项目目录的 shell；任务自己的 AI CLI 窗口点「Claude Code」之类的按钮才在旁边打开，只管这一个任务、开着的这一次
// （远程项目开不了 shell，就直接是任务的窗口）
const cliShown = id => !!savedMap('cli-shown')[id];
function setCliShown(id, on) {
  const m = savedMap('cli-shown'); if (on) m[id] = 1; else delete m[id];
  saveMap('cli-shown', m);
}
const showShellPane = p => !p.host;
const showCliPane = (p, c) => !!c && (!!p.host || cliShown(c.id));
async function toggleDrawer(show = $('#drawer').hidden, restoring, cli = false) {
  const dr = $('#drawer'); applyDock();
  if (!restoring) { drawerFor = drawerKey(); saveDrawerOpen(show); if (drawerTask()) setCliShown(drawerTask().id, show && cli); }
  if (!show) { dr.hidden = true; renderTabs(); return; }
  const p = projectOf(S.project);
  if (!p) { dr.hidden = true; return toast(_t('先建一个项目')); }
  if (p.host && !drawerTask()) { dr.hidden = true; return toast(_t('远程项目暂时开不了终端')); }
  dr.hidden = false; renderTabs();
  await mountDrawer(p);
}
// 底部分两半：左边是当前任务自己的 CLI 窗口（任务在 ADE 里跑才有），右边是项目目录的 shell（可以开好几个，用标签切）
const shellId = (path, n) => n ? `shell:${path}#${n}` : `shell:${path}`;
function shellTabs(path) {
  S.shellTabs ??= savedMap('shell-tabs');
  return S.shellTabs[path]?.length ? S.shellTabs[path] : [0];
}
function saveShellTabs(path, list) {
  S.shellTabs[path] = list;
  saveMap('shell-tabs', S.shellTabs);
}
// 每个项目看的是第几个 shell，重开 ADE 也记得
S.drawerOn = savedMap('shell-on');
function pickShell(path, n) { S.drawerOn[path] = n; saveMap('shell-on', S.drawerOn); }
const shellPick = p => { const tabs = shellTabs(p.path), on = S.drawerOn[p.path]; return tabs.includes(on) ? on : tabs[0]; };
let drawerA = null, drawerS = null;
function renderDtabs(p, c, on) {
  const tabs = p.host ? [] : shellTabs(p.path), sh = showShellPane(p), cl = showCliPane(p, c);
  $('#dpa').hidden = !cl; $('#dvg').hidden = !cl || !sh; $('#dps').hidden = !sh;
  $('#dpa [data-dock]').hidden = sh;
  $('#dxa').dataset.tip = sh ? _t('收起这个窗口，只留 shell') : _t('收起');
  const btn = $('#dcli'); btn.hidden = !c || cl || !sh;
  if (c) { btn.textContent = modelName(c.cli || 'claude'); btn.dataset.tip = `${_t('在旁边打开这个任务里')} ${modelName(c.cli || 'claude')} ${_t('自己的窗口')}`; }
  if (c) { $('#dta').textContent = c.title; $('#dsa').textContent = `${modelName(c.cli || 'claude')} ${_t('自己的窗口')}`; }
  setHtml($('#dtabs'), tabs.map((n, i) => `<button class="dtab${on === n ? ' on' : ''}" data-dtab="${n}" data-tip="${esc(p.path_display)}"><span>${tabs.length > 1 ? `shell ${i + 1}` : 'shell'}</span>${tabs.length > 1 ? `<i data-dtab-close="${n}">×</i>` : ''}</button>`).join('')
    + (p.host ? '' : `<button class="dtab add" data-dtab-new data-tip="${_t('再开一个 shell')}">+</button>`));
  $('#dsub').textContent = p.path_display;
}
async function mountDrawer(p, fresh, focusShell) {
  const c = drawerTask(), on = showShellPane(p) ? shellPick(p) : null, cl = showCliPane(p, c);
  try {
    renderDtabs(p, c, on);
    if (cl) { const was = drawerA; if (drawerA !== c.id) { $('#dha').innerHTML = ''; drawerA = c.id; } mountTerm(c.id, $('#dha'), focusShell || was === c.id); }
    else { $('#dha').innerHTML = ''; drawerA = null; }
    if (on != null) {
      const sid = shellId(p.path, on);
      if (fresh) { terms.get(sid)?.term.dispose(); terms.delete(sid); await invoke('close_shell', {id: sid}).catch(() => {}); }
      const id = await invoke('open_shell', {project: p.path, n: on});
      if (drawerS !== id || fresh) { $('#dhs').innerHTML = ''; drawerS = id; }
      mountTerm(id, $('#dhs'), cl && !focusShell && !fresh);
    } else { $('#dhs').innerHTML = ''; drawerS = null; }
  } catch (e) { toast(_t('打不开终端：') + e); }
}
// 换项目、换任务时，开着的抽屉跟着换
function followDrawer() {
  const p = projectOf(S.project), c = drawerTask();
  if ($('#drawer').hidden || !p) return;
  if (p.host && !c) { $('#drawer').hidden = true; drawerFor = null; return; }   // 远程的断了一下：连回来再照原样打开
  const on = showShellPane(p) ? shellPick(p) : null;
  if (drawerA !== (showCliPane(p, c) ? c.id : null) || drawerS !== (on == null ? null : shellId(p.path, on))) mountDrawer(p); else renderDtabs(p, c, on);
}
// 拖中间的竖条调左右宽度
document.addEventListener('mousedown', e => {
  if (e.target.id !== 'dvg') return;
  e.preventDefault();
  const box = $('#drawer .dsplit').getBoundingClientRect();
  const right = document.body.classList.contains('dock-r');
  const move = ev => { const pct = Math.max(20, Math.min(80, right ? (ev.clientY - box.top) / box.height * 100 : (ev.clientX - box.left) / box.width * 100)); document.documentElement.style.setProperty('--dsplit', pct + '%'); try { localStorage.setItem('dsplit', pct); } catch {} };
  const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up); };
  addEventListener('mousemove', move); addEventListener('mouseup', up);
});
try { const v = localStorage.getItem('dsplit'); if (v) document.documentElement.style.setProperty('--dsplit', v + '%'); } catch {}
document.addEventListener('click', e => {
  const p = projectOf(S.project); if (!p) return;
  const x = e.target.closest?.('[data-dtab-close]');
  if (x) {
    e.stopPropagation();
    const n = +x.dataset.dtabClose, list = shellTabs(p.path), id = shellId(p.path, n);
    if (list.length < 2) return;
    terms.get(id)?.term.dispose(); terms.delete(id); invoke('close_shell', {id}).catch(() => {});
    const i = list.indexOf(n), rest = list.filter(k => k !== n);
    saveShellTabs(p.path, rest);
    if (S.drawerOn[p.path] === n) pickShell(p.path, rest[Math.max(0, i - 1)]);
    return mountDrawer(p);
  }
  if (e.target.closest?.('[data-dtab-new]')) {
    const list = shellTabs(p.path), n = Math.max(...list) + 1;
    saveShellTabs(p.path, [...list, n]); pickShell(p.path, n);
    return mountDrawer(p, false, true);
  }
  const b = e.target.closest?.('[data-dtab]'); if (!b) return;
  pickShell(p.path, +b.dataset.dtab);
  mountDrawer(p, false, true);
});
// 拖上边沿调高度
document.addEventListener('mousedown', e => {
  if (!e.target.classList.contains('dgrip')) return;
  e.preventDefault();
  const startY = e.clientY, startH = $('#drawer').offsetHeight, startX = e.clientX, startW = $('#drawer').offsetWidth;
  const right = document.body.classList.contains('dock-r');
  const move = ev => {
    if (!right) return drawerHeight(Math.max(120, Math.min(innerHeight - 160, startH + startY - ev.clientY)));
    const w = Math.max(320, Math.min($('#work').clientWidth - 420, startW + startX - ev.clientX));
    document.documentElement.style.setProperty('--drawerw', w + 'px'); try { localStorage.setItem('drawer-w', w); } catch {}
  };
  const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up); };
  addEventListener('mousemove', move); addEventListener('mouseup', up);
});


// 新建项目：只要名字；代码目录可以一次选好几个，第一个是主目录，其余是关联目录；不选就放在 ~/.yolo/ade/<名字>
let pickedHost = null, pickedDirs = [];
function projectForm(inModal) {
  return `<div class="pform">
    <label class="fl"><span>${_t(`项目名`)}</span><input id="pname" placeholder="${_t(`比如：风控看板、新的小游戏`)}" maxlength="40" autocomplete="off"></label>
    <div class="fl"><span>${_t(`代码在哪`)}<em>${_t(`（可选）`)}</em></span><div id="pdirs">${dirList(pickedDirs, 'pd')}</div>
      <p class="hint" id="phint"></p></div>
    <div class="foot">${inModal ? _t('<button class="ghost" data-close-modal>取消</button>') : ''}<button class="primary" data-create>${_t(`创建项目`)}</button></div></div>`;
}
// 目录列表（新建项目和「关联目录」弹窗共用），kind 区分是哪张表；新建项目时第一个是主目录
function dirList(dirs, kind) {
  const main = kind === 'pd';
  return `<div class="dlist">${dirs.map((d, i) => `<div class="drow">${icon('folder')}<code>${esc(d)}</code>${main && dirs.length > 1 ? (i === 0 ? _t('<span class="dmain">主目录</span>') : `<button class="link" data-pd-main="${i}${_t(`">设为主目录`)}</button>`) : ''}<button class="link danger" data-${kind}-del="${i}${_t(`">去掉`)}</button></div>`).join('')}
    <button class="ghost sm" data-${kind}${_t(`-add data-tip="按住 ⌘ 可以一次选好几个">`)}${icon('folder')}${dirs.length ? _t('再选') : _t('选文件夹')}</button></div>`;
}

function updateWhere() {
  const hint = $('#phint'); if (!hint) return;
  $('#pdirs').innerHTML = dirList(pickedDirs, 'pd');
  const name = $('#pname')?.value.trim() || _t('项目名');
  const clash = pickedDirs[0] ? dirClash(pickedDirs[0]) : {};
  hint.textContent = !pickedDirs.length ? `${_t(`不选就在`)} ${S.root}/${name} ${_t(`新建一个。前端、后端分开放的，一次把几个文件夹都选上（按住 ⌘），任务里都能改。`)}`
    : clash.same ? `${_t(`项目「`)}${clash.same.name}${_t(`」也用这个文件夹。可以再建一个，两个项目的任务各管各的，改的是同一份代码。`)}`
    : clash.inside ? `${_t(`这个文件夹在项目「`)}${clash.inside.name}${_t(`」里面。可以建，两个项目的任务各管各的，但改的是同一份代码。`)}`
    : clash.contains ? `${_t(`项目「`)}${clash.contains.name}${_t(`」在这个文件夹里面。可以建，两个项目的任务各管各的，但改的是同一份代码。`)}`
    : pickedDirs.length > 1 ? _t('任务在主目录里开，其他几个目录也都能改。ADE 只显示你在这里新开的任务，以前的会话不会混进来。')
    : _t('ADE 只显示你在这里新开的任务，以前的会话不会混进来。');
}

// 选的文件夹和已有项目的关系：同一个（不让建）、在某个项目里面、包含某个项目
function dirClash(dir) {
  const d = dir.replace(/\/+$/, ''), ps = (S.overview?.projects || []).filter(p => !p.host);
  return {
    same: ps.find(p => p.path === d),
    inside: ps.find(p => d.startsWith(p.path + '/')),
    contains: ps.find(p => p.path.startsWith(d + '/')),
  };
}
function mountProjectForm() { pickedHost = null; pickedDirs = []; updateWhere(); $('#pname')?.focus(); }
// 机器列表变了：重画表单，已经填的名字留着
function refreshProjectForm() {
  const name = $('#pname')?.value;
  if (name === undefined) return;
  if ($('#modal').hidden) { $('#body').dataset.key = ''; renderBody(); } else { modal(`<h3>${_t(`新建项目`)}</h3>${projectForm(true)}`); }
  $('#pname').value = name; updateWhere();
}

async function createProject() {
  const name = $('#pname').value.trim();
  if (!name && !pickedDirs.length) { $('#pname').focus(); return toast(_t('先给项目起个名字')); }
  try {
    const btn = $('[data-create]'); btn.disabled = true; btn.textContent = _t('创建中…');
    const id = await invoke('create_project', {name, dir: pickedDirs[0] ?? null, host: null, dirs: pickedDirs.slice(1)});
    S.project = id; lastOverview = '';
    await refreshOverview();   // 读到新项目再关弹窗：这段时间按钮一直写着「创建中…」
    pickedHost = null; pickedDirs = []; closeModal();
    S.sel = null; renderTabs(); $('#body').dataset.key = ''; renderBody();
  } catch (e) {
    toast(_t('创建失败：') + e);
    const btn = $('[data-create]'); if (btn) { btn.disabled = false; btn.textContent = _t('创建项目'); }
  }
}

function welcome() {
  return `<div class="welcome"><h3>${_t(`先建个项目`)}</h3>
    <p class="lead">${_t(`起个名字就行，目录可以不选。建好之后说说要做什么，ADE 会叫模型来做。`)}</p>${projectForm(false)}</div>`;
}

// ---------- 内置终端 ----------
const terms = new Map(); // 任务 id → {term, fit, el, queue, opened}

// 下面的 shell 用侧栏的底色，跟上面 agent 自己的窗口一眼分得开
// 经典配色在终端里也用它们原版的 16 色（黑 红 绿 黄 蓝 紫 青 白，后 8 个是亮色）
const ANSI = Object.fromEntries(Object.entries({
  dracula: '21222C FF5555 50FA7B F1FA8C BD93F9 FF79C6 8BE9FD F8F8F2 6272A4 FF6E6E 69FF94 FFFFA5 D6ACFF FF92DF A4FFFF FFFFFF',
  nord: '3B4252 BF616A A3BE8C EBCB8B 81A1C1 B48EAD 88C0D0 E5E9F0 7B88A1 BF616A A3BE8C EBCB8B 81A1C1 B48EAD 8FBCBB ECEFF4',
  tokyo: '15161E F7768E 9ECE6A E0AF68 7AA2F7 BB9AF7 7DCFFF A9B1D6 5A648C F7768E 9ECE6A E0AF68 7AA2F7 BB9AF7 7DCFFF C0CAF5',
  gruvbox: '282828 CC241D 98971A D79921 458588 B16286 689D6A A89984 928374 FB4934 B8BB26 FABD2F 83A598 D3869B 8EC07C EBDBB2',
}).map(([k, v]) => { const n = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white']; return [k, Object.fromEntries(v.split(' ').map((c, i) => [i < 8 ? n[i] : 'bright' + n[i - 8][0].toUpperCase() + n[i - 8].slice(1), '#' + c]))]; }));
function termTheme(shell) {
  const v = n => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
  const dark = document.documentElement.dataset.theme === 'dark' || (!document.documentElement.dataset.theme && matchMedia('(prefers-color-scheme: dark)').matches);
  return {
    background: v(shell ? '--side' : '--bg'), foreground: v('--ink'), cursor: v('--blue'), cursorAccent: v(shell ? '--side' : '--bg'), selectionBackground: dark ? v('--wash') : '#c9d6ff', ...ANSI[document.documentElement.dataset.skin],
    ...(dark ? {} : {black: '#1f2329', brightBlack: '#8f959e', white: '#8f959e', brightWhite: '#646a73', yellow: '#b26a00', brightYellow: '#9a6700'}),
  };
}

function ensureTerm(id) {
  let t = terms.get(id);
  if (t) return t;
  const term = new Terminal({fontFamily: 'ui-monospace, SFMono-Regular, Menlo, "PingFang SC", monospace', fontSize: 13, lineHeight: 1.2, cursorBlink: true, scrollback: 5000, theme: termTheme()});
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  const el = Object.assign(document.createElement('div'), {className: 'termbox'});
  t = {term, fit, el, queue: [], opened: false, seen: Date.now()};
  terms.set(id, t);
  term.onData(data => invoke('pty_write', {id, data}).catch(() => {}));
  term.onResize(({cols, rows}) => invoke('pty_resize', {id, cols, rows}).catch(() => {}));
  // 先重放已有输出，再接后面的事件：按 seq 去重，不重不漏
  invoke('pty_snapshot', {id}).then(snap => {
    const seq = snap ? snap[1] : 0;
    if (snap) term.write(snap[0]);
    t.queue.filter(p => p.seq > seq).forEach(p => term.write(p.data));
    t.queue = null;
  });
  let pending = false;
  new ResizeObserver(() => {
    if (pending || !t.el.isConnected) return;
    pending = true;
    requestAnimationFrame(() => { pending = false; try { t.fit.fit(); } catch {} });
  }).observe(el);
  return t;
}

// 不支持带着问题启动的模型：等它的界面安静 1.5 秒（最多 20 秒），再把问题输进去
// 省内存：5 分钟没摆出来过的终端，前端这份拆掉（后端的终端照常跑；再打开时从后端重放，内容不丢）
setInterval(() => {
  const now = Date.now();
  for (const [id, t] of terms) {
    if (t.el.isConnected || now - (t.seen ?? now) < 5 * 60_000 || !convOf(id) || id.startsWith('shell:')) continue;
    try { t.term.dispose(); } catch {}
    terms.delete(id);
  }
}, 60_000);
function mountTerm(id, host, noFocus) {
  const t = ensureTerm(id);
  t.seen = Date.now();
  const shell = host.id === 'dhs';
  if (t.shell !== shell) { t.shell = shell; t.term.options.theme = termTheme(shell); }
  if (t.el.parentNode !== host) host.append(t.el);
  if (!t.opened) { t.term.open(t.el); t.opened = true; }
  requestAnimationFrame(() => { try { t.fit.fit(); } catch {} if (!noFocus) t.term.focus(); });
}

T.event.listen('pty-output', ({payload: p}) => {
  const t = terms.get(p.id);
  if (!t) return;
  if (t.queue) t.queue.push(p); else t.term.write(p.data);
});
// 检测时每试完一个模型推一次：换上这台机器的最新列表，还在试的打转
// 后台的事（比如 CLI 自动升级了）告诉一声
T.event.listen('notice', ({payload}) => toast(String(payload)));
T.event.listen('models-progress', ({payload: p}) => {
  const host = p.host ?? '';
  S.models = S.models.filter(m => (m.host ?? '') !== host).concat(p.models);
  S.trying = new Set(p.trying);
  renderPop(); renderSettings();
  refreshPick();
});

T.event.listen('pty-exit', ({payload: p}) => {
  if (p.id.startsWith('shell:')) { terms.get(p.id)?.term.write(_t('\r\n\x1b[90m—— shell 已退出，点右上角 ↻ 重开 ——\x1b[0m\r\n')); return; }
  terms.get(p.id)?.term.write(_t('\r\n\x1b[90m—— 已退出 ——\x1b[0m\r\n'));
  // 终端关了：之前的「出错了 / 没动静」红标、「在想…」都不再算（后端只推开着的终端，不会来清它）
  if (S.live[p.id]) { delete S.live[p.id]; renderItems(); }
  lastOverview = ''; refreshOverview(); refreshDetail();
});

// ---------- 交互 ----------
function open(id) {
  const tab = tabOf(id);
  S.tabs = S.tabs.filter(x => tabOf(x) === x || x === tab);   // 以前单开的子任务标签页收掉
  if (!S.tabs.includes(tab)) S.tabs.push(tab);
  if (S.tabs.length > 8) S.tabs.splice(S.tabs.findIndex(x => x !== tab), 1);
  S.sel = id; lastDetail = '';
  rememberSel(id);
  renderItems(); renderTabs(); refreshDetail();
}
// 跳到某个任务：不在当前项目里就先切过去
function goTask(id) {
  const p = convOf(id)?.project;
  if (p && p !== S.project) { S.project = p; renderRail(); }
  open(id);
}
// 每个项目最后选中的任务：换回这个项目时打开它（存在本机，重开 ADE 也记得）
function projSel() { return savedMap('proj-sel'); }
function rememberSel(id) {
  const p = convOf(id)?.project; if (!p) return;
  const all = projSel(); all[p] = id; localStorage.setItem('proj-sel', JSON.stringify(all));
}

// 新任务：没开着任务时右边本来就是输入框，聚焦它；开着任务时开一个「新任务」标签
function newTask() {
  if (!S.sel && $('#prompt')) return $('#prompt').focus();
  open('new');
}

// 开任务只开一次：回车按两下、按住回车、按钮和回车一起，都只算一次
let starting = false;
async function start(prompt) {
  if (!S.project || starting) return;
  starting = true;
  // 没开成：附件放回去（不然输入框里的「[图1]」对不上图）
  const ak = mainKey(), attSnap = (S.atts[ak] ?? []).slice();
  const putBack = () => { if (attSnap.length && !(S.atts[ak]?.length)) { S.atts[ak] = attSnap; renderAtts(); } };
  prompt = await withMentions(withAtts(prompt), null);
  try {
    const p = projectOf(S.project), d = coordNow(), h = d && !p?.host && hostOf(d.host);
    let remote = null;
    if (h) remote = await prepareRemote(p, h);
    if (h && !remote) { putBack(); return; }
    const req = {project: S.project, prompt, coordinate: true, perm: S.perm.new ?? (d?.cli === 'agy' ? 'bypassPermissions' : 'auto'), cli: d?.cli ?? null, model: d?.model ?? null, effort: d?.effort ?? null, ultra: !!S.ultra?.new && canUltra(d), host: h ? h.id : null, remoteDir: remote?.dir ?? null};
    const {id, typed} = await invoke('start_conversation', {req});
    // 只管这一个任务：下一个新任务从关着开始
    if (S.ultra?.new) { S.ultra[id] = req.ultra; S.ultra.new = false; }
    saveDraft('new:' + (req.project ?? ''), '');
    if (S.bridge && S.newRecept?.on) invoke('reception_create', {main: id, name: S.newRecept.name || '', bot: S.newRecept.bot || '', duty: ''}).then(() => refreshOverview()).catch(e => toast(_t('接待没开成：') + e));
    closePop();
    const t = ensureTerm(id);
    if (!$('#drawer').hidden) saveDrawerOpen(true, 't:' + id);   // 新任务页上开着的终端，开成任务后接着开着
    S.tabs = S.tabs.filter(x => x !== 'new');
    lastOverview = '';
    await refreshOverview();
    open(id);
  } catch (e) { putBack(); toast(_t('启动失败：') + e); }
  finally { starting = false; }
}

// 远程跑之前：在那台机器上把仓库 clone / 更新到同一个分支。返回准备结果；准备不了返回 null
async function prepareRemote(p, h) {
  const btn = $('[data-start="prompt"]'), label = btn?.textContent;
  document.querySelectorAll('[data-start]').forEach(b => b.disabled = true);
  if (btn) btn.textContent = `${_t(`正在准备`)} ${h.name} ${_t(`上的代码…`)}`;
  try {
    const r = await invoke('prepare_remote', {project: p.id, host: h.id});
    const repo = r.dir.split('/handoff/')[1]?.split('/')[0] ?? '';
    const stop = {busy: `${h.name} ${_t(`上这个仓库正在交接跑，先「收回本机」或「暂停」再开`)}`, clone: `${h.name} ${_t(`拉不下这个仓库，看看那台机器有没有这个 git 地址的权限`)}`}[r.state];
    if (stop) { toast(stop); return null; }
    const notes = [
      {dirty: `${h.name} ${_t(`的 ~/handoff/`)}${repo} ${_t(`里有没提交的改动，没切分支，接着用那边现在的代码（`)}${r.head}）`,
       nobranch: `${r.branch} ${_t(`分支还没推到 origin，`)}${h.name} ${_t(`上用的是`)} ${r.head}`,
       diverged: `${h.name} ${_t(`上的`)} ${r.branch} ${_t(`和 origin 分叉了，没动它，用的是那边现在的代码（`)}${r.head}）`}[r.state],
      (r.local_dirty || r.local_ahead) && `${_t(`本机还有`)} ${[r.local_dirty && `${r.local_dirty} ${_t(`个文件没提交`)}`, r.local_ahead && `${r.local_ahead} ${_t(`个提交没推送`)}`].filter(Boolean).join('、')}，${h.name} ${_t(`上看不到`)}`,
    ].filter(Boolean);
    if (notes.length) toast(notes.join('；'));
    return r;
  } catch (e) { toast(_t('准备不了：') + e); return null; }
  finally { document.querySelectorAll('[data-start]').forEach(b => b.disabled = false); if (btn) btn.textContent = label; }
}

// 内容没变就不碰 DOM（避免闪、避免打断正在点的东西）
let stick = true;
// 任务页的对话区是「倒着排」的（flex-direction: column-reverse）：滚动起点就是最底下，新内容来了浏览器自己贴底，
// 不靠脚本追（WebView 里尺寸变化通知会晚一拍，脚本追底会跳）。这里的「离底多远」两种排法都算对
const gapOf = b => b.classList.contains('chat') ? Math.abs(Math.min(0, b.scrollTop)) : b.scrollHeight - b.scrollTop - b.clientHeight;
const toBottom = b => { b.scrollTop = b.classList.contains('chat') ? 0 : b.scrollHeight; };
// 人正在往上翻（刚拨过滚轮 / 触控板 / 按过往上的键）：这一小会儿谁都不许把页面拉回底
let upAt = 0;
// 还没真正离开底部（只是蹭了一下）的，很快就接着跟，免得攒一大段再跳下去
const climbing = () => Date.now() - upAt < (stick ? 250 : 800);
function follow() { const b = $('#body'); if (stick && b && !climbing()) toBottom(b); }
// 往上翻着看的时候来了新内容：输入框上面出一个「有新内容」，点了回到底部、接着贴底
function showNewBtn() {
  const b = $('#body'), rb = $('#resume .rbox'); if (!b || !rb) return;
  const away = gapOf(b) > (stick ? 120 : 40);   // 没在跟着最新的走、下面又有东西被挡住：就给「回到最新」
  let n = $('#newbtn');
  if (!away) { n?.remove(); return; }
  if (!n) { rb.insertAdjacentHTML('afterbegin', `<button id="newbtn" class="tolatest">${icon('down')}${_t(`回到最新`)}</button>`); n = $('#newbtn'); n.onclick = () => { upAt = 0; stick = true; toBottom(b); n.remove(); }; }
}
{
  const b = $('#body');
  // 只有人自己滚（滚轮、触控板、按键、拖滚动条）才改「贴底」；页面重画时内容一缩一涨引起的滚动不算，不然新内容来了不往下跟
  // 停止跟随只认「往上翻」：往下滑、点一下的同时来了新内容，离底一下子变远，那不是人要离开底部
  let touched = 0, holding = false, dragged = false, downAt = null, edge = false, rest = 0;
  const mark = () => { touched = Date.now(); };
  b.addEventListener('wheel', e => { mark(); if (e.deltaY < 0) upAt = touched; else if (e.deltaY > 0) upAt = 0; }, {passive: true});
  b.addEventListener('touchmove', () => { mark(); upAt = touched; }, {passive: true});
  b.addEventListener('keydown', e => { mark(); if (['ArrowUp', 'PageUp', 'Home'].includes(e.key) || (e.key === ' ' && e.shiftKey)) upAt = touched; }, {passive: true});
  b.addEventListener('pointerdown', e => { holding = true; dragged = false; downAt = [e.clientX, e.clientY]; mark(); }, {passive: true});
  // 松手不一定有 pointerup：拖图片、拖文字时系统接管，只给「取消」；切走窗口什么都不给。漏了一次就会一直当成按着、再也不跟
  const release = () => { if (holding) { holding = false; mark(); } };
  for (const t of ['pointerup', 'pointercancel', 'dragend', 'blur']) window.addEventListener(t, release, {passive: true});
  window.addEventListener('pointermove', e => {
    if (!e.buttons) release(); else if (holding && Math.hypot(e.clientX - downAt[0], e.clientY - downAt[1]) > 4) dragged = true;
    // 拖滚动条不一定有按下的通知：看鼠标是不是在对话区右边那一条上
    const q = b.getBoundingClientRect(); edge = e.clientX > q.right - 40 && e.clientX <= q.right + 4 && e.clientY >= q.top && e.clientY <= q.bottom;
  }, {passive: true});
  // 上一次看到的离底距离：下面的状态框 / 卡片 / 输入框变高把对话区挤矮之前，人是不是在最底下
  let lastGap = 0;
  // 不是人在滚、人又停在最底下：不管是谁把它挪开了（内容一缩一涨、尺寸通知晚一拍），这一帧就拉回去，不等下面的兜底（晚了就看得见一跳）
  b.addEventListener('scroll', () => {
    const own = holding || Date.now() - touched < 800, gap = gapOf(b);
    // 离开底部只认人的动作（往上拨、按键、按着拖、拖滚动条），而且真的往上走了一段。
    // 页面自己重画、下面的进展栏一缩一涨也会让位置往上挪，那不是人要离开
    const up = (climbing() || (holding && dragged) || edge) && rest - b.scrollTop > 8;
    // 离底多近才算「在最底下」：往上翻的人翻开一点点就算离开了，往下滑的人差一点也算到底了
    if (gap <= 8) { stick = true; if (gap <= 1) rest = b.scrollTop; }
    else if (up) stick = false;
    else if (own && !climbing() && gap <= 40) stick = true;
    else if (stick && !own && !climbing() && gap > 4) toBottom(b);
    lastGap = gapOf(b); showNewBtn();
  });
  // 兜底：人最后是停在最底下的（没往上翻），过一会儿发现不在底了（不管是什么挤的），拉回去。人正在滚的时候不动
  // 每一帧画之前看一眼：人停在最底下、没在自己滚，就贴回底。内容整段重画时一删一加、下面的状态框变高把对话区挤矮，
  // 浏览器会先把滚动位置截短；等滚动事件 / 尺寸通知再拉回去就晚了一帧，看得见一跳、还会被输入框盖住最后几行
  // 最后一下是往上拨的、只挪了几像素：先不动它（可能正慢慢往上翻），有新内容来了再跟
  const pin = () => { if (stick && !holding && !climbing() && !document.hidden && Date.now() - touched > 250 && gapOf(b) > (upAt === touched ? 8 : 1)) toBottom(b); requestAnimationFrame(pin); };
  requestAnimationFrame(pin);
  // 内容变高、或者底下输入框 / 卡片变高把它挤矮了，都接着贴底
  // 里面内容的高度一变就贴底（长消息插进去之后才折叠、样式后套上这种，元素没增减但高度变了，也要跟上）
  const ro = new ResizeObserver(() => { if (!climbing() && (stick || lastGap <= 1)) { stick = true; toBottom(b); } lastGap = gapOf(b); });
  ro.observe(b);
  let watched = null;
  const below = new Set();
  const watchPage = () => {
    const pg = b.firstElementChild; if (pg && pg !== watched) { if (watched) ro.unobserve(watched); ro.observe(pg); watched = pg; }
    // 对话区下面那几块（状态、要你做的、输入框）变高也要贴底
    for (const el of ['#live', '#todocard', '#resume'].map(q => $(q)).filter(Boolean)) if (!below.has(el)) { below.add(el); ro.observe(el); }
  };
  new MutationObserver(() => { watchPage(); follow(); }).observe(b, {childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'style', 'open', 'hidden']});
  watchPage();
}
// 只在内容真的变了才换（每秒走的计时不算变化，由计时器自己更新），免得刷新太勤把正要点的按钮换掉
function setHtml(el, html) {
  if (!el) return;
  const key = html.replace(/(data-tick="\d+"[^>]*>)[^<]*/g, '$1');
  if (el.dataset.html !== key) { el.dataset.html = key; keepUi(el, () => { el.innerHTML = html; }); }
}
// 一块要整个重画（数据到了、状态变了）：先记下你正在打字的框（和光标）、滚到哪、哪些折叠是打开的，画完放回去。
// 不然你刚点进去的输入框、刚展开的一节，一刷新就没了
function keepUi(el, redraw) {
  const a = document.activeElement;
  const inside = a && a !== el && el.contains(a);
  const many = el.getElementsByTagName('*').length > 600;
  const path = n => { const p = []; for (; n && n !== el; n = n.parentElement) p.unshift([...n.parentElement.children].indexOf(n)); return p; };
  const sig = n => {
    if (n.id) return '#' + CSS.escape(n.id);
    const attrs = [...n.attributes].filter(x => x.name.startsWith('data-') && !['data-html', 'data-tip', 'data-tip-sub', 'data-tick'].includes(x.name));
    return attrs.length ? n.tagName.toLowerCase() + attrs.map(x => `[${x.name}="${CSS.escape(x.value)}"]`).join('') : null;
  };
  const summary = d => d.querySelector(':scope > summary')?.textContent.trim() ?? '';
  const focus = inside ? {sig: sig(a), path: path(a), tag: a.tagName, s: a.selectionStart, e: a.selectionEnd} : null;
  const scrolls = many ? [] : [...el.querySelectorAll('*')].filter(n => n.scrollTop || n.scrollLeft).map(n => ({sig: sig(n), path: path(n), tag: n.tagName, t: n.scrollTop, l: n.scrollLeft}));
  const opens = many ? [] : [...el.querySelectorAll('details')].map(d => [summary(d), d.open]);
  const selfScroll = [el.scrollTop, el.scrollLeft];
  redraw();
  const find = x => { const bySig = x.sig && el.querySelector(x.sig); if (bySig) return bySig; const n = x.path.reduce((n, i) => n?.children[i], el); return n?.tagName === x.tag ? n : null; };
  // 折叠：同一个标题的放回原来开 / 关
  if (opens.length) { const m = new Map(opens); el.querySelectorAll('details').forEach(d => { const o = m.get(summary(d)); if (o != null) d.open = o; }); }
  for (const x of scrolls) { const n = find(x); if (n) { n.scrollTop = x.t; n.scrollLeft = x.l; } }
  [el.scrollTop, el.scrollLeft] = selfScroll;
  if (focus) {
    const n = find(focus);
    if (n && n !== document.activeElement) {
      n.focus({preventScroll: true});
      if (focus.s != null && 'setSelectionRange' in n) try { n.setSelectionRange(focus.s, focus.e); } catch {}
    }
  }
}
// 换过厂商的任务：之前那几段对话折在最上面，点开能翻；中间一条线写清从哪换成了谁
S.earlier = {}; S.earlierOpen = new Set();
async function renderEarlier(c) {
  const box = $('#earlier'); if (!box) return;
  if (!(c.id in S.earlier)) {
    S.earlier[c.id] = [];
    S.earlier[c.id] = await invoke('earlier_parts', {id: c.id}).catch(() => []);
    if (S.detail?.conversation?.id !== c.id) return;
  }
  // 之前那段一句话都没有（刚开就换了）就不摆出来
  const parts = S.earlier[c.id].filter(p => p.messages.some(m => m.role === 'user' || m.role === 'assistant'));
  if (!parts.length) return setHtml(box, '');
  const open = S.earlierOpen.has(c.id);
  const rounds = p => p.messages.filter(m => m.role === 'user' && !m.text.startsWith('[ADE · ')).length;
  const who = p => modelName(p.cli);
  const body = p => p.messages.filter(m => m.role === 'user' || m.role === 'assistant').map(m => m.role === 'user'
    ? `<div class="msg user"><div class="bubble">${userBubble(m.text.length > 600 ? m.text.slice(0, 600) + '…' : m.text)}</div>${userImgs(m.text)}</div>`
    : `<div class="msg assistant"><div class="body">${md(m.text)}</div></div>`).join('');
  setHtml(box, parts.map((p, i) => `<div class="earlier">
    <button class="earlierhead" data-earlier="${c.id}">${icon(open ? 'chevron' : 'right')}${_t('之前用')} ${esc(who(p))} ${rounds(p) ? `${_t('聊了')} ${rounds(p)} ${_t('轮')}` : _t('做了一段')}<span>${open ? _t('收起') : _t('展开看')}</span></button>
    ${open ? `<div class="earlierbody">${body(p)}</div>` : ''}
    <div class="earlierline"><span>${_t('从这里起换成')} ${esc(modelName(i + 1 < parts.length ? parts[i + 1].cli : c.cli))} ${_t('接着做')}</span></div></div>`).join(''));
}
// 往下翻过了自己说的话：最上面钉一条「你刚才说的」，长的只显示两行、能展开，点字跳回原处
let stickAt = null;
function updStick() {
  const bar = $('#stickq'), body = $('#body'); if (!bar || !body) return;
  const top = body.getBoundingClientRect().top;
  const past = [...document.querySelectorAll('#msgs .msg.user')].filter(u => u.getBoundingClientRect().bottom < top + 4).at(-1);
  if (!past) { stickAt = null; bar.hidden = true; return; }
  const text = past.querySelector('.bubble')?.innerText.trim() ?? '';
  if (!text) { bar.hidden = true; return; }
  if (stickAt !== past || bar.hidden) {
    stickAt = past; bar.hidden = false; bar.classList.remove('open');
    bar.innerHTML = `<div class="sq"><span class="sqt" data-sq-jump title="${esc(_t('点一下跳回这句'))}">${esc(text)}</span><button class="link" data-sq-more hidden>${_t('展开')}</button></div>`;
    const t = bar.querySelector('.sqt'), more = bar.querySelector('[data-sq-more]');
    if (t.scrollHeight > t.clientHeight + 2) more.hidden = false;
  }
}
document.addEventListener('scroll', e => { if (e.target.id === 'body') requestAnimationFrame(updStick); }, true);
document.addEventListener('click', e => {
  if (e.target.closest('[data-sq-more]')) {
    const bar = $('#stickq'), open = bar.classList.toggle('open');
    e.target.closest('[data-sq-more]').textContent = open ? _t('收起') : _t('展开'); return;
  }
  if (e.target.closest('[data-sq-jump]') && stickAt?.isConnected) {
    const body = $('#body'), off = stickAt.getBoundingClientRect().top - body.getBoundingClientRect().top;
    upAt = Date.now();
    body.scrollTo({top: body.scrollTop + off - 12, behavior: 'smooth'});
  }
});
// 消息：连着的几段回复合成一条（只有一个「Claude 几点」）。按组认：前面一样的组留着，只换掉后面不一样的
// 用户的话前面带了 ADE 的说明更新（「[ADE · Updated instructions…] … --- 你的话」）：只显示你的话；Claude Code 包的粘贴标记也去掉
function ownWords(t) {
  t = t.replace(/<\/?pasted_content[^>]*>/g, '').trim();
  if (t.startsWith('[ADE · Updated instructions')) { const i = t.lastIndexOf('\n---\n'); t = i >= 0 ? t.slice(i + 5).trim() : ''; }
  // @ 别的任务时 ADE 在后面补的那段背景：气泡里不显示
  const k = t.indexOf('\n\n[ADE · 提到的任务]'); if (k >= 0) t = t.slice(0, k).trim();
  return t;
}
// ADE 转给主 agent 的子任务进展里，每条是谁、什么事：「8 位 id「研发」 交回了：…」，老格式「「研发」（8 位 id）阶段进展」
function noteWho(t) {
  const body = t.replace(/^\[ADE · [^\]]*\]\s*/, ''), out = [];
  const re = /([0-9a-f]{8})「([^」]*)」\s*(阶段进展|交回了|处理了消息|在问|停下来了|的终端关了|在等用户确认|等的确认用户已经处理了)|「([^」]*)」[（(]([0-9a-f]{8})[）)]\s*(阶段进展)/g;
  const ms = [...body.matchAll(re)];
  ms.forEach((m, i) => {
    const short = m[1] ?? m[5], role = m[2] ?? m[4], what = m[3] ?? m[6];
    const rest = body.slice(m.index + m[0].length, ms[i + 1]?.index ?? body.length).replace(/^[（(][^）)]*[）)]/, '').replace(/^[：:\s]+/, '').replace(/（(验收|ade send|ade read)[^）]*）|[；;]\s*$/g, '').trim();
    const same = out.find(x => x.short === short && x.what === what);
    if (same) same.text = rest.slice(0, 200) || same.text; else out.push({short, role, what, text: `「${role}」${what}${rest ? '：' + rest.slice(0, 200) : ''}`});
  });
  return out;
}
function renderMsgs(d, c, fresh) {
  const box = $('#msgs'); if (!box) return;
  const refocus = ADE.keep();
  d = {...d, messages: (d.messages ?? []).map(m => m.role === 'user' ? {...m, text: ownWords(m.text)} : m).filter(m => m.role !== 'user' || m.text)};
  // 认一条消息：开头、结尾都算上（同一时刻改了后半段结论、长度又刚好一样的也认得出变了）
  const keyOf = m => (m.trwait ? 'w' : m.raw ? 't' : '') + m.role + m.at + ':' + m.text.length + m.text.slice(0, 40) + m.text.slice(-40) + (m.ade ? '|a' + m.ade.map(b => (b.sent?.at ?? '') + (b.done ? 'd' : '') + Object.keys(b.tr ?? {}).length).join('.') : '') + (m.ran ? `|r${m.ran.length}.${m.ran.filter(s => s.done).length}.${m.ran.map(s => s.sum ?? '').join('')}` : '');
  picShown = new Set(d.messages.flatMap(m => m.role === 'image' || m.role === 'user-image' ? [m.text] : m.role === 'user' ? [...String(m.text).matchAll(ATT_RE)].map(x => x[3].trim()).filter(isImgPath) : []).map(absOf));
  const groups = [];
  for (const m of d.messages) {
    const g = groups.at(-1);
    const role = m.role === 'user' && m.text.startsWith('[ADE · ') ? 'note' : m.role === 'assistant' && /^API Error: /.test(m.text) ? 'apierr' : m.role;
    if (g && ((role === 'assistant' && g.role === 'assistant') || (role === 'image' && g.role === 'image') || (role === 'user-image' && g.role === 'user-image'))) { g.parts.push(m); g.key += '|' + keyOf(m); }
    else groups.push({role, at: m.at, parts: [m], key: keyOf(m)});
  }
  // 你的话后面跟了 Claude 记下的图：这条要重画（气泡下面就不再摆同一张图）
  const keys = groups.map((g, i) => g.key + (g.role === 'user' && groups[i + 1]?.role === 'user-image' ? '|ui' : ''));
  const old = fresh ? [] : (box._keys ?? []);
  if (!keys.length) {
    box._keys = [];
    return setHtml(box, c.terminal ? '' : `<div class="empty">${!['claude', 'codex', 'agy'].includes(c.cli) ? `${esc(modelName(c.cli))} ${_t(`的对话记录还读不了，在下面的终端里看（⌘J）`)}` : _t('还没有消息')}</div>`);
  }
  if (!old.length) { box.innerHTML = ''; delete box.dataset.html; }
  let oldKeys = old;
  // 只显示最近 N 条：来了新消息，最前面的一条掉出去，整串往前挪一格。这时只删掉前面掉出去的那几条，
  // 不整页重画（重画时页面先变矮，正往上翻着看的会被弹回最上面）
  if (oldKeys.length && oldKeys[0] !== keys[0]) {
    const d = oldKeys.indexOf(keys[0]);
    if (d > 0 && box.children.length === oldKeys.length && oldKeys.slice(d).every((k, i) => i >= keys.length || k === keys[i])) {
      const bb = $('#body'), first = box.children[d], before = first && bb ? first.getBoundingClientRect().top : 0;
      for (let i = 0; i < d; i++) box.firstElementChild.remove();
      // 删掉的在上面：把滚动位置往回补，眼前看的那段不动
      if (first && bb && !stick) bb.scrollTop += first.getBoundingClientRect().top - before;
      oldKeys = oldKeys.slice(d);
    }
  }
  let same = 0;
  while (same < oldKeys.length && same < keys.length && oldKeys[same] === keys[same]) same++;
  // 还是要整段重画时：记下眼前看的那条和它离顶上多远，画完放回原处
  const bodyEl = $('#body');
  let anchor = null;
  if (!fresh && !stick && bodyEl && same < oldKeys.length) {
    const top = bodyEl.getBoundingClientRect().top;
    const kids = [...box.children], i = kids.findIndex(el => el.getBoundingClientRect().bottom > top);
    if (i >= 0 && i < oldKeys.length) anchor = {key: oldKeys[i], off: kids[i].getBoundingClientRect().top - top, scroll: bodyEl.scrollTop};
  }
  // 只有最后一条变了（它正在往下写）：原地换内容，不删节点重建（选中的字、代码块滚到哪、展开状态都不丢）
  const inPlace = oldKeys.length === keys.length && same === keys.length - 1 && box.children.length === keys.length;
  if (!inPlace) while (box.children.length > same) box.lastElementChild.remove();
  const ranOf = g => { const all = g.parts.flatMap(p => p.ran ?? []); return editsHtml(all) + ranHtml(all); };
  const parts = groups.slice(same).map((g, j) => {
    const own = msgHtml(g, j);
    // 你说完它没说话就直接动手的、看图之后接着做的：步骤跟在这条下面
    return g.role === 'assistant' || !g.parts.some(p => p.ran) ? own : /^<div class="msg (compactline|imgs)/.test(own) ? `<div class="msg">${own}${ranOf(g)}</div>` : own.replace(/<\/div>\s*$/, () => `${ranOf(g)}</div>`);
  });
  function msgHtml(g, j) {
    // 打的 / 命令：右边一枚等宽字体的命令胶囊；命令的输出接在下面，灰色小字
    // 不是你说的、可以点开看全文的：一行小字
    const fold = (ic, head, one, body) => `<div class="msg fired"><details data-fired="${esc(g.key)}"><summary>${icon(ic)}<span>${esc(head)}</span><b>${esc(one)}</b>${icon('right')}</summary><div class="firedbody">${md(body)}</div></details></div>`;
    // 子代理交回的报告、别的会话发来的消息：第一行是谁，下面是正文
    if (g.role === 'relayed') {
      const [head, ...rest] = g.parts[0].text.split('\n'), body = rest.join('\n').trim(), from = g.parts[0].from;
      // 别的任务、别的会话发来的：跟你说的分开，放左边，整段摆出来
      if (from && from !== 'ade') return `<div class="msg brief peer"><div class="who">${icon('users')}${convOf(from) ? `<button class="link" data-open="${esc(from)}" data-tip="${_t('打开这个任务')}">${esc(_tb(head))}</button>` : `<span>${esc(_tb(head))}</span>`}<time data-at="${g.at}">${when(g.at)}</time><button class="mcopy" data-msg-copy="${esc(body)}" aria-label="${_t('复制')}" data-tip="${_t('复制这条')}">${icon('copy')}</button></div><div class="bubble">${md(body)}</div></div>`;
      return fold(from ? 'reset' : 'users', _tb(head), body.split('\n').map(l => l.replace(/[#*`>|]+/g, ' ').trim()).find(l => /[\p{L}\p{N}]/u.test(l)) ?? '', body);
    }
    // 定时任务到点：点开看它要做的事
    if (g.role === 'command' && g.parts[0].text.startsWith('定时到点：')) {
      const t = g.parts[0].text.slice(5).trim(), one = t.replace(/^【[^】]*】\s*/, '').split(/\n|(?<=[。；])/)[0].trim() || t;
      return fold('clock', _t('定时到点'), one, t);
    }
    if (g.role === 'command') return `<div class="msg cmd"><div class="cmdchip">${icon('terminal')}<code>${esc(g.parts[0].text)}</code></div></div>`;
    // 接口报错：不是它说的话，一行小字；停在这里的，ADE 会自己让它接着做
    if (g.role === 'apierr') {
      const t = g.parts[0].text;
      return `<div class="msg apierr" data-tip="${esc(t)}">${icon('alert')}<span>${esc(netWhy(t))}</span>${groups.at(-1) === g && c.terminal && !/40[13]|login|auth/i.test(t) ? `<em>${_t('会自动接着做，不用你操作')}</em>` : ''}</div>`;
    }
    if (g.role === 'command-out') return `<div class="msg cmdout"><pre>${esc(g.parts.map(p => p.text).join('\n'))}</pre></div>`;
    // 用了某个技能：只写技能名，点了在右边抽屉看技能全文
    if (g.role === 'skill') {
      const t = g.parts[0].text, dir = (t.match(/^Base directory for this skill:\s*(\S+)/) ?? [])[1] ?? '', name = dir.split('/').filter(Boolean).pop() || _t('技能');
      (box._skill ??= {})[g.key] = {name, dir, body: t.replace(/^Base directory for this skill:[^\n]*\n?/, '')};
      return `<div class="msg skillnote"><button class="skillchip" data-skill-msg="${esc(g.key)}" data-tip="${esc(dir)}">${icon('book')}<span>${_t(`用了技能「`)}${esc(name)}」</span><em>${_t(`看说明`)}</em></button></div>`;
    }
    // 上下文压缩的那一处：一条居中的分隔线，上面是压缩前的
    // 它打开看过的图：直接摆缩略图，点了在抽屉里看大图
    // 用户自己贴的图：跟在用户那句话下面、靠右
    if (g.role === 'user-image') return `<div class="msg imgs mine">${g.parts.map(p => `<a class="imgcard" href="#" data-file="${esc(p.text)}" data-tip="${esc(p.text)}"><img loading="lazy" src="${fileSrc(p.text)}" alt=""></a>`).join('')}</div>`;
    if (g.role === 'image') return `<div class="msg imgs">${g.parts.map(p => `<a class="imgcard" href="#" data-file="${esc(p.text)}" data-tip="${esc(p.text)}"><img loading="lazy" src="${fileSrc(p.text)}" alt=""><span>${icon('image')}${_t(`看了`)} ${esc(p.text.split('/').pop())}</span></a>`).join('')}</div>`;
    if (g.role === 'compact') return `<div class="msg compactline" title="${esc(when(g.at))}"><span>${esc(_tb(g.parts[0].text))}</span></div>`;
    const i = same + j, text = g.parts.map(m => m.text).join('\n\n');
    // ADE 转给主 agent 的进展（阶段进展、停下来了、交回了）是细节：主任务页不显示，在「协作」和各人的工作区里看
    // 只留一行「收到 研发 交回了 · 文档 阶段进展」，主 agent 下面那段话是回应谁的一眼看得出；点了在右边看那个角色的来往
    if (g.role === 'note' && !c.parent) {
      const who = noteWho(text);
      if (!who.length) return `<div class="msg note gone" hidden></div>`;
      const st = w => w === '交回了' || w === '处理了消息' ? 'handed' : w === '在问' || w === '在等用户确认' ? 'asking' : w === '阶段进展' || w.startsWith('等的确认') ? 'busy' : 'ended';
      const label = w => w.startsWith('等的确认') ? _t('你处理了它的确认') : _t(w);
      const chips = who.slice(0, 5).map(w => `<button class="fromchip" data-report="${w.short}" data-tip="${esc(w.text)}">${stIcon(st(w.what))}<b>${esc(w.role)}</b>${esc(label(w.what))}</button>`).join('');
      return `<div class="msg from"><span class="fl">${_t('收到')}</span>${chips}${who.length > 5 ? `<span class="fl">${_t('等')} ${who.length} ${_t('条')}</span>` : ''}<time data-at="${g.at}">${when(g.at)}</time></div>`;
    }
    if (g.role === 'note') {
      const convs = S.overview?.conversations ?? [];
      const body = text.replace(/^\[ADE · [^\]]*\]\s*/, '');
      const items = body.split(/；(?=[0-9a-f]{8}「)/).map(it => {
        // 阶段进展：「研发」（f25e313e）阶段进展：……（不用回……）
        const pg = it.match(/^「([^」]*)」[（(]([0-9a-f]{8})[）)]\s*阶段进展[：:]\s*/);
        if (pg) {
          const k = convs.find(c => c.id.startsWith(pg[2])), txt = it.slice(pg[0].length).replace(/（不用回[^）]*）\s*$/, '');
          return `<button class="nitem" data-report="${pg[2]}">${stIcon('busy')}<b>「${esc(pg[1])}」${k ? esc(subTitle(k).slice(0, 14)) + ' ' : ''}${_t(`阶段进展`)}</b><span class="nt">${esc(txt.replace(/\s+/g, ' ').slice(0, 140))}</span></button>`;
        }
        const m = it.match(/^([0-9a-f]{8})「([^」]*)」\s*(交回了|在问|停下来了|的终端关了|在等用户确认)/);
        if (!m) return `<div class="nitem"><span class="nt">${esc(it.slice(0, 140))}</span></div>`;
        const [, short, role, what] = m, rest = it.slice(m[0].length).replace(/^[：:（(，,]\s*/, '').replace(/（验收：.*$|（ade send.*$|（ade read.*$|[：:]\s*ade read.*$/, '').replace(/[）)]\s*$/, '');
        const st = what === '交回了' ? 'handed' : what === '在问' ? 'asking' : 'ended';
        const k = convs.find(c => c.id.startsWith(short));
        return `<button class="nitem" data-report="${short}${_t(`" data-tip="点一下在右边看「`)}${esc(role)}${_t(`」和主 agent 的来往">`)}${stIcon(st)}<b>「${esc(role)}」${k ? esc(subTitle(k).slice(0, 14)) + ' ' : ''}${what}</b><span class="nt">${esc(rest.replace(/\s+/g, ' ').slice(0, 120))}</span></button>`;
      }).join('');
      // 同一种超过 3 条：并成一行「17 个停下来了：研发 9 · 评审 5」，点开看每一条
      const parts = body.split(/；(?=[0-9a-f]{8}「)/);
      const kindOf = it => it.match(/^[0-9a-f]{8}「([^」]*)」\s*(交回了|在问|停下来了|的终端关了|在等用户确认)/);
      const kinds = new Map();
      parts.forEach((it, i) => { const m = kindOf(it); if (m) kinds.set(m[2], [...(kinds.get(m[2]) ?? []), [m[1], i]]); });
      const htmlItems = items.split(/(?=<(?:button|div) class="nitem")/);
      const big = [...kinds].filter(([, v]) => v.length > 3), bigIdx = new Set(big.flatMap(([, v]) => v.map(x => x[1])));
      const merged = big.map(([what, v]) => {
        // 停下来的按原因数（重启打断 / 出错 / 说完没交回），别的按角色数
        const why = i => { const t = parts[i]; return /ADE 重启/.test(t) ? _t('重启打断') : /出错了/.test(t) ? _t('出错') : /就停了|没交回/.test(t) && !/可能做完忘了说/.test(t) ? _t('说完没交回') : null; };
        const keyOf = what === '停下来了' && v.some(x => why(x[1])) ? x => why(x[1]) ?? _t('原因不明') : x => x[0];
        const by = [...v.reduce((m, x) => m.set(keyOf(x), (m.get(keyOf(x)) ?? 0) + 1), new Map())].map(([r, n]) => `${esc(r)} ${n}`).join(' · ');
        const st = what === '交回了' ? 'handed' : what === '在问' ? 'asking' : 'ended';
        return `<details class="nmany"><summary class="nitem">${stIcon(st)}<b>${v.length} ${_t(`个`)}${what}</b><span class="nt">${by}</span><span class="nmore">${_t(`展开`)}</span></summary>${v.map(x => htmlItems[x[1]]).join('')}</details>`;
      }).join('');
      const rest = htmlItems.filter((_, i) => !bigIdx.has(i)).join('');
      // 紧凑：不单列标题，一条一行，时间放第一行右边
      return `<div class="msg note" data-tip="${_t(`ADE 转给主 agent 的子任务进展`)}"><time class="ntime" data-at="${g.at}">${when(g.at)}</time>${merged}${rest}</div>`;
    }
    // 长的话也整段显示，不折成「查看全文」
    // 回复不折叠：长回复也整段摆出来，靠排版（小标题分段、列表、表格）读，不用一条条点「展开」
    // 子任务的对话里，你直接发给它的话照常写「你」；主任务派的才写「主任务派的活」
    const youSaid = g.role === 'user' && c.parent && (S.threads[c.parent]?.[c.id] ?? []).some(x => x.who === 'user' && pendNorm(x.text).length >= 2 && pendNorm(text).includes(pendNorm(x.text).slice(0, 40)));
    if (g.role === 'user' && c.parent && !youSaid) return `<div class="msg brief"><div class="who">${icon('users')}${_t(`主任务派的活　<time data-at="`)}${g.at}">${when(g.at)}</time></div><div class="bubble">${briefHtml(text)}</div></div>`;
    return `<div class="msg ${g.role}"><div class="who">${g.parts.some(p => p.voice) ? VMARK() : ''}${g.role === 'user' ? _t('你') : c.cli === 'claude' || !c.cli ? 'Claude' : esc(modelName(c.cli))}　<time data-at="${g.at}">${when(g.at)}</time><button class="mcopy" data-msg-copy="${esc(text)}" aria-label="${_t('复制')}" data-tip="${_t('复制这条')}">${icon('copy')}</button>${trMark(g)}</div>
      <div class="bubble">${g.role === 'user' ? userBubble(text) + sentEn(g) : saidHtml(g.parts, c.id)}</div>${g.role === 'user' ? userImgs(text, groups[i + 1]) : ''}</div>`;
  }
  if (inPlace) {
    const t = document.createElement('template'); t.innerHTML = parts.join('');
    const next = t.content.firstElementChild, cur = box.lastElementChild;
    if (next && cur && cur.className === next.className) ADE.morph(cur, next);
    else if (next && cur) cur.replaceWith(next);
  } else box.insertAdjacentHTML('beforeend', parts.join(''));
  box._keys = keys;
  ADE.mount(box); refocus(); ADE.tables(box);
  foldTodoSection();
  if (S.peeks?.size) drawPeeks();
  if (pic && pic.conv !== c.id) closePic();
  if (anchor && bodyEl) {
    const i = keys.indexOf(anchor.key), el = i >= 0 ? box.children[i] : null;
    if (el) bodyEl.scrollTop += el.getBoundingClientRect().top - bodyEl.getBoundingClientRect().top - anchor.off;
    else bodyEl.scrollTop = anchor.scroll;
  }
}

// 它在干活时，消息下面像 Claude Code 终端那样一条条出它做的步骤，最下面是正在转的那一行
// 主任务下面按角色分组（按第一次派活的先后）；一个角色就是一个人（以前一件活开一个子任务的，也并在这个角色下面）
function roleGroups(main) {
  // 以前开的交叉评审没记下角色名：按标题认出来
  const roleOf = k => k.role || (/^(交叉评审|审 )/.test(k.title || '') ? _t('交叉评审') : _t('子任务'));
  return [...kidsOf(main).reduce((m, k) => m.set(roleOf(k), [...(m.get(roleOf(k)) ?? []), k]), new Map())];
}
// 这个角色眼下在做的那件：在干活的里最新动过的 → 在问的 → 最近交回 / 动过的
function currentOf(g) {
  const t = k => k.report?.at || k.last_at;
  return [...g].sort((a, b) => (b.status === 'attn') - (a.status === 'attn') || (working(b)) - (working(a)) || (b.report?.kind === 'ask') - (a.report?.kind === 'ask') || t(b) - t(a))[0];
}
// 左栏一个角色一行：「研发 在返工 +2」/ 在做的那件；点了进他的工作区
// 角色现在有没有事要显示成一行：在干活、在问、要你处理、出了问题
function roleHot(k) {
  const f = mateFacts(k);
  return ['busy', 'ask', 'attn'].includes(f.cls) || !!S.live[k.id]?.problem;
}
// 卡片第二行的角色小标签：圆点颜色就是状态；有事的排前面，最多 4 个，多了 +N
function roleChips(main) {
  const groups = roleGroups(main);
  if (!groups.length) return '';
  const rank = {attn: 0, ask: 1, busy: 2, done: 3};
  // 有事的角色下面已经单独一行了，标签里只放其余的（做完的、停了的）
  const list = groups.map(([r, g]) => { const k = currentOf(g), f = mateFacts(k); return {r, k, f}; })
    .filter(x => !roleHot(x.k)).sort((a, b) => (rank[a.f.cls] ?? 4) - (rank[b.f.cls] ?? 4));
  if (!list.length) return '';
  const shown = list.slice(0, 3), more = list.length - shown.length;
  return `<span class="rchips">${shown.map(({r, k, f}) => `<span class="rchip ${f.cls}" data-open="${k.id}" data-tip="${esc(r)}：${esc(f.state)}" data-tip-sub="${esc(subTitle(k))}"><i></i>${esc(r)}</span>`).join('')}</span>${more ? `<span class="rchip more" data-rmore="${main}${_t(`" data-tip="还有`)} ${more} ${_t(`个角色">+`)}${more}</span>` : ''}`;
}
// 有事的角色：一行「● 研发 在干活 · IAA 接线与 Uno 契约设计 …… 2 分 41 秒」
// CLI 自己开的子代理（Claude 的 Agent、Codex 子线程、agy 的 invoke_subagent）：在跑的、和做完 5 分钟内的挂在任务下面，
// 跟角色一样一行一个；在跑的超过 3 个折成「还有 N 个在跑」；做完 5 分钟后自己收掉
function subLines(c) {
  const now = Date.now(), subs = (c.subs ?? []).filter(x => x.running || now - x.last < 5 * 60_000);
  // 让别家模型看一次（ade call）：没有自己的任务，跑着的时候也列一行
  const asks = (c.jobs ?? []).filter(j => j.who).map(j => `<div class="rline quiet" data-open="${c.id}" data-tip="${esc(j.cmd.slice(0, 160))}"><span class="st busy"><i class="pulse"></i></span><span class="rw">${esc(j.who)} ${_t('在看')}</span><time><span data-tick="${now - j.secs * 1000}">${dur(j.secs * 1000)}</span></time></div>`).join('');
  if (!subs.length) return asks;
  const run = subs.filter(x => x.running), done = subs.filter(x => !x.running);
  const show = [...run.slice(0, 3), ...done.slice(-2)], more = run.length - Math.min(run.length, 3);
  const line = x => `<div class="rline subag quiet${S.subOpen?.id === x.id ? ' on' : ''}" data-subag="${esc(x.id)}" data-subag-name="${esc(x.name)}" data-subag-kind="${esc(x.kind)}" data-tip="${esc(x.name)}" data-tip-sub="${esc([x.kind, x.running ? _t('在干活') : _t('做完了'), _t('点开可以看、可以给它补充要求')].filter(Boolean).join(' · '))}">${x.running ? '<span class="st busy"><i class="pulse"></i></span>' : stIcon('handed')}<b class="sa-tag">${_t('子代理')}</b><span class="rw">${esc(x.name)}</span><time>${x.running ? `<span data-tick="${x.started}">${dur(now - x.started)}</span>` : when(x.last)}</time></div>`;
  return asks + show.map(line).join('') + (more ? `<div class="rmore">${_t('还有')} ${more} ${_t('个子代理在跑')}</div>` : '');
}
// 点子代理：右边看它的来往（在跑的每 4 秒刷一次），底下能给它补充要求、能停。
// 它跑在主任务的 CLI 进程里，没有自己的输入口：话和「停」都由主代理原样转过去
S.subOpen = null;   // {id, of, name, kind}
const subNow = x => (S.overview?.conversations ?? []).flatMap(c => c.subs ?? []).find(y => y.id === x.id);
const subRef = x => `「${x.name}」（ID：${x.id.split('/').pop().replace(/\.(jsonl|db)$/, '').replace(/^agent-/, '')}）`;
const subSaid = {};    // 写给它、主代理还没转到的话
const subDraft = {};
const subBrief = {};   // 交给它的任务展开着没有
async function showSub(x) {
  S.subOpen = x; renderItems();
  const sub = s => `${x.kind ? x.kind + ' · ' : ''}${s?.running ? _t('在干活') : _t('做完了')}`;
  // 给它的话跟主对话里你的话一样处理：去掉 CLI、ADE 加的那层，图片摆缩略图
  const words = m => {
    const t = m.role === 'user' ? ownWords(m.text) : m.text;
    return `<div class="sa-b">${m.raw ? twoLang(m.raw, t) : md(t.replace(ATT_RE, '[$1$2]'))}</div>${m.role === 'user' ? userImgs(t) : ''}`;
  };
  const said = (m, who) => `<div class="sa-msg ${m.role}"><div class="who">${who}　<time>${when(m.at)}</time></div>${words(m)}</div>`;
  const html = msgs => {
    const list = (msgs ?? []).filter(m => m.role === 'user' || m.role === 'assistant');
    const wait = subSaid[x.id] = (subSaid[x.id] ?? []).filter(w => !list.some(m => m.role === 'user' && m.at >= w.at));
    const out = list.map((m, i) => m.role === 'assistant' ? said(m, _t('它说'))
      : i ? said(m, _t('后来给它的')) : `<details class="sa-brief"${subBrief[x.id] ? ' open' : ''}><summary>${icon('right')}<b>${_t('交给它的任务')}</b><span>${esc(m.text.replace(/[#*`>\s]+/g, ' ').trim().slice(0, 90))}</span></summary>${words(m)}</details>`);
    if (!list.length) out.push(`<div class="sub">${msgs ? _t('还没有内容') : _t('读取中…')}</div>`);
    return out.join('') + wait.map(w => said(w, _t('你写给它的 · 等主代理转过去'))).join('');
  };
  openSide(x.name, '', '');
  const v = $('#fileview'), body = v.querySelector('.bubble');
  v.classList.add('subag');
  const key = 'sub:' + x.id;
  v.insertAdjacentHTML('beforeend', `<div class="sa-in"><div class="composer"><div class="atts" data-for="${esc(key)}" hidden></div><textarea id="sub-say" data-key="${esc(key)}" rows="2" placeholder="${_t('给它补充要求…（回车发送，Shift+回车换行）')}"></textarea>
    <div class="bar"><span class="lp"></span><span class="rp">${expertBtn('sub-say')}<button class="micbtn" data-mic data-tip="${_t('语音输入')}" data-tip-sub="${_t('按住右 ⌘ 说话')}">${icon('mic')}</button><button class="sendbtn stop" data-sub-stop data-tip="${_t('停掉这个子代理')}" data-tip-sub="${_t('只停它，主任务照常；由主代理去停')}" hidden>${icon('stop')}</button><button class="sendbtn" data-sub-send data-tip="${_t('发送')}" data-tip-sub="${_t('由主代理原样转给它')}">${icon('up')}</button></span></div></div></div>`);
  const ta = $('#sub-say'), send = v.querySelector('[data-sub-send]'), stop = v.querySelector('[data-sub-stop]');
  const mine = () => S.subOpen === x && !v.hidden && ta.isConnected;
  let fails = 0, first = true, last = null, msgs = null, timer, until = 0;
  // 只换中间的内容：输入框不动，正在打的字、输入法都不受影响
  const draw = (list = msgs) => {
    if (!mine()) return;
    const s = subNow(x), h = html(list);
    v.querySelector('.fvbar .sub').textContent = sub(s); stop.hidden = !s?.running;
    if (h === last) return;
    const end = first || sideAtEnd(); last = h; body.innerHTML = h; if (list) first = false;
    if (end) sideToEnd();
  };
  const tick = async () => {
    clearTimeout(timer);
    if (S.subOpen !== x) return;
    if (!mine()) { S.subOpen = null; renderItems(); return; }
    try { msgs = await invoke('subagent_messages', {path: x.id, id: x.of ?? null}); draw(); fails = 0; }
    // 一时没读到（正在写）：留着现有的内容，几秒后再读；一直读不到说一声，隔久一点接着读
    catch (e) { if (++fails === 3) { if (!msgs) draw([]); toast(String(e), true); } }
    clearTimeout(timer);
    if (fails || subNow(x)?.running || Date.now() < until) timer = setTimeout(tick, fails > 2 ? 20_000 : 4000);
  };
  // 交给主代理：它停着就接上，正忙就排在这一步后面
  const relay = async text => {
    if (!x.of || !convOf(x.of)) { toast(_t('找不到它的主任务了')); return false; }
    if (asking?.id === x.of) { toast(_t('主任务正在等你回答，先回答它，再给子代理发')); return false; }
    until = Date.now() + 10 * 60_000;
    return !!await sendReply(x.of, text);
  };
  const go = async () => {
    const raw = ta.value.trim(), atts = (S.atts[key] ?? []).slice(); if (!raw && !atts.length || send.disabled) return;
    const w = {role: 'user', text: withAtts(raw, key), at: Date.now()};
    send.disabled = true; ta.value = ''; subDraft[x.id] = ''; autoGrow(ta);
    subSaid[x.id].push(w); draw(); if (mine()) sideToEnd();
    const ok = await relay(`把下面这段话原样转给子代理${subRef(x)}，它做完了就接着叫它做；你手上的事照常，转不过去就直接告诉我：\n\n${await withMentions(w.text, key)}`);
    if (!ok) { subSaid[x.id] = subSaid[x.id].filter(y => y !== w); if (!ta.value) { ta.value = subDraft[x.id] = raw; autoGrow(ta); if (atts.length) { S.atts[key] = atts; renderAtts(); } } draw(); }
    ready(); tick();
  };
  const ready = () => { send.disabled = !ta.value.trim() && !S.atts[key]?.length; };
  ta.value = subDraft[x.id] ?? ''; autoGrow(ta); renderAtts(); ready();
  ta.oninput = () => { subDraft[x.id] = ta.value; ready(); autoGrow(ta); };
  ta.onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey && !e.defaultPrevented && !composing(e)) { e.preventDefault(); go(); } };
  send.onclick = go;
  stop.onclick = async () => {
    stop.disabled = true;
    if (await relay(`停掉子代理${subRef(x)}，只停它，别的照常；停好后用一句话告诉我它做到哪了。`)) toast(_t('已经让主代理去停了'));
    // 主代理可能没停成：过一会儿还在跑就能再点
    setTimeout(() => stop.disabled = false, 20_000);
    tick();
  };
  body.addEventListener('toggle', e => { if (e.target.matches('.sa-brief')) subBrief[x.id] = e.target.open; }, true);
  draw();
  tick();
}
document.addEventListener('click', e => {
  const r = e.target.closest?.('[data-subag]'); if (!r) return;
  e.stopPropagation();
  const x = {id: r.dataset.subag, of: (S.overview?.conversations ?? []).find(c => (c.subs ?? []).some(y => y.id === r.dataset.subag))?.id ?? S.sel, name: r.dataset.subagName, kind: r.dataset.subagKind};
  setTimeout(() => showSub(x));   // 同一下点击会把开着的抽屉关掉，等它关完再开
});
function roleLine(role, g) {
  const all = S.overview?.conversations ?? [], cur = currentOf(g), f = mateFacts(cur), L = S.live[cur.id];
  const ids = new Set(g.flatMap(k => [k.id, ...all.filter(x => x.parent === k.id).map(x => x.id)]));
  const busy = g.filter(k => working(k)).length;
  const time = f.busy && clockOf(L) ? `<time data-tick="${L.started}">${dur(Date.now() - L.started)}</time>` : `<time>${when(cur.report?.at || cur.last_at)}</time>`;
  const hs = helpersOf(g), fold = hs.length && helpersFolded(g);
  const hbtn = hs.length ? `<span class="hfold" data-hfold="${g[0].id}" data-tip="${fold ? _t('展开帮手') : _t('收起帮手')}">${icon(fold ? 'right' : 'chevron')}${hs.length} ${_t('个帮手')}</span>` : '';
  // 接待：写最近一条是谁说的什么；闲着时「在等消息」前面的图标已经说了，把地方让给消息
  const quietRc = cur.brief && cur.status === 'listen' && !cur.attention;
  return `<button class="rline ${ids.has(S.sel) ? 'on' : ''} ${roleHot(cur) ? '' : 'quiet'}" data-open="${cur.id}"${cur.brief ? ` data-tip="${esc(cur.brief)}"` : ''}>${stIconOf(cur, shownStatus(cur, all))}<b>${esc(role)}</b><span class="kst ${f.cls}"${quietRc ? ' hidden' : ''}${String(f.state).length > 8 ? ` data-tip="${esc(f.state)}"` : ''}>${f.state}${busy > 1 ? ` ${busy} ${_t(`件`)}` : ''}</span>${probBadge(cur.id)}<span class="rw">${esc(cur.brief || subTitle(cur))}</span>${hbtn}${time}</button>`;
}
// 角色自己派的帮手（ade dispatch）：缩进挂在角色下面。在干活、在问、6 小时内做完的列出来，早做完的收成一行
// 所有主任务下的角色分组（点帮手开关时按编号找回那一组）
function* roleGroupsAll() { for (const c of (S.overview?.conversations ?? []).filter(c => !c.parent)) for (const [, g] of roleGroups(c.id)) yield g; }
const helpersOf = g => (S.overview?.conversations ?? []).filter(x => !x.archived && g.some(k => x.parent === k.id)).sort((a, b) => (b.report?.at || b.last_at) - (a.report?.at || a.last_at));
// 帮手收没收起来：点过的记住；没点过的，有帮手在干活 / 在问就展开，否则收起
function helpersFolded(g) {
  const key = g[0].id;
  const m = savedMap('helper-fold');
  if (key in m) return m[key];
  return !helpersOf(g).some(h => working(h) || h.status === 'attn' || h.report?.kind === 'ask');
}
function helperLines(g) {
  const all = S.overview?.conversations ?? [];
  const hs = helpersOf(g);
  if (!hs.length || helpersFolded(g)) return '';
  const key = 'h:' + g[0].id, showAll = S.showOld.has(key);
  const fresh = hs.filter(h => !staleKid(h)), old = hs.length - fresh.length;
  const line = h => {
    const f = mateFacts(h), L = S.live[h.id];
    const time = f.busy && clockOf(L) ? `<time data-tick="${L.started}">${dur(Date.now() - L.started)}</time>` : `<time>${when(h.report?.at || h.last_at)}</time>`;
    return `<button class="rline helper ${S.sel === h.id ? 'on' : ''} ${roleHot(h) ? '' : 'quiet'}" data-open="${h.id}">${stIcon(shownStatus(h, all))}<b>${_t('帮手')}</b><span class="kst ${f.cls}">${f.state}</span>${probBadge(h.id)}<span class="t">· ${esc(h.title.replace(/^[^：:]{1,8}[：:]\s*/, ''))}</span>${time}</button>`;
  };
  return (showAll ? hs : fresh).map(line).join('')
    + (old ? `<button class="rmore helper" data-kold="${key}">${showAll ? _t('收起早做完的帮手') : `${_t('还有')} ${old} ${_t('个帮手早做完了')}`}</button>` : '');
}
function roleRow(main, role, g) {
  const all = S.overview?.conversations ?? [], cur = currentOf(g), f = mateFacts(cur);
  const busy = g.filter(k => working(k)).length;
  const ids = new Set(g.flatMap(k => [k.id, ...all.filter(x => x.parent === k.id).map(x => x.id)]));
  const L = S.live[cur.id];
  const time = f.busy && clockOf(L) ? `<time data-tick="${L.started}">${dur(Date.now() - L.started)}</time>` : `<time>${when(cur.report?.at || cur.last_at)}</time>`;
  return `<button class="item child kid role ${ids.has(S.sel) ? 'on' : ''}" data-open="${cur.id}">
    <div class="l1">${stIconOf(cur, shownStatus(cur, all))}<b class="rn">${esc(role)}</b><span class="kst ${f.cls}">${f.state}</span>${busy > 1 ? `<span class="kmore" data-tip="这个角色同时在做 ${busy} ${_t(`件">+`)}${busy - 1}</span>` : ''}${probBadge(cur.id)}${time}</div>
    <div class="l2"><span class="t">${esc(cur.brief || subTitle(cur))}</span></div>
  </button>`;
}
// 一个角色派了好几件（以前一件活开一个子任务）：并成一行，点了右边抽屉列出这几件
function roleItem(main, role, g) {
  const all = S.overview?.conversations ?? [];
  const busy = g.filter(k => working(k)).length, done = g.filter(k => k.report?.kind === 'done').length;
  const latest = [...g].sort((a, b) => (b.report?.at || b.last_at) - (a.report?.at || a.last_at))[0];
  const st = busy ? 'busy' : g.some(k => k.report?.kind === 'ask') ? 'asking' : done === g.length ? 'handed' : shownStatus(latest, all);
  const on = S.mate === 'role:' + main + ':' + role;
  return `<button class="item child kid ${on ? 'on' : ''}" data-role-group="${main}" data-role="${esc(role)}">
    <div class="l1">${stIcon(st)}<span class="t">${esc(role)}：${g.length} ${_t(`件活`)}</span></div>
    <div class="l2">${busy ? `<span class="kst busy">${busy} ${_t(`件在干活`)}</span>` : ''}${done ? `<span class="kst done">${done} ${_t(`件交回了`)}</span>` : ''}<span>${_t(`最近`)} ${when(latest.report?.at || latest.last_at)}</span></div>
    <div class="l3">${_t(`最近：`)}${esc(subTitle(latest))}</div>
  </button>`;
}
function openRoleGroup(main, role) {
  const all = S.overview?.conversations ?? [];
  const g = kidsOf(main).filter(k => (k.role || _t('子任务')) === role).sort((a, b) => (working(b)) - (working(a)) || (b.report?.at || b.last_at) - (a.report?.at || a.last_at));
  const row = k => { const f = mateFacts(k); return `<div class="grow" role="button" data-mate="${k.id}"><div class="g1">${stIcon(shownStatus(k, all))}<span class="gt">${esc(subTitle(k))}</span><span class="gm"><b class="kst ${f.cls}">${f.state}</b>${_t(`第`)} ${f.rounds} ${_t(`轮`)}　${when(k.report?.at || k.last_at)}</span></div><div class="gl">${esc(f.last)}</div></div>`; };
  const live = g.filter(k => !staleKid(k)), old = g.filter(staleKid);
  openSide(`「${role}」${g.length} ${_t(`件活`)}`, '', `<div class="sub" style="margin-bottom:10px">${_t(`以前主 agent 每件活开一个子任务；以后同一个角色只有一个人，活都交给它。点一件看它和主 agent 的来往。`)}</div>
    <div class="glist">${live.map(row).join('')}</div>${old.length ? `<details class="gold"><summary>${_t(`6 小时前就做完的`)} ${old.length} ${_t(`件`)}</summary><div class="glist">${old.map(row).join('')}</div></details>` : ''}`);
  S.mate = 'role:' + main + ':' + role; $('#fileview').classList.add('mate'); renderItems();
}
// 和眼下的活没关系了：没在干活、没在问、6 小时没动静（交回、来往、对话都算动静）
function staleKid(k) {
  // 只有交回了的才可能算「早做完的」：在干、在问、要你处理、后台还在跑、停在半路没交回的都不算
  if (working(k) || k.report?.kind !== 'done' || k.attention || k.status === 'attn' || k.jobs?.length) return false;
  const th = S.threads[k.parent]?.[k.id] ?? [];
  const last = Math.max(k.last_at || 0, k.report?.at || 0, th.at(-1)?.at || 0);
  return Date.now() - last > 6 * 3600_000;
}
function kidFolded(id) { try { return JSON.parse(localStorage.getItem('kid-fold') || '[]').includes(id); } catch { return false; } }
function toggleKids(id) {
  try {
    const v = new Set(JSON.parse(localStorage.getItem('kid-fold') || '[]'));
    v.has(id) ? v.delete(id) : v.add(id);
    localStorage.setItem('kid-fold', JSON.stringify([...v]));
  } catch {}
  renderItems();
}
// 每个角色派了几个子 agent（在干活的另算）：「研发 3（2 个在干活）· 产品 1」
function roleCounts(ks) {
  const m = new Map();
  for (const k of ks) { const r = k.role || _t('子任务'), x = m.get(r) ?? {n: 0, busy: 0}; x.n++; if (working(k)) x.busy++; m.set(r, x); }
  return [...m].map(([r, x]) => `<span class="rc"><b>${esc(r)}</b>${x.n} ${_t(`人`)}${x.busy ? `<em>${x.busy} ${_t(`个在干活`)}</em>` : ''}</span>`).join('');
}
// 派出去的人：顶上一排，按派出去的先后排；每人一张小卡片：在干嘛、第几轮、一共多久、最近一次来往。点一下右边抽屉看来往
const kidsOf = id => (S.overview?.conversations ?? []).filter(x => x.parent === id && !x.archived).sort((a, b) => (a.created_at || a.last_at) - (b.created_at || b.last_at));
const KIND = {dispatch: _t('派活'), send: _t('发来'), progress: _t('阶段进展'), done: _t('交回'), ask: _t('提问')};
function whoSaid(it) {
  if (it.who === 'kid') return it.kind === 'reply' ? _t('它回复') : KIND[it.kind] ?? _t('它说');
  if (it.who === 'user') return it.kind === 'dispatch' ? _t('你派的') : _t('你说');
  return it.kind === 'dispatch' ? _t('主 agent 派活') : _t('主 agent 让它改');
}
function mateFacts(k) {
  const th = S.threads[k.parent]?.[k.id] ?? [], L = S.live[k.id], r = k.report;
  const rounds = th.filter(x => x.who !== 'kid').length || 1;
  const from = th[0]?.at ?? k.created_at ?? k.last_at;
  const busy = working(k);
  // 返工：它交回（done）过、之后又有人给它派了话；只是补一句、问进度不算
  const lastDone = th.map(x => x.who === 'kid' && x.kind === 'done').lastIndexOf(true);
  const rework = lastDone >= 0 && th.slice(lastDone + 1).some(x => x.who !== 'kid');
  const to = busy || !r ? Date.now() : r.at;
  // 交回后主 agent 验收没过、让它改：又开始干活，写「在返工」，别像是莫名其妙又动起来了
  // 在干活优先：交回后又接了新活（或交回的报告还没清），图标在转、文字也得是在干活
  const [cls, state] = k.note ? [k.attention ? 'attn' : busy ? 'busy' : k.status === 'listen' ? 'idle' : 'ended', esc(_tb(k.note))] : k.status === 'attn' ? ['attn', _t('要你处理')] : busy ? ['busy', rework ? _t('在返工') : _t('在干活')] : r?.kind === 'done' ? ['done', _t('交回了')] : r?.kind === 'ask' ? ['ask', _t('在问')] : k.jobs?.length ? ['busy', `${_t(`后台在跑`)} ${k.jobs.length} ${_t(`条`)}`] : k.terminal ? ['idle', _t('停下了')] : ['ended', _t('没在跑')];
  const lastIt = th.at(-1);
  // 最近一次来往；它在干活且最后一句是派给它的，就写它眼下在做什么
  const last = busy && (!lastIt || lastIt.who !== 'kid') ? `${_t(`正在：`)}${L?.problem ? probText(L) : _tb(nowStep(L)?.text) ?? _t('在想…')}`
    : lastIt ? `${whoSaid(lastIt)}：${lastIt.text.replace(/\s+/g, ' ')}` : '';
  return {th, rounds, from, to, cls, state, last, busy};
}
// 一个人和主 agent 的来往：右边抽屉里按时间排，长的只露开头，点开看全文
const mateMsgs = {};   // 子任务 id → 它的对话（只用它自己说的话）
async function loadMateMsgs(id) {
  try { const d = await invoke('conversation', {id}); mateMsgs[id] = d.messages ?? []; refreshMate(); } catch {}
}
// 来往记录 + 它每一轮最后的回复（两次派活/返工之间，它说的最后一段）
function mateTimeline(k, th) {
  const said = (mateMsgs[k.id] ?? []).filter(m => m.role === 'assistant' && m.text.trim());
  const cuts = th.filter(x => x.who !== 'kid').map(x => x.at).concat([Infinity]);
  const replies = [];
  for (let i = 0; i < cuts.length - 1; i++) {
    const last = said.filter(m => m.at > cuts[i] && m.at < cuts[i + 1]).at(-1);
    // 已经有交回 / 提问的那一轮，就不再重复列它的回复
    if (last && !th.some(x => x.who === 'kid' && x.kind !== 'progress' && x.at > cuts[i] && x.at < cuts[i + 1])) replies.push({at: last.at, who: 'kid', kind: 'reply', text: last.text});
  }
  return [...th, ...replies].sort((a, b) => a.at - b.at);
}
function mateHtml(k) {
  const f = mateFacts(k), L = S.live[k.id];
  const items = mateTimeline(k, f.th).map(it => {
    const long = it.text.length > 360;
    const body = long ? `<details class="tlong"><summary>${esc(it.text.replace(/\s+/g, ' ').slice(0, 200))}…<span class="more">${_t(`展开`)}</span></summary><div class="tx">${md(it.text)}</div></details>` : `<div class="tx">${md(it.text)}</div>`;
    return `<div class="ti ${it.who} k-${it.kind}"><div class="tw"><b>${whoSaid(it)}</b><time data-at="${it.at}">${when(it.at)}</time></div>${body}</div>`;
  }).join('') || _t('<div class="sub">还没有来往记录</div>');
  const now = f.busy ? `<div class="ti now"><div class="tw"><b>${_t(`正在干活`)}</b>${clockOf(L) ? `<time data-tick="${L.started}${_t(`">这一轮`)} ${dur(Date.now() - L.started)}</time>` : ''}</div>
    <div class="tx">${(L?.steps ?? []).slice(-3).map(x => `<div class="step"><i></i><span>${esc(x.text)}</span></div>`).join('') || _t('在想…')}</div></div>` : '';
  const all = S.overview?.conversations ?? [];
  const helpers = all.filter(x => x.parent === k.id);
  const help = helpers.length ? `<div class="helpers"><div class="hh">${_t(`它找的帮手`)} ${helpers.length} ${_t(`个`)}</div>${helpers.map(h => `<div class="grow" role="button" data-mate="${h.id}"><div class="g1">${stIcon(shownStatus(h, all))}<span class="gt">${esc(subTitle(h))}</span><span class="gm">${esc(mateFacts(h).state)}</span></div></div>`).join('')}</div>` : '';
  return `${help}<div class="mfacts"><span class="mst ${f.cls}">${f.state}</span>${_t(`第`)} ${f.rounds} ${_t(`轮　从派出去到现在`)} ${dur(f.to - f.from)}　${esc(shortSpec({cli: k.cli, model: k.model, effort: k.effort, host: k.host}))}</div><div class="thread">${items}${now}</div>`;
}
function openMate(id) {
  const k = convOf(id); if (!k) return;
  openSide(`「${k.role || _t('子任务')}」${subTitle(k)}`, _t('和主 agent 的来往'), mateHtml(k),
    `${k.report?.html ? `<button class="primary sm" data-open-report="${esc(k.report.html)}${_t(`">看 HTML 汇报`)}</button>` : ''}<button class="ghost sm" data-pop="review" data-review="${k.id}${_t(`">交叉评审`)}</button><button class="ghost sm" data-file-close data-open="${k.id}${_t(`">进到它的对话`)}</button>`);
  $('#fileview').classList.add('mate'); S.mate = id; sideToEnd();
  loadMateMsgs(id);
  renderItems();
  const main = k.parent; if (main) loadThreads(main, true);
}
// 抽屉里按时间排的来往：打开就在最下面（最新的）；停在底部时新内容来了跟着走，往上翻着看就不动
const sideAtEnd = () => { const b = $('#fileview .fvbody'); return !b || gapOf(b) <= 8; };
const sideToEnd = () => { const b = $('#fileview .fvbody'); if (b) toBottom(b); };
// 抽屉开着：有新来往或进展就换里面的内容
function refreshMate() {
  const v = $('#fileview'); if (!S.mate || !v || v.hidden || !v.classList.contains('mate')) return;
  const k = convOf(S.mate); if (!k) return;
  const body = v.querySelector('.fvbody .bubble'); if (!body) return;
  const html = mateHtml(k); if (body.dataset.html === html) return;
  const open = [...body.querySelectorAll('details[open]')].map(d => [...body.querySelectorAll('details')].indexOf(d));
  const end = sideAtEnd();
  body.dataset.html = html; body.innerHTML = html;
  const ds = body.querySelectorAll('details'); open.forEach(i => ds[i] && (ds[i].open = true));
  if (end) sideToEnd();
}
// 每个主任务各记各的：快速切换两个主任务时，第二个的来往记录不会被跳过
const threadsAt = {};
async function loadThreads(id, force) {
  if (!force && Date.now() - (threadsAt[id] ?? 0) < 3000) return;
  threadsAt[id] = Date.now();
  try {
    const list = await invoke('team_threads', {parent: id});
    S.threads[id] = Object.fromEntries(list);
    renderItems(); refreshMate();
    if (S.mate) loadMateMsgs(S.mate);
    if (S.detail?.conversation.id === id) setHtml($('#head'), headHtml(S.detail));
  } catch {}
}

// 一条后台命令：平时一行，点开看完整命令和最近的输出（开着时每 2 秒更新）
S.jobStop = new Map();   // pid → 'busy' 正在停 / 'gone' 停掉了：面板随时会重画，状态记在这里，不记在按钮上
S.jobOpen = new Map();   // pid → {id, cmd, out}
function jobHtml(j, id, now) {
  const o = S.jobOpen.get(j.pid), what = j.service ? _t(`本地服务`) : j.who ? `${esc(j.who)} ${_t('在看')}` : _t(`后台在跑`);
  const tip = o ? _t('收起') : _t('展开看完整命令和输出');
  return `<div class="dstep job${o ? ' open' : ''}"><button class="jopen" data-job-open="${j.pid}" data-of="${id}" aria-expanded="${!!o}" data-tip="${tip}"${j.service ? ` data-tip-sub="${_t('它开的本地服务，一直开着是正常的')}"` : ''}>${icon('terminal')}<span>${what}：<code>${esc(j.cmd)}</code></span>${icon(o ? 'up' : 'down', 'jar')}</button><em data-tip="${_t('开始于')} ${when(now - j.secs * 1000)}">${dur(j.secs * 1000)}</em><button class="jstop ibtn${S.jobStop.get(j.pid) === 'busy' ? ' busy' : ''}" data-stop-job="${j.pid}" data-of="${id}" data-tip="${_t('停掉这条命令')}" data-tip-sub="${_t('任务不受影响')}">${icon('stop')}</button></div>`
    + (o ? `<div class="jobbox"><pre class="jcmd">${esc(o.cmd ?? j.cmd)}</pre><button class="icon-btn jcpy" data-job-copy="${j.pid}" aria-label="${_t('复制命令')}" data-tip="${_t('复制命令')}">${icon('copy')}</button><div class="jlab">${_t('最近的输出')}</div>${o.out ? `<pre class="jout">${esc(o.out)}</pre>` : `<div class="jnone">${o.wait ? _t('正在读取…') : o.out === '' ? _t('还没有输出') : _t('这条命令的输出看不到，可以到终端里查看')}</div>`}</div>` : '');
}
const drawFeed = id => { const c = S.detail?.conversation; if (c?.id === id) setHtml($('#feedbox'), feedHtml(c)); };
async function peekJob(pid) {
  const o = S.jobOpen.get(pid); if (!o || o.busy) return;
  o.busy = true;
  try { const {cmd, out} = await invoke('job_peek', {id: o.id, pid}); Object.assign(o, {cmd: cmd || o.cmd, out}); } catch {}
  o.busy = o.wait = false;
  if (S.jobOpen.get(pid) !== o || S.detail?.conversation?.id !== o.id) return;
  // 你往上翻着看输出时不拉到底
  const at = () => $(`#feedbox [data-job-open="${pid}"]`)?.closest('.dstep').nextElementSibling?.querySelector('.jout'), was = at();
  const end = !was || was.scrollHeight - was.scrollTop - was.clientHeight <= 8;
  drawFeed(o.id);
  const b = at(); if (b && end) b.scrollTop = b.scrollHeight;
}
setInterval(() => {
  const c = S.detail?.conversation; if (!S.jobOpen.size || document.hidden || !c) return;
  const on = new Set((convOf(c.id)?.jobs ?? c.jobs ?? []).map(j => j.pid));
  for (const [pid, o] of S.jobOpen) if (o.id === c.id) on.has(pid) ? peekJob(pid) : S.jobOpen.delete(pid);
}, 2000);
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-job-open],[data-job-copy],[data-job-all]'); if (!b) return;
  const d = b.dataset;
  if (d.jobCopy) return navigator.clipboard.writeText(b.closest('.jobbox').querySelector('.jcmd').textContent).then(() => toast(_t('已复制')), err => toast(String(err)));
  if (d.jobAll) { const s = S.jobAll ??= new Set(); s.has(d.jobAll) ? s.delete(d.jobAll) : s.add(d.jobAll); return drawFeed(S.detail?.conversation?.id); }
  const pid = +d.jobOpen;
  S.jobOpen.has(pid) ? S.jobOpen.delete(pid) : S.jobOpen.set(pid, {id: d.of, wait: true});
  drawFeed(d.of); peekJob(pid);
});

// 正在计时的这一轮几点开始的：上一轮已经结束、新的还没开始记的那一会儿不写用时，不然会从很早以前那句话算起
const clockOf = L => L?.ended ? 0 : L?.started;
// 进展面板：固定三行高（状态一行 + 最近两步），在干活、做完了、出错都在这三行里换内容，高度不变
function feedHtml(c) {
  const L = S.live[c.id];
  if (!c.terminal || asking?.id === c.id) return '';
  const now = Date.now(), busy = working(c);
  // 不在干活、可记录里没写这一轮的结束时间（Gemini 常这样）：用它最后说话的时间当结束，不让最后一步一直往上数、看着像还在跑
  const ended = L?.ended ?? (!busy && L?.started && c.last_at >= L.started ? c.last_at : null);
  // 它这一轮说完了、可派出去的角色还在干：写清楚在等谁交回，不是在等你
  const kidsBusy = busy ? [] : [...new Set(kidsOf(c.id).filter(k => working(k)).map(k => k.role || (k.title || '').split('：')[0]))].filter(Boolean);
  const waitFor = kidsBusy.length ? `${_t('在等')} ${kidsBusy.slice(0, 3).join('、')}${kidsBusy.length > 3 ? ` ${_t('等')} ${kidsBusy.length} ${_t('个')}` : ''} ${_t('交回')}` : '';
  // 后台还在跑的命令占第二行（最多一条，多的写个数）；没有就放最近两步
  // 正在做的那步本身就在跑的命令：上面已经写了，不再当「后台」列一遍
  const flat = t => (t ?? '').replace(/^运行 /, '').replace(/\s+/g, '').slice(0, 50);
  const doing = new Set((S.live?.[c.id] ?? S.detail?.live)?.steps?.filter(s => !s.done).map(s => flat(s.cmd ?? s.text)) ?? []);
  const jobs = (convOf(c.id)?.jobs ?? c.jobs ?? []).filter(j => !doing.has(flat(j.cmd)) && S.jobStop.get(j.pid) !== 'gone');
  const jobAll = S.jobAll?.has(c.id);
  const cmds = jobs.filter(j => !j.service), svcs = jobs.filter(j => j.service);
  const cmdRow = (jobAll ? cmds : cmds.slice(0, 3)).map(j => jobHtml(j, c.id, now)).join('') + (cmds.length > 3 ? `<button class="dstep past early jmore" data-job-all="${c.id}">${jobAll ? _t('收起') : `${_t('后台还有')} ${cmds.length - 3} ${_t('条')}`}${icon(jobAll ? 'up' : 'down')}</button>` : '');
  // 本地服务一直开着是正常的：收成一行，点开才列出来看、停掉
  const svcOn = S.jobAll?.has(c.id + '#svc');
  const svcRow = svcs.length ? `<button class="dstep past early jmore" data-job-all="${c.id}#svc" aria-expanded="${!!svcOn}" data-tip="${_t('它开的本地服务，不用了可以点开停掉')}">${_t('本地服务')} ${svcs.length} ${_t('个')}${icon(svcOn ? 'up' : 'down')}</button>${svcOn ? svcs.map(j => jobHtml(j, c.id, now)).join('') : ''}` : '';
  const jobRow = cmdRow + svcRow;
  // 平时放正在跑的那步（同时跑几条就放几条）和它的命令；点「N 步」展开最近 20 步
  const all = L?.steps ?? [], open = S.feedOpen?.has(c.id) && all.length > 0;
  // 没等到结果的才是「正在做」：同时发了两条、后一条先跑完时，正在做的是前一条
  const running = busy ? all.filter(s => !s.done) : [];
  const list = open ? all : busy ? (running.length ? running.slice(0, 3) : all.slice(-1)) : [];
  const steps = list.map(st => stepHtml(st, running.includes(st), st.done ?? ended ?? now)).join('');
  const more = all.length > 0;
  const count = L?.count ? (more ? `<button class="dn dmore" data-feed-more="${c.id}" data-tip="${open ? _t('收起') : _t('看最近几步')}">${L.count} ${_t(`步`)} ${icon(open ? 'up' : 'down')}</button>` : `<span class="dn">${L.count} ${_t(`步`)}</span>`) : '';
  const earlier = open && L.count > list.length ? `<div class="dstep past early">${_t('更早还有')} ${L.count - list.length} ${_t('步')}</div>` : '';
  // 有要你处理的（确认框、要你登录…）：写「在等你处理」，不写「在等你说话 / 做完了」跟上面的提醒对不上
  const needYou = !busy && !!(c.attention || convOf(c.id)?.attention);
  // 这一轮说完了、但还在等后台（本地服务不算）：别写「做完了」
  const askers = [...new Set(jobs.map(j => j.who).filter(Boolean))].join('、');
  const stillOn = askers ? `${_t('在等')} ${esc(askers)} ${_t('看完')}` : jobs.some(j => !j.service) ? _t('这一轮说完了，后台命令还在跑') : '';
  let head;
  if (L?.problem) {
    head = `<div class="dhead bad${L.problem_kind === 'retry' ? ' wait' : ''}">${icon('alert')}<span class="dt"${L.raw ? ` data-tip="${esc(L.raw)}"` : ''}>${esc(probText(L))}</span>${L.problem_kind === 'stall' && !L.problem.startsWith('命令') ? `<button class="stopbtn go" data-nudge="${c.id}">${icon('right')}${_t(`让它继续`)}</button>` : ''}${busy ? `<button class="stopbtn" data-task-act="interrupt" data-id="${c.id}">${icon('stop')}${_t(`打断`)}</button>` : ''}</div>`;
  } else if (busy) {
    head = `<div class="dhead">${stIcon('busy')}<span class="dt shimmer">${esc(convOf(c.id)?.doing || _tb(L?.status) || _t('在想…'))}</span>${clockOf(L) ? `<span class="dn">${_t(`已经跑了 <b data-tick="`)}${L.started}">${dur(now - L.started)}</b></span>` : ''}${count}<button class="stopbtn" data-task-act="interrupt" data-id="${c.id}${_t(`" data-tip="停下手上这一步，对话还在，接着跟它说怎么改">`)}${icon('stop')}${_t(`打断`)}</button></div>`;
  } else if (saidWillGoOn(c)) {
    // 它说「我接着做 / 剩下的我来」，可这一轮已经结束了：其实没人在做。不替你发，给个按钮一点就让它接着做
    head = `<div class="dhead bad">${icon('alert')}<span class="dt">${_t(`它说要接着做，但这一轮已经停了，现在没人在做`)}</span><button class="stopbtn go" data-go-on="${c.id}">${icon('right')}${_t(`让它接着做`)}</button></div>`;
  } else if (!waitFor && !needYou && unanswered(c, now)) {
    // 你最后说的那句后面什么都没有、它也没在干活：不能写「做完了」
    head = `<div class="dhead bad">${icon('alert')}<span class="dt">${_t('你最后这句它还没回就停了')}</span><button class="stopbtn go" data-go-on="${c.id}">${icon('right')}${_t(`让它接着做`)}</button></div>`;
  } else if (L?.started && ended) {
    head = waitFor ? `<div class="dhead done">${stIcon('wait')}<span class="dt">${waitFor}</span><span class="dn">${_t(`这一轮用了`)} <b>${dur(ended - L.started)}</b></span>${count}</div>`
      : `<div class="dhead done">${stIcon(needYou ? 'attn' : stillOn ? 'bgrun' : 'idle')}<span class="dt">${needYou ? _t('这一轮停了，有事等你处理') : stillOn || (L.interrupted ? _t('打断了，在等你说话') : _t(`这一轮做完了`))}</span><span class="dn">${_t(`用了`)} <b>${dur(ended - L.started)}</b></span>${count}</div>`;
  } else {
    head = `<div class="dhead done">${stIcon(c.status === 'bgrun' ? 'bgrun' : waitFor ? 'wait' : needYou ? 'attn' : 'idle')}<span class="dt">${c.status === 'bgrun' ? stillOn || _t('这一轮说完了，后台命令还在跑') : waitFor || (needYou ? _t('有事等你处理') : _t('在等你说话'))}</span></div>`;
  }
  return `<div class="dock${open ? ' open' : ''}">${head}${earlier}${steps}${jobRow}</div>`;
}
// 卡住了，点「让它继续」：把这句直接发给它
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-nudge]'); if (!b || b.disabled) return;
  b.disabled = true; sendReply(b.dataset.nudge, _t('继续（你刚才停住了，接着做没做完的）'));
});
document.addEventListener('click', e => {
  const sj = e.target.closest?.('[data-stop-job]');
  if (sj) {
    e.stopPropagation();
    const pid = +sj.dataset.stopJob, id = sj.dataset.of; if (S.jobStop.has(pid)) return;
    S.jobStop.set(pid, 'busy'); drawFeed(id);
    invoke('stop_job_cmd', {id, pid}).then(() => {
      S.jobOpen.delete(pid); S.jobStop.set(pid, 'gone'); toast(_t('停掉了'));
      setTimeout(() => S.jobStop.delete(pid), 60_000);
    }, err => { S.jobStop.delete(pid); toast(String(err), true); }).finally(() => drawFeed(id));
    return;
  }
  const b = e.target.closest?.('[data-feed-more]'); if (!b) return;
  const id = b.dataset.feedMore; S.feedOpen ??= new Set();
  S.feedOpen.has(id) ? S.feedOpen.delete(id) : S.feedOpen.add(id);
  const c = S.detail?.conversation; if (c?.id === id) setHtml($('#feedbox'), feedHtml(c));
});
T.event.listen('task-live', ({payload: p}) => {
  const hadProblem = S.live[p.id]?.problem;
  S.live[p.id] = p;
  if (hadProblem !== p.problem) renderItems();
  const sc = S.detail?.conversation;
  if (convOf(p.id)?.parent) renderItems();
  if (S.mate === p.id) refreshMate();
  if (S.sel !== p.id) return;
  // 对话记录有新内容：马上刷新消息；否则只换进展那一块
  if (p.grew) { lastDetail = ''; return refreshDetail(); }
  const c = S.detail?.conversation; if (!c || c.id !== p.id) return;
  setHtml($('#feedbox'), feedHtml(c));
  follow();
});

// 输入框里的话打进它的终端
// 刚发出去、对话记录里还没有的话：一条条显示在消息下面（灰一点），记录里有了就去掉。
// 它在干活时发的，CLI 先排着队，手上这步做完才进记录；排着的几条有的 CLI（Claude Code）会并成一条发出去，
// 所以按内容认哪条到了，不按先后，也不因为别的话先到了就把它去掉
const pending = {};   // 任务 id → [{text, at}]
const pendNorm = t => String(t).replace(/<\/?pasted_content[^>]*>/g, '').replace(/\s+/g, '');
function prunePending(id, msgs, busy) {
  const list = pending[id]; if (!list) return false;
  const now = Date.now(), used = new Map();
  // 短的话（「好」「好的」）要和记录里某一行一模一样才算到了，一行只认一次；长的按前 40 个字认（几条被并成一条的也认得出）
  const landed = p => {
    const whole = pendNorm(p.text), key = whole.slice(0, 40), short = whole.length < 8;
    return msgs.some((m, mi) => {
      if (!((m.role === 'user' || m.role === 'command') && m.at >= p.at - 5000)) return false;
      if (!short) return pendNorm(m.text).includes(key);
      const u = used.get(mi) ?? new Set(), li = String(m.text).split('\n').map(pendNorm).findIndex((l, i) => !u.has(i) && l === whole);
      if (li < 0) return false;
      u.add(li); used.set(mi, u); return true;
    });
  };
  const left = list.filter(p => {
    // 点卡片选的：记录里有了新东西（它接着往下走了），或者 20 秒，就不挂了
    if (p.pick) return now - p.at < (p.ok ? 4000 : 20000) && !msgs.some(m => m.at > p.at);
    if (landed(p)) return false;
    // 斜杠命令不进对话记录（或者记成别的样子）：10 秒后不再挂着
    // Gemini 的「!」由 ADE 跑完连输出一起发给它，会进记录，照常等
    if (isSlash(p.text) || (/^\s*!/.test(p.text) && convOf(id)?.cli !== 'agy')) return now - p.at < 10000;
    // 还在排队（它在干活）就一直挂着；闲下来 2 分钟还没到、或者挂了半小时，就不挂了
    return now - p.at < 1800000 && (busy || p.stuck || now - p.at < 120000);
  });
  if (left.length) pending[id] = left; else delete pending[id];
  return left.length < list.length;
}
const VMARK = () => `<i class="vmark" data-tip="${_t('语音输入')}">${icon('mic')}</i>`;
function pendHtml(id) {
  const list = pending[id]; if (!list?.length) return '';
  const busy = working(convOf(id)) || working(S.detail?.conversation);
  return list.map((p, i) => {
    // 终端起来又关了（多半是 CLI 报错退出）：写明没送到、为什么，ADE 还在隔一会儿重试；不想等就取回来
    const st = p.stuck ? `<span class="pfail" data-tip="${esc(p.stuck.why || '')}">${p.stuck.hung ? esc(p.stuck.why) : _t('还没送到：它的终端起来又关了') + (p.stuck.why ? '（' + esc(p.stuck.why.slice(0, 60)) + '）' : '') + _t('，ADE 在重试')}</span><button class="link" data-pend-back="${i}" data-id="${esc(id)}">${_t('取回')}</button>`
      : p.pick ? `<time>${p.ok ? _t('已选') : _t('已选，正在交给它…')}</time>`
      : p.tr && trConf(id).in ? `<time>${_t('正在翻成英文…')}</time>`
      : p.running ? `<time>${_t('正在跑，跑完把输出发给它')}</time>`
      : `<time${busy ? ` data-tip="${_t('它手上这一步做完就会收到')}"` : ''}>${busy ? _t('排队中…') : _t(`发送中…`)}</time>`;
    // 最后一条排着的旁边给一个「马上发」：在干活就先打断，再替你按回车（排着的话有的 CLI 打断后会放回输入框等回车）
    const now = !p.stuck && !p.pick && !p.running && !p.tr && i === list.length - 1 && !isSlash(p.text) && (busy || Date.now() - p.at > 8000)
      ? `<button class="link pnow" data-pend-now="${esc(id)}" data-tip="${busy ? _t('打断它手上这一步，排着的话马上发出去') : _t('还没送到：替你在它的终端里按一下回车')}">${busy ? _t('打断，马上发') : _t('马上发')}</button>` : '';
    // 排着、它还没收到：能撤回来改
    const cli = convOf(id)?.cli, back = busy && !p.stuck && !p.pick && !p.running && !p.tr && !isSlash(p.text)
      ? `<button class="icon-btn pback" data-pend-recall="${i}" data-id="${esc(id)}" ${p.recalling ? 'disabled' : ''} aria-label="${_t('撤回')}" data-tip="${_t('撤回')}" data-tip-sub="${cli === 'codex' ? _t('Codex 会先停下手上这一步，这句放回输入框') : _t('放回输入框，改好再发')}">${icon('recall')}</button>` : '';
    return `<div class="msg user pending"><div class="who">${p.voice ? VMARK() : ''}${_t(`你`)}　${st}${now}${back}</div><div class="bubble">${userBubble(p.text.length > 300 ? p.text.slice(0, 300) + '…' : p.text)}</div>${userImgs(p.text)}</div>`;
  }).join('');
}
T.event.listen('send-stuck', ({payload: p}) => {
  const key = pendNorm(p.text ?? '').slice(0, 40);
  let hit = (pending[p.id] ?? []).find(x => key && pendNorm(x.text).startsWith(key));
  // 页面上没挂着（ADE 重启过）：补一条，让你知道这句还没送到
  if (!hit && p.text && !p.text.startsWith('（ADE')) (pending[p.id] ??= []).push(hit = {text: p.text, at: Date.now()});
  if (!hit) return;
  hit.stuck = {why: p.why, tries: p.tries, hung: p.hung}; hit.at = Date.now();
  if (S.sel === p.id) showPending(p.id);
});
document.addEventListener('click', async e => {
  const pn = e.target.closest?.('[data-pend-now]');
  if (pn) { pn.disabled = true; const was = pn.textContent; pn.textContent = _t('正在发…'); const back = () => { pn.disabled = false; pn.textContent = was; }; invoke('flush_queued', {id: pn.dataset.pendNow}).then(() => setTimeout(back, 4000), err => { toast(String(err)); back(); }); return; }
  const b = e.target.closest?.('[data-pend-back],[data-pend-recall]'); if (!b) return;
  const id = b.dataset.id, p = pending[id]?.[+(b.dataset.pendBack ?? b.dataset.pendRecall)]; if (!p || p.recalling) return;
  if (b.dataset.pendRecall) {
    p.recalling = true; showPending(id);
    try { await invoke('recall_queued', {id, text: p.sent ?? p.text}); }
    catch (err) { p.recalling = false; showPending(id); lastDetail = ''; refreshDetail(); return toast(String(err)); }
  } else await invoke('cancel_relaunch', {id}).catch(() => {});
  pending[id] = (pending[id] ?? []).filter(x => x !== p); if (!pending[id].length) delete pending[id];
  showPending(id);
  const ta = $('#reply');
  if (ta && S.sel === id) { ta.value = ta.value ? ta.value + '\n' + p.text : p.text; saveDraft(id, ta.value); autoGrow(ta); syncSendBtn(); syncQuick(); ta.focus(); }
  else saveDraft(id, [drafts()[id], p.text].filter(Boolean).join('\n'));
});
// 输入框右上角的「常用的话」：你最近 30 天最常发的 5 句，点一下就发出去；开始打字就收起来
S.quick = null;
// 常用的话：输入框空着才显示（发出去以后输入框是代码清空的，没有 input 事件，也要显示回来）
function syncQuick() { const qp = $('#qprompts'), ta = $('#reply'); if (qp && ta) qp.hidden = !!ta.value.trim() || !(S.quick?.length || sugOf(S.sel)); }
// ---------- 下一句的提示：一轮做完、输入框空着，用这一家最便宜的模型猜你下一句（结合你的习惯），放在快捷短语最前面 ----------
// 点了 / 输入框空着按 Tab：直接发出去；同一轮只要一次
S.sug = {};   // 任务 id → {key, text}
// 你已经回过了（记录里有、或正在发）、它又在干活：那句是接着上一轮猜的，过时了，不再显示
function sugStale(id) {
  if (pending[id]?.length || working(convOf(id)) || working(S.detail?.conversation)) return true;
  const last = (S.detail?.messages ?? []).filter(m => m.role === 'assistant' || (m.role === 'user' && !/^\s*(\[ADE · (?!Updated instructions)|（ADE )/.test(m.text))).at(-1);
  return last?.role === 'user';
}
const sugOf = id => { const x = S.sug[id]; return x && x.key === sugKey() && !sugStale(id) ? x.text : null; };
function sugKey() { const m = (S.detail?.messages ?? []).filter(m => m.role === 'assistant').at(-1); return m ? m.at + ':' + m.text.length : ''; }
function maybeSuggest(c) {
  const id = c?.id, key = sugKey();
  if (!id || !key || c.status === 'busy' || c.host || $('#reply')?.value.trim()) return;
  if (S.sug[id]?.key === key) return;
  S.sug[id] = {key, text: null};
  invoke('suggest_next', {id}).then(t => { if (S.sug[id]?.key === key) { S.sug[id].text = t || null; if (S.sel === id) renderQuick(); } }).catch(() => {});
}
// 猜的那句过时了 / 又能用了：马上换，不等下次重画
function refreshSug() { if ($('#qprompts') && ($('#qprompts .sugchip')?.dataset.sug ?? null) !== (sugOf(S.sel) || null)) renderQuick(); }
function renderQuick() {
  const box = $('#qprompts'), ta = $('#reply'); if (!box) return;
  // 一小时换一次（ADE 一直开着，常说的话也会变）
  if (!S.quick || Date.now() - (S.quickAt ?? 0) > 3600_000) {
    S.quickAt = Date.now();
    invoke('top_prompts').then(l => { S.quick = l ?? []; renderQuick(); }).catch(() => {});
    if (!S.quick && !sugOf(S.sel)) return;
  }
  S.quick ??= [];
  const sg = sugOf(S.sel);
  box.hidden = !!ta?.value.trim() || !(S.quick.length || sg);
  box.innerHTML = (sg ? `<button class="sugchip" data-sug="${esc(sg)}" data-tip="${_t('猜你下一句想说的；点一下或按 Tab 就发出去')}">${icon('spark')}${esc(sg)}<kbd>Tab</kbd></button>` : '')
    + S.quick.map(q => `<button data-quick="${esc(q)}${_t(`" data-tip="点一下就发出去">`)}${esc(q)}</button>`).join('');
}
// 每个任务没发出去的草稿（存在本机，重开 ADE 也在）
function drafts() { return savedMap('drafts'); }
function saveDraft(id, text) {
  const all = drafts();
  if (text.trim()) all[id] = text; else delete all[id];
  localStorage.setItem('drafts', JSON.stringify(all));
}
// sent：你刚发出去的这一下才拉到最底；之后它的状态变化（送到了、翻译好了、收起来了）不动你正在看的位置
function showPending(id, sent) { setHtml($('#pendbox'), pendHtml(id)); refreshSug(); showNudge(); if (sent) { upAt = 0; stick = true; } follow(); }
// fixed：按钮发的固定一句（选项、要你做的、接着做、/compact）——只发这句，下面输入框里写了一半的话不动
// S.voiced[任务]：输入框里这句有语音说的，发出去要标出来；voice：不经过输入框、直接发的语音
S.voiced = {};
document.addEventListener('input', e => { if (e.target.id === 'reply' && !e.target.value.trim()) delete S.voiced[S.sel]; });   // 清空了重新打的不算
async function sendReply(id, fixed, viaTarget, voice) {
  const ta = $('#reply'), own = fixed == null;
  // 选了「发给：研发」：直接打进他的终端，主 agent 那边不上屏。选的人已经没在跑了：不偷偷改发给主 agent，话（和附件）留着让你重选
  const chose = (own || viaTarget) ? S.sendTo[id] : null;
  const to = chose ? sendTarget(id) : null;
  if (chose && !to) {
    setHtml($('#tgtpick'), tgtPill(id)); if (ta) ta.placeholder = _t('接着跟它说…（回车发送，Shift+回车换行）');
    toast(_t('你选的那个人已经没在跑了，话没发出去；看一下发给谁再发'));
    return false;
  }
  if (own && !ta?.value.trim() && !(S.atts[id]?.length)) return ta?.focus();
  // 写了 @@「某人」：这句话是给那个人的，ADE 直接替你发过去，不经过 agent，也不等他回复
  if (own && S.bridge && /@@「[^」\n]{1,60}」/.test(ta.value)) return sendToPeople(id, ta);
  const attSnap = own ? (S.atts[mainKey()] ?? []).slice() : [];
  const raw = own ? ta.value : '', text = await withMentions(own ? withAtts(ta.value.trim()) : String(fixed).trim(), id);
  // 没发出去：附件也放回去（不然输入框里的「[图1]」对不上图）
  const restore = () => { if (own && !ta.value) { ta.value = raw; saveDraft(id, raw); autoGrow(ta); syncQuick(); if (attSnap.length) { S.atts[mainKey()] = attSnap; renderAtts(); } } };
  if (!text) return;
  const clear = () => { if (own) { ta.value = ''; saveDraft(id, ''); autoGrow(ta); syncSendBtn(); syncQuick(); } };
  const c = convOf(id) ?? S.detail?.conversation;
  if (asking?.id === id) {
    // 问了好几个：写的这句算第一个还没选的；别的还没选完就先不发，话留在输入框里
    const left = asking.picks.map((p, i) => answered(p) ? -1 : i).filter(i => i >= 0);
    if (!left.length) return toast(_t('几个问题都选好了，点「提交」'));
    if (left.length > 1) return toast(`${_t('还有')} ${left.length - 1} ${_t('个问题没选，先在上面选好')}`);
    clear(); return answerAsking(text);
  }
  if (to) {
    clear();
    try { await invoke('send_to_task', {id: to.id, text: await trSend(to.id, text)}); toast(`${_t('已发给「')}${to.role || _t('子任务')}」`); return true; }
    catch (e) { restore(); toast(String(e)); return false; }
  }
  // 回车后马上上屏、拉到底，不等终端和对话记录
  voice ||= own && !!S.voiced[id]; if (own) delete S.voiced[id];
  if (voice) invoke('voiced', {id, text}).catch(() => {});
  const mine = {text, voice, at: Date.now(), running: !!c?.terminal && c.cli === 'agy' && /^\s*!\s*\S/.test(text) && !text.trim().includes('\n')};
  (pending[id] ??= []).push(mine); clear(); showPending(id, true);
  // 话发出去了，「要你做的」卡片马上收起（不等对话记录刷新）
  { const tc = $('#todocard'); if (tc && S.sel === id && !tc.hidden) { tc.hidden = true; foldTodoSection(); } }
  try {
    mine.tr = true; showPending(id);
    const say = await trSend(id, text);
    mine.tr = false; mine.sent = say; showPending(id);
    if (c?.terminal) { await invoke('send_to_task', {id, text: say}); if (mine.running) { mine.running = false; showPending(id); } }
    else {
      // 停了：接上之前的对话，这句话作为第一句
      const note = await invoke('resume_conversation', {id, cwd: c.cwd, prompt: say});
      ensureTerm(id); if (note) toast(note);
      lastOverview = ''; await refreshOverview();
    }
    lastDetail = ''; setTimeout(refreshDetail, 600);
    return true;
  } catch (e) {
    // 没发出去：话放回输入框，别丢
    pending[id] = (pending[id] ?? []).filter(p => p !== mine); if (!pending[id].length) delete pending[id];
    showPending(id);
    restore();
    toast(String(e));
    if (S.detail?.conversation?.id === id) setTodo(S.detail, S.detail.conversation);
    return false;
  }
}
// 它在问你：Claude 用提问工具问的（从对话记录读，选项原样列出来），或者终端里的确认菜单（信任目录、允许执行…）。
// 卡片出在输入框上面，点选项就答；想自己写，直接在输入框里写
let menuSig = null, asking = null, shownMenu = null;
// 主任务页也看它派出去的角色：哪个角色在等你确认 / 在问你，卡片照样出在这里，点了直接回给那个角色；
// 两边看的是同一个终端，在哪边回了，另一边的卡片都会消失
const askOf = tid => Promise.all([invoke('pending_question', {id: tid}).catch(() => null), invoke('term_menu', {id: tid}).catch(() => null)]);
async function pollMenu(id) {
  let [q, m] = await askOf(id), from = null;
  const c = convOf(id);
  if (!q && !m && c && !c.parent) {
    const kids = kidsOf(id).filter(k => k.terminal);
    const got = await Promise.all(kids.map(k => askOf(k.id)));
    const i = got.findIndex(([kq, km]) => kq || km);
    if (i >= 0) [[q, m], from] = [got[i], kids[i]];
  }
  const card = $('#menucard'); if (!card || S.sel !== id) return;
  const tid = from?.id ?? id, who = from ? `「${esc(from.role || _t('子任务'))}」` : '';
  const sig = tid + JSON.stringify(q ?? m ?? null);
  // 刚点过的那张：CLI 还没来得及换屏，几秒内照样当它没了，别又冒出来闪一下；过了还在（没点上），再出来
  if (cardMute && cardMute.sig === sig && Date.now() < cardMute.until) { card.hidden = true; return; }
  if (sig === menuSig) return; menuSig = sig;
  asking = q ? {id: tid, from, tool: q.tool, questions: q.questions, picks: (S.askPicks ??= {})[sig] ??= q.questions.map(() => null), sig} : null;   // 切走再回来、中间换成别的卡片再换回来：选了一半的都还在
  shownMenu = m ? {id: tid, question: m.question} : null;
  card.hidden = !q && !m;
  { const sc = convOf(S.sel); if (sc) renderAttn(sc); }
  $('#reply') && ($('#reply').placeholder = q && !from ? _t('选一个，或者直接写你的回答（回车发送）') : _t('接着跟它说…（回车发送，Shift+回车换行）'));
  if (q) { if (!from) setHtml($('#feedbox'), ''); return renderAsking(); }
  // 认识的问题和选项显示中文，鼠标停上去看原文；问的是哪条命令、哪些改动也列出来
  const goKid = from ? `<button class="link kidgo" data-report="${from.id.slice(0, 8)}">${_t('看它在做什么')}</button>` : '';
  if (m) card.innerHTML = `<div class="q">${icon('help')}<span title="${esc(m.question)}">${who ? who + _t('在问：') : esc(modelName(convOf(tid)?.cli ?? 'claude')) + _t(' 在问：')}${esc(m.title || _t('要你选一下'))}</span>${goKid}</div>
    ${m.detail.length ? `<pre class="mdetail">${esc(m.detail.join('\n'))}</pre>` : ''}
    <div class="opts">${m.options.length ? m.options.map(([k, l], i) => `<button class="ghost sm" data-menu="${tid}" data-key="${esc(k)}" title="${esc(l)}">${esc(m.shown[i] ?? l)}</button>`).join('')
      : `<button class="primary sm" data-key-press="enter" data-id="${tid}${_t(`">确认（回车）`)}</button><button class="ghost sm" data-key-press="esc" data-id="${tid}${_t(`">取消（Esc）`)}</button>`}</div>`;
  if (m && !m.options.length) invoke('term_screen', {id: tid}).then(t => { const c = $('#menucard'); if (t && c && S.sel === id && !c.querySelector('.mscreen')) c.querySelector('.opts')?.insertAdjacentHTML('beforebegin', `<pre class="mdetail mscreen">${esc(t)}</pre>`); });
}
// 多选题（multiSelect）：这一题选的是一组，点一下勾上 / 去掉，选完点提交
const picked = (a, qi, oi) => Array.isArray(a.picks[qi]) ? a.picks[qi].includes(oi) : a.picks[qi] === oi;
// 一题的回答：选第几项（数字）/ 多选的几项（数组）/ 自己写的（{text}，没选项的题、或者点了「不用」）
const answered = p => Array.isArray(p) ? p.length > 0 : p && typeof p === 'object' ? !!p.text?.trim() : p != null;
function renderAsking() {
  const a = asking, multi = a.questions.length > 1 || a.questions.some(q => q.multi || !q.options.length);
  const done = a.picks.filter(answered).length;
  // 一个问题一块：标题（几个问题时带序号），选项是带圆点的一行行，选中的描蓝边、圆点填上
  const who = a.from ? `「${esc(a.from.role || _t('子任务'))}」` : '';
  const goKid = a.from ? `<button class="link kidgo" data-report="${a.from.id.slice(0, 8)}">${_t('看它在做什么')}</button>` : '';
  // 写明是谁在问：「研发」/ Codex / Claude，不写「它」
  const asker = who || esc(modelName(convOf(a.id)?.cli ?? 'claude'));
  const async = a.tool.startsWith('codex:');
  const hint = `${async ? _t('它没停下，接着在做；') : ''}${multi ? `${_t(`已选`)} ${done} / ${a.questions.length}，` : _t('点一个就发出去，')}${a.from ? _t('回给它；下面输入框是跟主 agent 说的') : _t(`也可以直接在下面写`)}`;
  $('#menucard').innerHTML = `<div class="askhead">${icon('help')}<span>${asker}${who ? _t('在问你') : _t(' 问你')}${multi ? ` ${a.questions.length} ${_t(`个问题`)}` : ''}</span>${multi ? '' : `<small>${hint}</small>`}${goKid}</div>` + a.questions.map((q, qi) => `<div class="ask">
      <div class="aq">${multi ? `<i>${qi + 1}</i>` : ''}<span>${esc(q.question)}${q.multi ? `<small>${_t('可多选')}</small>` : ''}</span></div>
      ${q.options.length ? '' : `<div class="afree"><input class="ainput" data-ask-text="${qi}" value="${esc(a.picks[qi]?.text ?? '')}" placeholder="${_t('在这里写')}"><button class="ghost sm${a.picks[qi]?.text === _t('不用') ? ' on' : ''}" data-ask-skip="${qi}">${_t('不用')}</button></div><span class="nimgs" data-nimgs="${qi}">${noteImgs(askAttKey(a), a.picks[qi]?.text)}</span>`}
      <div class="aopts" role="${q.multi ? 'group' : 'radiogroup'}" aria-label="${esc(q.question)}">${q.options.map((o, oi) => `<button role="${q.multi ? 'checkbox' : 'radio'}" aria-checked="${picked(a, qi, oi)}" class="aopt ${picked(a, qi, oi) ? 'on' : ''}${q.multi ? ' multi' : ''}" data-ask="${qi}" data-opt="${oi}"><em></em><div><b>${optName(o.label)}</b>${o.description ? `<span>${esc(o.description)}</span>` : ''}</div></button>`).join('')}</div></div>`).join('')
    + (multi ? `<div class="askfoot"><span>${hint}</span><button class="primary sm" data-ask-submit ${done === a.questions.length ? '' : 'disabled'}${_t(`>提交`)}</button></div>` : '');
}
function lockCard() { document.querySelectorAll('#menucard button').forEach(b => b.disabled = true); }
// 点了确认卡 / 提问卡：卡片马上收起，你选的马上作为一句「你」上屏；没答上再把卡片放回来
let cardMute = null;
function cardAnswered(label) {
  const id = S.sel, card = $('#menucard');
  cardMute = {sig: menuSig, until: Date.now() + 4000};
  menuSig = null;
  if (card) card.hidden = true;
  { const sc = convOf(id); if (sc) renderAttn(sc); }
  const mine = label && id ? {text: label, at: Date.now(), pick: true} : null;
  if (mine) { (pending[id] ??= []).push(mine); showPending(id, true); }
  const undo = () => {
    // 没答上：去掉上屏的那句，卡片重新读一次
    cardMute = null;
    if (mine) { pending[id] = (pending[id] ?? []).filter(p => p !== mine); if (!pending[id].length) delete pending[id]; showPending(id); }
    S.sel && pollMenu(S.sel);
  };
  // 按进去了：这句再留几秒就收，不等对话记录（Gemini 跑命令不进记录，以前会一直挂着「正在交给它」）
  undo.ok = () => { if (!mine) return; mine.ok = true; mine.at = Date.now(); showPending(id); setTimeout(() => showPending(id), 4200); };
  return undo;
}
async function answerAsking(text) {
  const a = asking; if (!a) return;
  lockCard();
  // 自己写的话，算第一个还没选的问题的回答
  const free = text ? a.picks.findIndex(p => !answered(p)) : -1;
  const ans = (q, i) => { const p = a.picks[i]; return i === free ? {pick: null, picks: [], text} : Array.isArray(p) ? {pick: null, picks: p, text: null} : p && typeof p === 'object' ? {pick: null, picks: [], text: withCardAtts(askAttKey(a), p.text.trim())} : {pick: p, picks: [], text: null}; };
  const answers = a.questions.map(ans);
  const said = answers.map((x, i) => x.text ?? [x.pick, ...x.picks].filter(j => j != null).map(j => a.questions[i].options[j]?.label).filter(Boolean).join('、')).filter(Boolean).join('；');
  asking = null;
  const undo = cardAnswered((a.from ? `${_t('回给「')}${a.from.role || _t('子任务')}」：` : '') + said);
  (S.menuPicked ??= {})[a.id] = Date.now(); renderAttnNow(a.id);
  try { await invoke('answer_question', {id: a.id, tool: a.tool, answers}); delete S.askPicks[a.sig]; setTimeout(() => S.sel && pollMenu(S.sel), 700); setTimeout(() => S.sel && pollMenu(S.sel), 2000); }
  catch (e) { toast(String(e)); undo(); }
}
const renderAttnNow = id => { const c = S.detail?.conversation; if (c) renderAttn(c); };
async function chooseMenu(id, key, label) {
  const question = shownMenu?.id === id ? shownMenu.question : null;
  const undo = cardAnswered(label ? `${_t('选了：')}${label}` : '');
  (S.menuPicked ??= {})[id] = Date.now(); renderAttnNow(id);
  try { await invoke('choose_menu', {id, key, question}); undo.ok(); setTimeout(() => S.sel && pollMenu(S.sel), 700); setTimeout(() => S.sel && pollMenu(S.sel), 2000); } catch (e) { delete S.menuPicked[id]; toast(String(e)); undo(); }
}
// ---------- 附件：输入框里粘贴图片 / 文件，或者从 Finder 拖进来；发出去时把路径带上，模型自己打开 ----------
S.atts = {};   // 'new' 或任务 id → [{path, name}]
const mainKey = () => S.sel && S.sel !== 'new' ? S.sel : 'new';
// 子代理抽屉开着时，附件、@、语音都进它的输入框，用法跟主对话一样；附件和 @ 按 key 各记各的
const subTa = () => $('#fileview:not([hidden]) #sub-say');
const attKey = () => subTa()?.dataset.key ?? mainKey();
const sayBox = () => subTa() ?? $('#reply') ?? $('#prompt');
const tokBoxes = () => [$('#reply'), $('#prompt'), subTa()].filter(Boolean);
function attsHtml(key) {
  const list = S.atts[key] ?? [];
  return list.map((a, i) => `<span class="att" data-tip="${esc(a.path)}">${icon(/\.(png|jpe?g|gif|webp|heic)$/i.test(a.name) ? 'image' : 'file')}${a.tag ? `<b class="atag">${esc(a.tag.slice(1, -1))}</b>` : ''}<span>${esc(a.name)}</span><button data-att-del="${i}${_t(`" data-tip="去掉">`)}${icon('x')}</button></span>`).join('');
}
function renderAtts() {
  setTimeout(() => { for (const t of tokBoxes()) window.syncTokens?.(t); }, 0);
  document.querySelectorAll('.atts').forEach(el => { const k = el.dataset.for ?? mainKey(); el.innerHTML = attsHtml(k); el.hidden = !(S.atts[k]?.length); }); }
// 你发的话里带的附件（ADE 发出去时写成「[图1：/路径]」）：气泡里只留「[图1]」，图在气泡下面摆缩略图（点开看大图）；
// Claude 的记录里另有这张图（user-image）时不重复摆
const ATT_RE = /\[(图|视频|文件|Image|Video|File)\s*(\d+)[：:]\s*([^\]\n]+?)\]/g;
const isImgPath = p => /\.(png|jpe?g|gif|webp|heic)$/i.test(p.trim());
const isVidPath = p => /\.(mp4|mov|m4v|webm|3gp|mkv)$/i.test(p.trim());
function userBubble(text) {
  return esc(text).replace(/(@{1,2})「([^」\n]{1,60})」/g, '<span class="atref">$1$2</span>').replace(/\[(图|视频|文件|Image|Video|File)\s*(\d+)[：:]\s*([^\]\n]+?)\]/g, (m, k, n, p) => `<span class="attref" data-tip="${p}">[${k}${n}]</span>`);
}
function userImgs(text, next) {
  const all = [...String(text).matchAll(ATT_RE)].map(m => m[3].trim()), paths = all.filter(isImgPath), vids = all.filter(isVidPath);
  const shown = new Set(next?.role === 'user-image' ? next.parts.map(p => p.text) : []);
  const list = paths.filter(p => !shown.has(p));
  // 视频：就地能播（手机拍的发过来，电脑上直接看）
  const v = vids.map(p => `<video class="uvid" controls preload="metadata" src="adefile://localhost${encodeURI(p)}" data-tip="${esc(p)}"></video>`).join('');
  return list.length || v ? `<div class="uimgs">${list.map(p => `<a class="imgcard" href="#" data-file="${esc(p)}" data-tip="${esc(p)}"><img loading="lazy" src="${fileSrc(p)}" alt=""></a>`).join('')}${v}</div>` : '';
}
// 加附件：在光标那儿插一个「[图1]」，发出去时换成路径，图就在你贴的那两个字中间
function addAtt(path, name) {
  const tag = pushAtt(S.atts[attKey()] ??= [], path, name);
  const ta = sayBox();
  if (ta) putTag(ta, tag);
  renderAtts();
}
function pushAtt(list, path, name) {
  const img = /\.(png|jpe?g|gif|webp|heic)$/i.test(name || path);
  // 编号取没用过的最小的那个（删了图1 再加，不会出现两个图2）
  const kind = img ? _t('图') : isVidPath(name || path) ? _t('视频') : _t('文件'), used = new Set(list.map(a => a.tag));
  let n = 1; while (used.has(`[${kind}${n}]`)) n++;
  const tag = `[${kind}${n}]`;
  list.push({path, name: name || path.split('/').pop(), tag, img});
  return tag;
}
function putTag(ta, tag) {
  const a = ta.selectionStart ?? ta.value.length, b = ta.selectionEnd ?? a;
  ta.value = ta.value.slice(0, a) + tag + ta.value.slice(b);
  ta.setSelectionRange(a + tag.length, a + tag.length);
  ta.dispatchEvent(new Event('input', {bubbles: true}));
}
// ---------- 卡片里的回答框（「要你做的」、提问卡）也能贴图、拖文件：框里一个「[图1]」，下面摆缩略图；把记号删掉就是不要这张 ----------
S.cardAtts = {};   // 卡片 → [{path, name, tag}]
const CARD_IN = '.tnote,.ainput';
const askAttKey = a => 'ask:' + a.id + ':' + a.tool;
const cardAttKey = el => el.matches('.tnote') ? el.dataset.tnote : asking ? askAttKey(asking) : '';
function noteImgs(key, text) {
  return (S.cardAtts[key] ?? []).filter(a => text?.includes(a.tag)).map(a => `<span class="nimg" data-tip="${esc(a.path)}">${a.img ? `<a href="#" data-file="${esc(a.path)}"><img src="${fileSrc(a.path)}" alt=""></a>` : icon('file')}<b>${esc(a.tag.slice(1, -1))}</b>${a.img ? '' : `<span>${esc(a.name)}</span>`}<button data-nimg-del="${esc(a.tag)}" data-tip="${_t('去掉')}">${icon('x')}</button></span>`).join('');
}
const cardImgBox = el => el.closest('.trow,.ask')?.querySelector(`[data-nimgs="${CSS.escape(el.dataset.tk ?? el.dataset.askText)}"]`);
function addCardAtt(el, path, name) {
  // 存图这会儿卡片可能重画过：找回同一个框；真没了就放进下面的大输入框，不丢
  const sel = el.matches('.tnote') ? `.tnote[data-tnote="${CSS.escape(el.dataset.tnote)}"][data-tk="${CSS.escape(el.dataset.tk)}"]` : `.ainput[data-ask-text="${el.dataset.askText}"]`;
  const now = el.isConnected ? el : document.querySelector(sel);
  if (!now) return addAtt(path, name);
  putTag(now, pushAtt(S.cardAtts[cardAttKey(now)] ??= [], path, name));
  now.focus();
}
const withCardAtts = (key, text) => (S.cardAtts[key] ?? []).reduce((t, a) => t.split(a.tag).join(`[${a.tag.slice(1, -1)}：${a.path}]`), text);
document.addEventListener('input', e => {
  if (!e.target.matches?.(CARD_IN)) return;
  const b = cardImgBox(e.target); if (b) b.innerHTML = noteImgs(cardAttKey(e.target), e.target.value);
});
document.addEventListener('click', e => {
  const x = e.target.closest?.('[data-nimg-del]'); if (!x) return;
  e.preventDefault(); e.stopPropagation();
  const el = [...x.closest('.trow,.ask')?.querySelectorAll(CARD_IN) ?? []].find(i => cardImgBox(i)?.contains(x));
  if (!el) return;
  const key = cardAttKey(el), tag = x.dataset.nimgDel;
  S.cardAtts[key] = (S.cardAtts[key] ?? []).filter(a => a.tag !== tag);
  el.value = el.value.split(tag).join(''); el.dispatchEvent(new Event('input', {bubbles: true})); el.focus();
}, true);
{
  const say = t => { const id = S.detail?.conversation?.id; if (id && t) sendReply(id, t, true); };
  document.addEventListener('click', e => { const b = e.target.closest?.('[data-sug]'); if (b) { e.stopPropagation(); say(b.dataset.sug); } }, true);
  document.addEventListener('keydown', e => { if (e.key === 'Tab' && !e.shiftKey && e.target?.id === 'reply' && !e.target.value && sugOf(S.sel) && !$('#atpop') && !$('#slashpop:not([hidden])')) { e.preventDefault(); if (!e.repeat) say(sugOf(S.sel)); } });
}
// ---------- @ 别的任务：输入框里打 @，选一个任务，插进「@「标题」」；发出去时在话后面补上那个任务的背景 ----------
// 只是引用（告诉当前任务有这么个任务、它最近的结论、怎么看全文），不替你给那个任务发话
S.mentions = {};   // 输入框（attKey）→ {标题: 任务 id}
function mentionCands(q, cur) {
  const all = (S.overview?.conversations ?? []).filter(c => !c.archived && c.id !== cur);
  const proj = convOf(cur)?.project ?? S.project, low = q.toLowerCase();
  const pname = id => projectOf(id)?.name ?? '';
  // 只能 @ 主任务（角色子任务、帮手、交叉评审不算）
  // 先同项目在活跃的，再别的项目在活跃的，最后其余的（同项目在前），各档按最近动静
  // 活跃：终端开着、在干活 / 在问 / 在等，或者 6 小时内有动静
  const now = Date.now();
  const active = c => c.terminal || !['ended', 'handed', 'done', 'stopped', 'idle'].includes(c.status) || now - c.last_at < 6 * 3600_000;
  const tier = c => active(c) ? (c.project === proj ? 0 : 1) : (c.project === proj ? 2 : 3);
  return all.filter(c => !c.parent && (!q || niceTitle(c.title).toLowerCase().includes(low) || pname(c.project).toLowerCase().includes(low)))
    .sort((a, b) => tier(a) - tier(b) || b.last_at - a.last_at).slice(0, 8);
}
async function withMentions(text, cur) {
  const map = S.mentions[cur ?? 'new'] ?? {}, hits = [...new Set([...text.matchAll(/(?<!@)@「([^」\n]{1,60})」/g)].map(m => m[1]))].filter(t => map[t]);
  if (!hits.length) return text;
  const lines = [];
  for (const t of hits) {
    const id = map[t], c = convOf(id);
    let last = '';
    try { const d = await invoke('conversation', {id, limit: 8}); last = [...(d.messages ?? [])].reverse().find(m => m.role === 'assistant' && m.text.trim().length > 20)?.text ?? ''; } catch {}
    const tail = last.replace(/\s+/g, ' ').trim().slice(-600);
    const where = c?.host ? `${_t('在')} ${hostOf(c.host)?.name ?? _t('另一台电脑')} ${_t('上跑，只能看')}` : `${_t('看全文用')} \`ade read ${id}\`${_t('，确实需要它帮忙时再用')} \`ade send ${id} "…"\``;
    lines.push(`- 「${t}」（${projectOf(c?.project)?.name ?? ''}，id ${id}）${tail ? `${_t('它最近的结论（末尾一段）：')}${tail}` : _t('还没有结论')}；${where}`);
  }
  return `${text}\n\n[ADE · 提到的任务]\n${lines.join('\n')}`;
}
{
  let st = null;   // {ta, from, q, i, list, person}
  let peopleTimer = 0;
  const box = () => $('#atpop') ?? document.body.appendChild(Object.assign(document.createElement('div'), {id: 'atpop'}));
  const hide = () => { st = null; $('#atpop')?.remove(); };
  const draw = () => {
    if (!st?.list.length && !st?.person) return hide();
    const b = box(), r = st.ta.getBoundingClientRect();
    if (st.person) {
      const hd = !st.q ? (st.list.length ? _t('常联系的，也可以输入名字搜') : _t('输入名字搜人')) : st.searching ? _t('在搜…') : st.bad ? `${_t('搜不了：')}${esc(st.bad)}` : st.list.length ? _t('选一个人（↑↓ 选，回车）') : `${_t('没找到「')}${esc(st.q)}${_t('」')}`;
      b.innerHTML = `<div class="ap-h">${_t('找人（')}${esc(S.bridge?.name ?? '')}${_t('）：')}${hd}</div>` + st.list.map((p, i) => `<button class="ap-row ${i === st.i ? 'on' : ''}" data-ap="${i}">${rcAv(p.name, p.avatar)}<b>${esc(p.name)}</b>${p.note ? `<span class="ap-note">${esc(p.note)}</span>` : ''}${p.tag ? `<span class="ap-proj">${esc(p.tag)}</span>` : ''}</button>`).join('');
      b.style.left = r.left + 'px'; b.style.width = Math.min(520, r.width) + 'px'; b.style.bottom = (innerHeight - r.top + 6) + 'px';
      return;
    }
    b.innerHTML = `<div class="ap-h">${_t('提到一个任务（↑↓ 选，回车）；要给人发消息用 @@')}</div>` + st.list.map((c, i) => `<button class="ap-row ${i === st.i ? 'on' : ''}" data-ap="${i}">${stIconOf(c, c.status)}<span class="ap-proj">${esc(projectOf(c.project)?.name ?? '')}</span><b>${esc(niceTitle(c.title))}</b><time>${when(c.last_at)}</time></button>`).join('');
    b.style.left = r.left + 'px'; b.style.width = Math.min(520, r.width) + 'px'; b.style.bottom = (innerHeight - r.top + 6) + 'px';
  };
  const pick = i => {
    if (st?.person) {
      const p = st.list[i]; if (!p) return;
      // 接待页：选中的人放到「发给」那一行，不留在话里
      if (st.ta.id === 'rc-say') {
        const ta = st.ta, from = st.from; ta.value = ta.value.slice(0, from) + ta.value.slice(ta.selectionStart); ta.setSelectionRange(from, from);
        rcTarget = null; if (!rcTo.includes(p.name)) rcTo.push(p.name);
        if (p.avatar && !rcPic(p.name)) (S.people ??= []).push(p);
        rcSay[rcKey(S.sel)] = ta.value; hide(); rcDrawTo(); ta.focus(); return;
      }
      const ta = st.ta, ins = `@@「${p.name.replace(/[」\n]/g, ' ')}」 `;
      ta.value = ta.value.slice(0, st.from) + ins + ta.value.slice(ta.selectionStart);
      const at = st.from + ins.length; ta.setSelectionRange(at, at);
      hide(); ta.focus(); ta.dispatchEvent(new Event('input', {bubbles: true}));
      return;
    }
    const c = st?.list[i]; if (!c) return hide();
    const ta = st.ta, t = niceTitle(c.title).replace(/[」\n]/g, ' ').slice(0, 40), ins = `@「${t}」 `;
    ta.value = ta.value.slice(0, st.from) + ins + ta.value.slice(ta.selectionStart);
    const at = st.from + ins.length; ta.setSelectionRange(at, at);
    (S.mentions[ta.id === 'prompt' ? 'new' : attKey()] ??= {})[t] = c.id;
    hide(); ta.focus(); ta.dispatchEvent(new Event('input', {bubbles: true}));
  };
  document.addEventListener('input', e => {
    const ta = e.target; if (!['reply', 'prompt', 'rc-say', 'sub-say'].includes(ta?.id)) return;
    // 只在行首或空格后面的 @ 才弹（邮箱、@types/node 这种不弹）
    const before = ta.value.slice(0, ta.selectionStart);
    const pm = S.bridge && ta.id !== 'sub-say' && before.match(/(^|\s)@@([^\s@「」]{0,40})$/);
    if (pm) {
      const q = pm[2], keep = st?.person && st.q === q ? st.list : q ? [] : S.people ?? [];
      st = {ta, from: before.length - pm[2].length - 2, q, i: 0, list: keep, person: true, searching: !!q};
      draw();
      clearTimeout(peopleTimer);
      peopleTimer = setTimeout(async () => {
        let bad = '';
        const list = await invoke('bridge_people', {q}).catch(e => { bad = String(e); return []; });
        if (!q && !bad) S.people = list;
        if (st?.person && st.q === q) { st.list = list; st.i = 0; st.searching = false; st.bad = bad; draw(); }
      }, q ? 250 : 0);
      return;
    }
    const m = before.match(/(^|\s)@([^\s@「」]{0,20})$/);
    if (!m || ta.id === 'rc-say') return hide();
    const cur = ta.id === 'prompt' ? null : S.sel;
    st = {ta, from: before.length - m[2].length - 1, q: m[2], i: 0, list: mentionCands(m[2], cur)};
    draw();
  });
  document.addEventListener('keydown', e => {
    if (!st || e.target !== st.ta || e.isComposing) return;
    if (st.person && (e.key === 'Enter' || e.key === 'Tab') && !st.list.length) { if (!st.q) hide(); else e.preventDefault(); return; }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); st.i = (st.i + (e.key === 'ArrowDown' ? 1 : st.list.length - 1)) % st.list.length; draw(); }
    else if (e.key === 'Enter' || e.key === 'Tab') { e.preventDefault(); e.stopImmediatePropagation(); pick(st.i); }
    else if (e.key === 'Escape') { e.preventDefault(); hide(); }
  }, true);
  document.addEventListener('mousedown', e => { const r = e.target.closest?.('[data-ap]'); if (r) { e.preventDefault(); pick(+r.dataset.ap); } else if (!e.target.closest?.('#atpop')) hide(); });
}
// 发出去：「[图1]」换成「[图1：路径]」；记号被删掉了的附件放在最后
function withAtts(text, key = mainKey()) {
  const list = S.atts[key] ?? [];
  if (!list.length) return text;
  delete S.atts[key]; renderAtts();
  const rest = [];
  for (const a of list) {
    if (a.tag && text.includes(a.tag)) text = text.split(a.tag).join(`[${a.tag.slice(1, -1)}：${a.path}]`);
    else rest.push(a.path);
  }
  return rest.length ? `${text}${_t(`\n\n附件（请打开看）：\n`)}${rest.join('\n')}` : text;
}
document.addEventListener('paste', async e => {
  const el = e.target, inCard = el.matches?.(CARD_IN);
  if (!inCard && !el.matches?.('#prompt,#reply,#sub-say')) return;
  const files = [...(e.clipboardData?.files ?? [])];
  if (!files.length) return;
  e.preventDefault();
  // 每个任务的图各放各的目录；子任务的提问卡显示在主任务里，图归子任务
  const id = el.matches('.ainput') && asking ? asking.id : mainKey();
  for (const f of files) {
    const data = await new Promise(ok => { const r = new FileReader(); r.onload = () => ok(String(r.result).split(',')[1] ?? ''); r.readAsDataURL(f); });
    const name = f.name && f.name !== 'image.png' ? f.name : `${_t(`粘贴的图片-`)}${new Date().toTimeString().slice(0, 8).replace(/:/g, '')}.${(f.type.split('/')[1] || 'png').replace('jpeg', 'jpg')}`;
    try { const p = await invoke('save_paste', {id, name, data}); inCard ? addCardAtt(el, p, name) : addAtt(p, name); } catch (err) { toast(String(err)); }
  }
});
// 从 Finder 拖文件进来：直接用原来的路径
T.event.listen('tauri://drag-drop', ({payload}) => {
  if (!sayBox() || !(payload?.paths?.length)) return;
  // 拖到卡片的回答框上（或者正在那个框里写）：放进那一条
  const q = payload.position, at = q && document.elementFromPoint(q.x / devicePixelRatio, q.y / devicePixelRatio);
  const near = at?.closest?.('#todocard .trow, #menucard .ask')?.querySelector(CARD_IN) ?? (at?.closest?.('.composer') ? null : document.activeElement?.matches?.(CARD_IN) ? document.activeElement : null);
  if (near) return payload.paths.forEach(p => addCardAtt(near, p));
  payload.paths.forEach(p => addAtt(p));
  sayBox()?.focus();
});

// ~/ 换成真实的家目录：adefile://、file:// 地址里不能带 ~
async function realPath(p) {
  if (p.startsWith('~/') && !S.home) S.home = await invoke('home_dir').catch(() => '');
  return expandHome(p);
}
// 回复里提到的文件在 ADE 里打开：盖在右边工作区上面，.md 按排版显示，Esc 或「返回」关掉
async function openFile(path, from) {
  path = cleanPath(path);
  const base = S.detail?.conversation?.cwd || '';
  const full = await realPath(path.startsWith('/') || path.startsWith('~/') ? path : `${base}/${path.replace(/^\.\//, '')}`);
  if (/\.html?$/i.test(full)) return openHtml(full);
  if (/\.(png|jpe?g|gif|webp|svg|mp4|webm|mov)$/i.test(full)) return showPic(full);
  const conv = S.detail?.conversation?.id, spot = peekSpot(from);
  if (spot && S.peeks?.delete(spot)) return drawPeeks();   // 已经展开着：再点收起
  try {
    const f = await invoke('read_text_file', {path: full});
    const name = f.path.split('/').pop();
    // 短的在那句话下面原地展开，长的才开抽屉
    if (S.detail?.conversation?.id !== conv) return;   // 读的这会儿换了任务
    if (spot && f.text.trim() && f.text.length <= 6000 && f.text.split('\n').length <= 120) {
      let text = f.text;
      if (/\.json$/i.test(name) && !text.trim().includes('\n')) try { text = JSON.stringify(JSON.parse(text), null, 2); } catch {}
      (S.peeks ??= new Map()).set(spot, {full: f.path, name, text, conv});
      return drawPeeks();
    }
    openSide(name, f.path.replace(/^\/Users\/[^/]+/, '~'), /\.md$/i.test(name) ? md(f.text) : `<pre>${esc(f.text)}</pre>`, '', fileUrl(f.path));
  } catch (e) { toast(String(e)); }
}
// ---------- 看图：在当前页上直接放大，不开抽屉。← → 翻这段对话里的图；点空白、Esc、空格关掉；比窗口大的点一下看原尺寸 ----------
const PIC = /\.(png|jpe?g|gif|webp|svg|mp4|webm|mov)$/i;
// 链接里写的路径 → 干净的路径：去掉 file://（%E6… 还原成中文）、尖括号、末尾的 ?t=1 #L3
const cleanPath = p => {
  if (/^file:\/\//i.test(p)) { p = p.replace(/^file:\/\/(localhost)?/i, ''); try { p = decodeURI(p); } catch {} }
  return p.trim().replace(/^<(.*)>$/, '$1').replace(/[?#].*$/, '');
};
const fileSrc = abs => `adefile://localhost${encodeURI(abs).replace(/[?#]/g, encodeURIComponent)}`;
const absOf = p => { p = expandHome(cleanPath(p)); return p.startsWith('/') ? p : `${S.detail?.conversation?.cwd || ''}/${p.replace(/^\.\//, '')}`; };
let pic = null;   // {list, i}
const picGone = new Set();   // 文件已经不在了的
function showPic(full) {
  const abs = expandHome(full);
  const list = [...new Set([...document.querySelectorAll('#msgs a[data-file],#rc-feed a[data-file]')].map(a => absOf(a.dataset.file)).filter(p => PIC.test(p) && (p === abs || !picGone.has(p))))];
  if (!list.includes(abs)) list.splice(0, list.length, abs);
  pic = {list, i: list.indexOf(abs), conv: S.detail?.conversation?.id, back: document.activeElement}; document.activeElement?.blur?.(); drawPic();
}
function closePic() { const b = pic?.back; pic = null; $('#pic')?.remove(); if (b?.isConnected) b.focus?.({preventScroll: true}); }
function drawPic() {
  let v = $('#pic');
  if (!v) { document.body.insertAdjacentHTML('beforeend', '<div id="pic"></div>'); v = $('#pic'); v.addEventListener('click', picClick); v.addEventListener('wheel', picWheel, {passive: false}); }
  const p = pic.list[pic.i], src = `${fileSrc(p)}?t=${Date.now()}`, n = pic.list.length;
  v.innerHTML = `<div class="picbox">${/\.(mp4|webm|mov)$/i.test(p) ? `<video src="${esc(src)}" controls autoplay muted loop></video>` : `<img src="${esc(src)}" alt="">`}</div>
    <div class="picbar"><span>${esc(p.split('/').pop())}</span>${n > 1 ? `<button class="icon-btn" data-pic="-1" aria-label="${_t('上一张')}" ${pic.i ? '' : 'disabled'}>${icon('left')}</button><i>${pic.i + 1}/${n}</i><button class="icon-btn" data-pic="1" aria-label="${_t('下一张')}" ${pic.i < n - 1 ? '' : 'disabled'}>${icon('right')}</button>` : ''}
    <button class="icon-btn" data-pic="copy" data-tip="${_t('复制路径')}" aria-label="${_t('复制路径')}">${icon('copy')}</button><button class="icon-btn" data-pic="x" aria-label="${_t('关闭')}">${icon('x')}</button></div>`;
  const m = v.querySelector('img,video'), box = v.firstElementChild;
  m.addEventListener('error', () => { box.innerHTML = `<div class="empty">${_t('打不开：')}${esc(p)}${_t('（文件不在了，或者不在家目录 / 临时目录下）')}</div>`; });
  m.addEventListener('load', () => { if (m.naturalWidth > m.clientWidth + 2) m.classList.add('can'); });
}
function picStep(d) { const i = pic.i + d; if (i >= 0 && i < pic.list.length) { pic.i = i; drawPic(); } }
// 触控板双指捏合（或按住 ⌘ 滚）：以鼠标那点为中心缩放
function picWheel(e) {
  if (!e.ctrlKey && !e.metaKey) return;
  e.preventDefault();
  const box = $('#pic .picbox'), m = box?.querySelector('img'); if (!m) return;
  const r = m.getBoundingClientRect(), x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height;
  const fit = Math.min(1, (innerWidth - 48) / m.naturalWidth, (innerHeight - 90) / m.naturalHeight) * m.naturalWidth;
  const w = Math.min(m.naturalWidth * 6, r.width * Math.exp(-e.deltaY / 120));
  if (w <= fit) { m.style.width = ''; m.classList.remove('full'); box.classList.remove('full'); return; }
  m.classList.add('full'); box.classList.add('full'); m.style.width = w + 'px';
  const q = m.getBoundingClientRect();
  box.scrollLeft += q.left + q.width * x - e.clientX; box.scrollTop += q.top + q.height * y - e.clientY;
}
function picClick(e) {
  e.stopPropagation();
  const b = e.target.closest('[data-pic]');
  if (b?.dataset.pic === 'copy') { navigator.clipboard.writeText(pic.list[pic.i]).then(() => toast(_t('已复制')), err => toast(String(err), true)); return; }
  if (b && b.dataset.pic !== 'x') return picStep(+b.dataset.pic);
  if (!b && (e.target.closest('.picbar') || e.target.tagName === 'VIDEO')) return;
  if (!b && e.target.matches('img.can,img.full')) {   // 点哪儿放大哪儿
    const m = e.target, r = m.getBoundingClientRect(), x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height, box = m.parentElement;
    m.style.width = '';
    if (m.classList.toggle('full')) { box.classList.add('full'); box.scrollLeft = m.offsetWidth * x - box.clientWidth / 2; box.scrollTop = m.offsetHeight * y - box.clientHeight / 2; } else box.classList.remove('full');
    return;
  }
  closePic();
}
addEventListener('keydown', e => {
  if (!pic || e.metaKey || e.ctrlKey) return;
  const box = $('#pic .picbox'), full = box?.classList.contains('full');
  let act = {Escape: closePic, ' ': closePic, ArrowLeft: () => picStep(-1), ArrowRight: () => picStep(1)}[e.key];
  if (e.key !== 'Escape' && document.activeElement?.tagName === 'VIDEO') act = null;   // 视频自己的空格、快进
  if (full) act = {ArrowUp: () => box.scrollBy(0, -80), ArrowDown: () => box.scrollBy(0, 80), PageUp: () => box.scrollBy(0, -box.clientHeight * .9), PageDown: () => box.scrollBy(0, box.clientHeight * .9)}[e.key] ?? act;
  e.stopImmediatePropagation();
  if (act) { e.preventDefault(); act(); }
}, true);
// 回复里提到的图片：直接把图摆在这段话下面（最多 6 张；文件不在了的不显示）
function picsIn(html) {
  const un = p => p.replace(/&amp;/g, '&'), all = [...new Set([...html.matchAll(/data-file="([^"]+\.(?:png|jpe?g|gif|webp|svg))"/gi)].map(m => m[1]))].filter(p => !picShown.has(absOf(un(p)))), L = all.slice(0, 6);
  return L.length ? `<div class="imgs pimgs">${L.map(p => `<a class="imgcard" href="#" data-file="${p}" data-tip="${p}"><img loading="lazy" src="${esc(fileSrc(absOf(un(p))))}" alt=""></a>`).join('')}${all.length > 6 ? `<span class="sub">${_t('还有')} ${all.length - 6} ${_t('张，点开图按 → 看')}</span>` : ''}</div>` : '';
}
let picShown = new Set();   // 这段对话里单独摆出来过的图（你贴的、它看过的）
// 图比留的高度矮（横条截图）：把多出来的空白收掉
document.addEventListener('load', e => {
  const m = e.target;
  if (stick && m.closest?.('.rc-pics') && !climbing()) { const b = $('#body'); b.scrollTop = b.scrollHeight; return; }   // 接待：图出来了把最新的顶下去，跟着走
  if (m.tagName !== 'IMG' || !m.closest?.('#msgs .imgcard') || !m.naturalWidth) return;
  const h = Math.ceil(Math.min(m.naturalHeight, m.clientWidth * m.naturalHeight / m.naturalWidth));
  if (h > 8 && h < m.clientHeight - 4) m.style.height = h + 'px';
}, true);
document.addEventListener('error', e => { if (!e.target.matches?.('.pimgs img')) return; const c = e.target.closest('.imgcard'); picGone.add(absOf(c.dataset.file)); c.remove(); }, true);
// 原地展开的小文件：记的是「哪条消息的第几个链接」，消息重画后按这个放回去
const peekLinks = b => [...b.querySelectorAll('a[data-file]:not(.imgcard)')].filter(a => !a.closest('.fpeek'));
function peekSpot(a) {
  const b = a?.closest?.('.fpeek') ? null : a?.closest?.('#msgs .bubble'), at = b?.closest('.msg')?.querySelector('.who time')?.dataset.at;
  return at ? `${at}:${peekLinks(b).indexOf(a)}` : null;
}
function drawPeeks() {
  document.querySelectorAll('#msgs .fpeek').forEach(x => x.remove());
  const id = S.detail?.conversation?.id;
  for (const [key, k] of S.peeks ?? []) {
    const [at, n] = key.split(':'), b = k.conv === id && document.querySelector(`#msgs .msg > .who time[data-at="${at}"]`)?.closest('.msg').querySelector('.bubble');
    const a = b && peekLinks(b)[n];
    if (!a) { S.peeks.delete(key); continue; }
    const spot = a.closest('table,pre,blockquote') ?? a.closest('li,p,h1,h2,h3,h4') ?? a.closest('.bubble > *') ?? a;
    const box = document.createElement('div'), btn = (d, ic, t) => `<button class="icon-btn" ${d} aria-label="${t}" data-tip="${t}">${icon(ic)}</button>`; box.className = 'fpeek';
    box.innerHTML = `<div class="fph">${icon('file')}<b>${esc(k.name)}</b><span class="skh-sp"></span>${btn('data-peek-copy', 'copy', _t('复制内容'))}${btn('data-peek-big', 'focus', _t('在右边打开'))}${btn('data-peek-x', 'x', _t('收起'))}</div><div class="fpb">${/\.md$/i.test(k.name) ? md(k.text) : `<pre>${esc(k.text)}</pre>`}</div>`;
    const shut = () => { S.peeks.delete(key); drawPeeks(); };
    box.querySelector('[data-peek-x]').onclick = shut;
    box.querySelector('[data-peek-big]').onclick = e => { e.stopPropagation(); shut(); openFile(k.full); };
    box.querySelector('[data-peek-copy]').onclick = () => navigator.clipboard.writeText(k.text).then(() => toast(_t('已复制')), err => toast(String(err), true));
    spot.tagName === 'LI' ? spot.append(box) : spot.after(box);
  }
}
// HTML 汇报：宽抽屉里原样打开（脚本、图表都能跑）；还没生成就等着，生成了自动打开，改了自动刷新
let htmlWatch = null;
async function openHtml(path) {
  const full = await realPath(path);
  const name = full.split('/').pop(), sub = full.replace(/^\/Users\/[^/]+/, '~');
  openSide(name, sub, '', `<button class="ghost sm" data-html-reload>${_t(`刷新`)}</button><button class="ghost sm" data-open-report="${esc(full)}${_t(`">在浏览器打开`)}</button>`, fileUrl(full));
  const v = $('#fileview'); v.classList.add('wide', 'htmlview');
  const body = v.querySelector('.fvbody');
  let shown = null;
  const show = mt => {
    const src = `adefile://localhost${encodeURI(full)}?t=${mt}`;
    body.innerHTML = `<iframe class="htmlframe" sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals" src="${esc(src)}"></iframe>`;
    shown = mt;
  };
  const tick = async () => {
    if (!v.classList.contains('htmlview') || v.hidden) { clearInterval(htmlWatch); htmlWatch = null; return; }
    const mt = await invoke('file_mtime', {path: full}).catch(() => null);
    if (mt == null) { if (shown == null) body.innerHTML = `<div class="htmlwait">${icon('file')}<b>${_t(`还没生成`)}</b><span>${_t(`它写好了这里会自动打开，不用关掉`)}</span></div>`; return; }
    if (mt !== shown) show(mt);
  };
  clearInterval(htmlWatch); htmlWatch = setInterval(tick, 2000); await tick();
  v.querySelector('[data-html-reload]')?.addEventListener('click', () => { shown = null; tick(); });
}
// 右边滑出来的抽屉：看文件、看子任务交回的全文；Esc 或 ✕ 关掉，不离开当前任务
// 本机文件的链接（file://…），粘到浏览器地址栏就能打开
const fileUrl = p => 'file://' + p.replace(/[ #?%]/g, encodeURIComponent);
function openSide(title, sub, html, extra = '', link = '') {
  let v = $('#fileview');
  if (!v) { $('#work').insertAdjacentHTML('beforeend', '<div id="fileview"></div>'); v = $('#fileview'); }
  v.classList.remove('mate', 'skill', 'wide', 'htmlview', 'diffview'); S.mate = null;
  $('#scrim') || $('#work').insertAdjacentHTML('beforeend', '<div id="scrim"></div>'); $('#scrim').hidden = false;
  v.innerHTML = `<div class="fvbar"><b>${esc(title)}</b><span class="sub">${esc(sub)}</span>${link ? `<button class="ghost sm fvcopy" data-copy="${esc(link)}" data-tip="${esc(link)}">${icon('copy')}${_t('复制链接')}</button>` : ''}<span style="flex:1"></span>${extra}<button class="icon-btn" data-file-close data-tip="${_t(`关闭`)}" data-tip-sub="Esc">${icon('x')}</button></div>
    <div class="fvbody"><div class="bubble">${html}</div></div>`;
  v.hidden = false; v.querySelector('.fvbody').scrollTop = 0;
  placeSide();
}
// 从左边抽屉（技能、角色…）里点开的：紧挨着抽屉右边出，像连着拉开的第二层；右边放不下就贴着窗口右边
function placeSide() {
  const v = $('#fileview'), pop = $('#pop.drawer'); if (!v) return;
  if (!pop || pop.hidden || v.hidden) { v.classList.remove('cascade'); v.style.left = v.style.width = ''; return; }
  const r = pop.getBoundingClientRect(), room = innerWidth - r.right, w = Math.min(780, Math.max(room, 460));
  v.classList.add('cascade');
  v.style.left = Math.min(r.right, innerWidth - w) + 'px'; v.style.width = w + 'px';
}
addEventListener('resize', () => placeSide());
// 子任务交回 / 提问的全文（存下来的原话，有换行和格式）
function openReport(short) {
  const k = (S.overview?.conversations ?? []).find(c => c.id.startsWith(short));
  if (!k) return toast(_t('找不到这个子任务了'));
  openMate(k.id);
}
function closeFile() {
  const v = $('#fileview');
  if (v?.classList.contains('skill') && S.skillOpen) { S.skillOpen = null; if (S.pop?.kind === 'skills') renderPop(); }
  if (v) { v.hidden = true; v.classList.remove('mate', 'skill'); }
  if ($('#scrim')) $('#scrim').hidden = true; if (S.mate) { S.mate = null; renderItems(); } }

// 时长：12 秒、3 分 5 秒、1 小时 12 分
// 眼下在做的那一步：同时发了几步时，先发的可能还在跑，不能只看最后一步
const nowStep = L => L?.steps?.findLast(s => !s.done) ?? L?.steps?.at(-1);
// 它说的几段话，做过的步骤夹在中间原来的位置
// 转翻译时真正发出去的那句：平时收着，名字旁边写「已翻译」，点了在原话下面展开
const sentText = g => g.role === 'user' ? g.parts.filter(p => p.raw).map(p => ownWords(p.raw).trim()).filter(Boolean).join('\n') : '';
S.trOpen = new Set();
function sentEn(g) {
  const t = sentText(g);
  return t ? `<div class="sent-en"${S.trOpen.has(String(g.at)) ? '' : ' hidden'} data-tip="${_t('发给 agent 的是这句')}">${esc(t)}</div>` : '';
}
const trMark = g => g.parts.some(p => p.trwait) ? `<i class="spin trspin" data-tip="${_t('正在翻译')}"></i>`
  : sentText(g) ? `<button class="trtag" data-tr-open="${g.at}" aria-expanded="${S.trOpen.has(String(g.at))}" data-tip="${_t('点开看发给 agent 的译文')}">${icon('languages')}${_t('已翻译')}</button>` : '';
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-tr-open]'); if (!b) return;
  const k = b.dataset.trOpen, on = !S.trOpen.has(k); on ? S.trOpen.add(k) : S.trOpen.delete(k);
  b.setAttribute('aria-expanded', on); const t = b.closest('.msg')?.querySelector('.sent-en'); if (t) t.hidden = !on;
});
// 翻过的回复：一段原文、下面跟着这段的译文。段数对不上就整篇原文在上、译文在下
function twoLang(raw, text) {
  const cut = t => {
    const out = []; let fence = false, buf = [];
    const end = () => { const b = buf.join('\n'); if (b.trim()) { const list = x => /^\s*([-*•]|\d+[.)])\s/.test(x); if (out.length && list(b) && list(out.at(-1))) out[out.length - 1] += '\n\n' + b; else out.push(b); } buf = []; };
    for (const l of t.split('\n')) { if (/^\s*```/.test(l)) fence = !fence; if (!l.trim() && !fence) end(); else buf.push(l); }
    end(); return out;
  };
  const a = cut(raw), b = cut(text), pair = (x, y) => x === y ? md(y) : `<div class="tr-src">${md(x)}</div>${md(y)}`;
  return a.length === b.length ? a.map((x, i) => pair(x, b[i])).join('') : pair(raw.replace(/^```ade\s*\n[\s\S]*?(^```\s*$|$(?![\s\S]))/gm, ''), text);
}
// id：主对话才给，里面的组件才能操作（看子任务、看别的对话时按原文显示）
function saidHtml(parts, id) {
  let out = '', buf = [];
  const flush = () => { if (buf.length) { const h = md(buf.join('\n\n')); out += h + picsIn(h); } buf = []; };
  for (const p of parts) {
    if (p.ade && id) { flush(); ADE.begin(id, p); const h = p.raw ? twoLang(p.raw, p.text) : md(p.text); ADE.end(); out += h + picsIn(h); }
    else if (p.raw) { flush(); out += twoLang(p.raw, p.text) + picsIn(md(p.text)); } else buf.push(p.text); const ed = editsHtml(p.ran); if (ed) { flush(); out += ed; }
  }
  flush();
  // 命令收在整段回复最后一行，不夹在每句话中间；改了文件的留在原位置，点了看改动
  return out + ranHtml(parts.flatMap(p => p.ran ?? []));
}
// 改了哪些文件：一个文件一枚，连着改几次的算一枚；点了右边出改动
function editsHtml(ran) {
  const by = new Map();
  for (const s of ran ?? []) for (const f of s.files ?? []) {
    const x = by.get(f.path) ?? by.set(f.path, {add: 0, del: 0, ids: []}).get(f.path);
    x.add += f.add; x.del += f.del; if (!x.ids.includes(s.id)) x.ids.push(s.id);
  }
  if (!by.size) return '';
  const all = [...by], chip = ([p, x]) => `<button class="edchip" data-edit="${esc(p)}" data-steps="${esc(x.ids.join(','))}" data-tip="${esc(p)}">${icon('file')}<b>${esc(p.split('/').pop())}</b>${x.add ? `<i class="ea">+${x.add}</i>` : ''}${x.del ? `<i class="ed">−${x.del}</i>` : ''}</button>`;
  return `<div class="edrow">${all.slice(0, 12).map(chip).join('')}${all.length > 12 ? `<span class="sub">${_t('还有')} ${all.length - 12} ${_t('个文件，在下面的步骤里')}</span>` : ''}</div>`;
}
async function openEdit(path, steps) {
  const name = path.split('/').pop(), id = S.detail?.conversation?.id;
  openSide(name, path, `<div class="sub">${_t('在读改动…')}</div>`);
  const v = $('#fileview'); v.classList.add('wide', 'diffview');
  const seq = openEdit.seq = (openEdit.seq ?? 0) + 1;
  const r = await invoke('step_diff', {id, steps, path}).catch(e => ({err: String(e)}));
  if (seq !== openEdit.seq || v.hidden || !v.classList.contains('diffview')) return;
  const fs = (r.files ?? []).filter(f => f.path === path);
  v.querySelector('.fvbody').innerHTML = fs.some(f => f.hunks.length) ? fs.filter(f => f.hunks.length).map(diffHtml).join('') + (r.cut ? `<div class="sub">${_t('改动太长，后面的没显示')}</div>` : '')
    : `<div class="empty">${r.err ? esc(r.err) : fs.some(f => f.kind === 'deleted') ? _t('这个文件被删掉了') : PIC.test(path) ? `<img src="${esc(fileSrc(path))}" alt="">` : _t('记录和 git 里都没找到具体改了哪几行')}</div>${r.err ? '' : `<div class="empty"><button class="icon-btn" data-edit-open="${esc(path)}" aria-label="${_t('看现在的文件')}" data-tip="${_t('看现在的文件')}">${icon('file')}</button></div>`}`;
  const o = v.querySelector('[data-edit-open]'); if (o) o.onclick = () => { v.classList.remove('diffview'); openFile(path); };
}
function diffHtml(f) {
  return `<div class="dfile">${f.from ? `<div class="sub">${_t('改动来自')} ${esc(_tb(f.from))}</div>` : ''}${f.kind ? `<div class="sub">${f.kind === 'new' ? _t('新建的文件') : _t('这个文件被删掉了')}</div>` : ''}${f.hunks.map(h => {
    let a = h.old, b = h.new;
    return `<div class="dhunk">${h.lines.map(l => {
      const c = l[0] === '+' ? 'a' : l[0] === '-' ? 'd' : '', n = c === 'd' ? a : b;
      if (a != null && c !== 'a') a++; if (b != null && c !== 'd') b++;
      return `<div class="dl ${c}"><i>${n ?? ''}</i><u>${c === 'a' ? '+' : c === 'd' ? '−' : ''}</u><code>${esc(l.slice(1)) || ' '}</code></div>`;
    }).join('')}</div>`;
  }).join('')}</div>`;
}
// 命令、输出旁边的复制：页面上是截过的，按编号去记录里取全文；取不到就复制看得见的这段，并说清楚
const stepCopy = (st, out) => `<button class="cpy" data-step-copy="${esc(st.id ?? '')}"${out ? ' data-out' : ''} aria-label="${_t('复制')}" data-tip="${out ? _t('复制全部输出') : _t('复制命令')}">${icon('copy')}</button>`;
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-step-copy]'); if (!b) return;
  e.preventDefault(); e.stopPropagation();
  const pre = b.parentElement.querySelector('pre'), shown = pre?.textContent ?? b.closest('.dstep').querySelector('span').textContent.replace(/^(运行|Run) /, ''), step = b.dataset.stepCopy, out = 'out' in b.dataset;
  const full = step ? await invoke('step_text', {id: S.detail?.conversation?.id, step, out, shown}).catch(() => null) : null;
  await copy(full ?? shown);
  if (full == null && shown.trimEnd().endsWith('…')) toast(_t('只复制到看得见的这段，全文在记录里没找到'));
  b.classList.add('done'); setTimeout(() => b.classList.remove('done'), 1200);
});
// 一步：做了什么、用了多久、原命令
function stepHtml(st, cur, end) {
  const ask = st.denied && S.denyAsk?.id === st.id ? S.denyAsk : null;
  return `<div class="dstep${cur ? ' now' : ' past'}${st.failed ? ' bad' : ''}${end - st.at > 120000 ? ' slow' : ''}"><i></i><span>${esc(_tb(st.text))}</span><em${cur ? ` data-tick="${st.at}"` : ''}>${end ? dur(Math.max(0, end - st.at)) : ''}</em>${!st.cmd && /^(运行|Run) /.test(st.text) ? stepCopy(st) : ''}${st.denied && !ask ? `<button class="runbang" data-deny="${esc(st.id)}" data-tip="${_t('自己跑这条命令')}" data-tip-sub="${_t('先看全文，再确定')}">!</button>` : ''}</div>${ask ? `<pre class="dcmd all">${esc(ask.cmd)}</pre><div class="denyask"><span>${_t('用 ! 在这个任务的终端里跑，输出它也看得到')}</span><button class="icon-btn" data-deny-no aria-label="${_t('取消')}" data-tip="${_t('取消')}">${icon('x')}</button><button class="icon-btn go" data-deny-go aria-label="${_t('执行')}" data-tip="${_t('执行')}">${icon('play')}</button></div>` : st.cmd ? `<div class="stepbox"><pre class="dcmd${S.cmdOpen?.has(cmdKey(st)) ? ' all' : ''}" data-cmd-open="${esc(cmdKey(st))}">${esc(st.cmd)}</pre>${stepCopy(st)}</div>` : ''}${editsHtml([st])}${st.out ? `<div class="stepbox"><pre class="dout${st.failed ? ' bad' : ''}">${esc(_tb(st.out))}</pre>${stepCopy(st, true)}</div>` : ''}`;
}
const cmdKey = st => st.at + st.text;
// 没成的几步，为什么：被拦下的先说；「Exit code 1」这种只有编号的往下找一行
function failWhy(bad) {
  const whys = bad.map(s => (s.out ?? '').split('\n').map(l => l.trim()).find(l => l && !/^Exit code \d+$/.test(l)) ?? '').filter(Boolean);
  return _tb(whys.find(w => /拦下|没有执行/.test(w)) ?? whys[0] ?? '');
}
// 对话里：做过的步骤收成一行，写一句总结（ADE 用便宜模型写的），点开看每一步和原命令；总结还没写好先列每步的说明
function ranHtml(ran) {
  if (!ran?.length) return '';
  const key = String(ran[0].at) + ran[0].text, open = S.ranOpen?.has(key), bad = ran.filter(s => s.failed);
  (S.ranSets ??= new Map()).set(key, ran);
  const sum = ran.map(s => s.sum).filter(Boolean).join('；') || [...new Set(ran.map(s => _tb(s.text).replace(/^(运行|Run) /, '')).map(t => t.length > 48 ? t.slice(0, 46).trim() + '…' : t))].slice(0, 6).join('、');
  return `<div class="ran${open ? ' open' : ''}"><button class="ranhead" data-ran-open="${esc(key)}">${icon('terminal')}<span>${esc(sum)}</span><b>${ran.length} ${_t('步')}</b>${bad.length ? `<em class="ranbad"${failWhy(bad) ? ` data-tip="${esc(failWhy(bad))}"` : ''}>${bad.length} ${_t('步没成')}${!open && failWhy(bad) ? '：' + esc(failWhy(bad)) : ''}</em>` : ''}${icon(open ? 'up' : 'down')}</button>${open ? `<div class="ranlist">${ran.map(s => stepHtml(s, false, s.done)).join('')}<button class="icon-btn ranfold" data-ran-open="${esc(key)}" aria-label="${_t('收起')}" data-tip="${_t('收起')}">${icon('up')}</button></div>` : ''}</div>`;
}
document.addEventListener('click', e => {
  const r = e.target.closest?.('[data-ran-open]'), k = e.target.closest?.('[data-cmd-open]');
  if (!r && !k || (k && String(getSelection()).trim())) return;   // 正在选命令里的字：不收
  const set = r ? (S.ranOpen ??= new Set()) : (S.cmdOpen ??= new Set()), key = r ? r.dataset.ranOpen : k.dataset.cmdOpen;
  const open = !set.has(key);
  open ? set.add(key) : set.delete(key);
  if (k) return k.classList.toggle('all', open);
  const ran = S.ranSets?.get(key);
  if (!ran) return;
  const box = r.closest('.ran'), low = r.matches('.ranfold') && r.getBoundingClientRect().bottom, b = box.closest('#body'), hold = document.createComment('');
  box.before(hold); box.outerHTML = ranHtml(ran);
  // 从底下收起：标题停在你刚点的地方，后面的内容不跳
  if (low !== false && b) b.scrollTop += hold.nextElementSibling.getBoundingClientRect().bottom - low;
  hold.remove();
});
// 被自动权限检查拦下的命令：点「!」先把全文摆出来，再点「执行」才跑（这种多半是动线上、动权限的，免得误点）
S.denyAsk = null;   // {id, cmd, line}
function drawDeny() {
  document.querySelectorAll('.ran.open').forEach(el => { const ran = S.ranSets?.get(el.querySelector('[data-ran-open]')?.dataset.ranOpen); if (ran?.some(s => s.denied)) el.outerHTML = ranHtml(ran); });
  const c = S.detail?.conversation; if (c && $('#feedbox')) setHtml($('#feedbox'), feedHtml(c));
}
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-deny],[data-deny-no],[data-deny-go]'); if (!b) return;
  e.preventDefault(); e.stopPropagation();
  const id = S.detail?.conversation?.id; if (!id) return;
  if (b.dataset.deny) {
    try { S.denyAsk = {id: b.dataset.deny, ...await invoke('denied_cmd', {id, step: b.dataset.deny})}; } catch (err) { return toast(String(err), true); }
    return drawDeny();
  }
  const ask = S.denyAsk; S.denyAsk = null;
  if ('denyGo' in b.dataset && ask) { sendReply(id, '!' + ask.line); toast(_t('在它的终端里跑了：') + ask.cmd.slice(0, 60)); }
  drawDeny();
}, true);
function dur(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} ${_t(`秒`)}` : s < 3600 ? `${Math.floor(s / 60)} ${_t(`分`)} ${s % 60} ${_t(`秒`)}` : `${Math.floor(s / 3600)} ${_t(`小时`)} ${Math.floor(s % 3600 / 60)} ${_t(`分`)}`;
}
// 进展里的时长每秒走一下
setInterval(() => { if (!document.hidden) document.querySelectorAll('[data-tick]').forEach(e => { e.textContent = dur(Date.now() - +e.dataset.tick); }); }, 1000);

// 输入框右下角只有一个按钮，写明它是干啥的：
// 闲着 → ↑（发送）；它在干活、框里空着 → ■ 打断；它在干活、框里写了字 → ↑ 排队发送（它手上这步做完就收到）
function syncSendBtn() {
  const b = $('#sendbtn'), ta = $('#reply'); if (!b || !ta) return;
  const c = S.detail?.conversation, busy = c?.terminal && working(c), text = !!ta.value.trim();
  const mode = busy ? (text ? 'queue' : 'stop') : 'send';
  const sb = $('#stopbtn'); if (sb) sb.hidden = true;
  syncStash();
  if (b.dataset.mode === mode) return;
  b.dataset.mode = mode;
  b.classList.toggle('stop', mode === 'stop'); b.classList.toggle('wide', mode !== 'send');
  b.innerHTML = mode === 'stop' ? `${icon('stop')}<span>${_t('打断')}</span>` : mode === 'queue' ? `${icon('up')}<span>${_t('排队发送')}</span>` : icon('up');
  b.dataset.tip = mode === 'stop' ? _t('打断它手上这一步，对话还在') : mode === 'queue' ? _t('它在干活：这句先排着，手上这步做完就收到') : _t('发送');
  b.dataset.tipSub = mode === 'stop' ? '' : _t('回车');
}
function autoGrow(ta) { ta.style.height = 'auto'; ta.style.height = Math.min(ta.scrollHeight, 220) + 'px'; }
document.addEventListener('input', e => { if (e.target.id === 'reply' || e.target.id === 'prompt') { autoGrow(e.target); slashUpdate(e.target); } if (e.target.id === 'reply') { syncSendBtn(); syncQuick(); const id = S.detail?.conversation?.id; if (id) saveDraft(id, e.target.value); }
  // 新任务写了一半切走再回来还在（每个项目一份）
  if (e.target.id === 'prompt') saveDraft('new:' + (S.project ?? ''), e.target.value); });
document.addEventListener('focusout', e => { if (e.target.id === 'reply' || e.target.id === 'prompt') setTimeout(() => { if (!document.activeElement?.matches?.('#reply,#prompt')) slashClose(); }, 150); });


// 在原地把「＋ 标签」换成输入框，回车保存，Esc 取消
function editTags(btn, id) {
  const c = convOf(id);
  const input = Object.assign(document.createElement('input'), {className: 'taginput', value: c.tags.join(' '), placeholder: _t('多个标签用空格隔开，比如：排查 杂事')});
  btn.replaceWith(input); input.focus(); input.select();
  let done = false;
  const save = async ok => {
    if (done) return; done = true;
    input.replaceWith(btn);
    const tags = [...new Set(input.value.split(/[\s,，]+/).filter(Boolean))];
    if (!ok || tags.join(' ') === c.tags.join(' ')) return;
    try { await change(edit(id, x => { x.tags = tags; }), () => invoke('set_tags', {id, tags})); } catch (e) { toast(String(e)); }
  };
  input.addEventListener('keydown', e => { e.stopPropagation(); if (composing(e)) return; if (e.key === 'Enter') save(true); if (e.key === 'Escape') { e.preventDefault(); save(false); } });
  input.addEventListener('blur', () => save(true));
}

// 代码块右上角的复制：复制里面的代码（去掉 ``` 后面写的语言名那行）
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-code-copy]'); if (!b) return;
  e.stopPropagation();
  copy(b.parentElement.querySelector('code')?.textContent ?? '');
  b.classList.add('done'); setTimeout(() => b.classList.remove('done'), 1200);
});
// 每条消息名字旁边的复制：复制原文（回复是 markdown 原文）
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-msg-copy]'); if (!b) return;
  e.stopPropagation();
  copy(b.dataset.msgCopy);
  b.classList.add('done'); setTimeout(() => b.classList.remove('done'), 1200);
});
async function copy(text) {
  try { await navigator.clipboard.writeText(text); }
  catch {
    const ta = Object.assign(document.createElement('textarea'), {value: text});
    document.body.append(ta); ta.select(); document.execCommand('copy'); ta.remove();
  }
  toast(_t('已复制'));
}

// 同一时间只留一条提示，新的顶掉旧的
// 提示条：底部居中一张小卡片，前面一个图标（成功 / 出错 / 一般），淡入上浮，到点淡出
// 出错的标红：调用方明说是错（toast(文字, true)）、传进来的是 Error，或者文字像报错
const TOAST_BAD = /失败|出错|不行|错误|连不上|没找到|读不到|打不开|无法|超时|Error|error|failed|denied|unknown|invalid|timeout|not found/i;
function toastEl(text, cls, err) {
  document.querySelectorAll('.toast').forEach(t => t.remove());
  const bad = err === true || text instanceof Error || TOAST_BAD.test(String(text)), t = Object.assign(document.createElement('div'), {className: `toast ${cls ?? ''} ${bad ? 'bad' : ''}`});
  t.innerHTML = `<span class="ti">${icon(bad ? 'alert' : 'check')}</span>`;
  t.append(Object.assign(document.createElement('span'), {className: 'tt', textContent: String(text)}));
  document.body.append(t);
  // 摆在右边对话区的正中，不压到左边的列表
  const w = $('#work')?.getBoundingClientRect(); if (w?.width) t.style.left = (w.left + w.width / 2) + 'px';
  requestAnimationFrame(() => t.classList.add('in'));
  return t;
}
const toastOut = (t, ms) => setTimeout(() => { t.classList.remove('in'); setTimeout(() => t.remove(), 200); }, ms);
function toastAct(text, label, fn, kind = '') {
  const t = toastEl(text, 'act ' + kind);
  if (kind === 'attn') t.querySelector('.ti').innerHTML = icon('alert');
  t.append(Object.assign(document.createElement('button'), {className: 'link', textContent: label, onclick: () => { t.remove(); fn(); }}));
  toastOut(t, 6000);
}
function toast(text, err) { const t = toastEl(text, '', err); toastOut(t, t.classList.contains('bad') ? 4500 : 2600); }

function modal(html) { const m = $('#modal'); m.innerHTML = `<div class="dialog">${html}</div>`; m.hidden = false; }
function closeModal() { $('#modal').hidden = true; $('#modal').innerHTML = ''; }

function addProjectDialog() {
  if ($('#body #pname')) { $('#pname').focus(); return; }   // 欢迎页上就有这张表
  modal(`<h3>${_t(`新建项目`)}</h3>${projectForm(true)}`);
  mountProjectForm();
}

function projectMenu(path, x, y) {
  document.querySelector('.menu')?.remove();
  const m = Object.assign(document.createElement('div'), {className: 'menu'});
  m.innerHTML = `<button data-pin-project="${esc(path)}">${pinnedProject(path) ? _t('取消置顶') : _t('置顶')}</button><button data-dirs="${esc(path)}${_t(`">关联目录…`)}</button><button data-rename="${esc(path)}${_t(`">重命名`)}</button><button data-div-add="${esc(path)}${_t(`">在下面加分割线`)}</button><button class="danger" data-remove="${esc(path)}${_t(`">从 ADE 移出`)}</button>`;
  m.style.left = x + 'px'; m.style.top = y + 'px';
  document.body.append(m);
}

// 分割线：加在某个项目下面；双击或右键改字（可以不写字）、删掉
function addDivider(after) {
  const items = railItems(), i = items.findIndex(x => x.p === after), id = 'd' + Date.now().toString(36);
  items.splice(i + 1, 0, {d: id, label: ''});
  saveRail(items); setTimeout(() => editDivider(id), 50);
}
function editDivider(id) {
  document.querySelector('.menu')?.remove();
  const el = $(`[data-rail-key="d:${id}"]`), cur = S.rail.find(x => x.d === id)?.label ?? '';
  if (!el) return;
  el.innerHTML = `<input class="rdiv-input" value="${esc(cur)}${_t(`" placeholder="分割线上的字（可以不写）" maxlength="20">`)}`;
  const inp = el.querySelector('input'); inp.focus(); inp.select();
  const done = keep => { if (inp._done) return; inp._done = true; inp.remove(); saveRail(railItems().map(x => x.d === id && keep ? {...x, label: inp.value.trim()} : x)); };
  inp.addEventListener('keydown', e => { if (e.key === 'Enter' && !composing(e)) done(true); if (e.key === 'Escape') { e.preventDefault(); done(false); } });
  inp.addEventListener('blur', () => done(true));
}
function dividerMenu(id, x, y) {
  document.querySelector('.menu')?.remove();
  const m = Object.assign(document.createElement('div'), {className: 'menu'});
  m.innerHTML = `<button data-div-edit="${esc(id)}${_t(`">改分割线上的字`)}</button><button class="danger" data-div-del="${esc(id)}${_t(`">删掉分割线`)}</button>`;
  m.style.left = x + 'px'; m.style.top = y + 'px';
  document.body.append(m);
}
document.addEventListener('contextmenu', e => {
  const d = e.target.closest('[data-div-menu]');
  if (d) { e.preventDefault(); dividerMenu(d.dataset.divMenu, e.clientX, e.clientY); }
});
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-div-add],[data-div-edit],[data-div-del]'); if (!b) return;
  const d = b.dataset; document.querySelector('.menu')?.remove();
  if (d.divAdd) addDivider(d.divAdd);
  else if (d.divEdit) editDivider(d.divEdit);
  else saveRail(railItems().filter(x => x.d !== d.divDel));
});
document.addEventListener('dblclick', e => { const d = e.target.closest('[data-div-menu]'); if (d) editDivider(d.dataset.divMenu); });

// 拖动排序：按住项目或分割线上下拖，松手就排好（不用浏览器自带的拖放，Tauri 接管了文件拖放）
let railDrag = null, railDragged = 0;
document.addEventListener('pointerdown', e => {
  const row = e.target.closest('#rail [data-rail-key]');
  if (!row || e.button !== 0 || e.target.closest('.more,input') || document.body.classList.contains('rail-collapsed')) return;
  railDrag = {key: row.dataset.railKey, y: e.clientY, on: false, row};
});
document.addEventListener('pointermove', e => {
  if (!railDrag) return;
  if (!railDrag.on && Math.abs(e.clientY - railDrag.y) < 5) return;
  railDrag.on = true; railDrag.row.classList.add('dragging'); document.body.classList.add('rail-dragging');
  const rows = [...document.querySelectorAll('#rail [data-rail-key]')];
  rows.forEach(r => r.classList.remove('drop-before', 'drop-after'));
  const over = rows.find(r => { const b = r.getBoundingClientRect(); return e.clientY >= b.top && e.clientY < b.bottom; });
  if (over && over !== railDrag.row) {
    const b = over.getBoundingClientRect(), before = e.clientY < b.top + b.height / 2;
    over.classList.add(before ? 'drop-before' : 'drop-after');
    railDrag.target = {key: over.dataset.railKey, before};
  } else railDrag.target = null;
});
document.addEventListener('pointerup', () => {
  const d = railDrag; railDrag = null;
  document.body.classList.remove('rail-dragging');
  if (!d?.on) return;
  railDragged = Date.now();
  if (!d.target) return renderRail();
  const items = railItems(), key = x => x.p ? 'p:' + x.p : 'd:' + x.d;
  const from = items.findIndex(x => key(x) === d.key), moved = items.splice(from, 1)[0];
  const to = items.findIndex(x => key(x) === d.target.key);
  items.splice(d.target.before ? to : to + 1, 0, moved);
  saveRail(items);
});
// 拖完松手不算点击
document.addEventListener('click', e => { if (Date.now() - railDragged < 300 && e.target.closest('#rail')) { e.stopPropagation(); e.preventDefault(); } }, true);

// 把任务拖到左边的项目上：松手就移过去（和右键「移到其他项目」一样）。按住下面的子任务拖，移的也是整个主任务
let taskDrag = null, taskDragged = 0;
function endTaskDrag() {
  taskDrag?.ghost?.remove(); taskDrag = null;
  document.body.classList.remove('task-dragging');
  document.querySelectorAll('.drop-into,.drop-no,.tgroup.dragging').forEach(r => r.classList.remove('drop-into', 'drop-no', 'dragging'));
}
document.addEventListener('pointerdown', e => {
  const row = e.target.closest('#list [data-open]'); if (!row || e.button !== 0) return;
  let c = convOf(row.dataset.open);
  while (c?.parent && convOf(c.parent)) c = convOf(c.parent);
  if (c) taskDrag = {id: c.id, x: e.clientX, y: e.clientY};
});
document.addEventListener('pointermove', e => {
  const d = taskDrag; if (!d) return;
  if (!e.buttons) return endTaskDrag();   // 在窗口外面松的手
  const c = convOf(d.id); if (!c) return endTaskDrag();
  if (!d.ghost) {
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 6) return;
    d.ghost = Object.assign(document.createElement('div'), {className: 'taskghost', textContent: niceTitle(c.title)});
    document.body.append(d.ghost); document.body.classList.add('task-dragging'); hideTip();
  }
  d.ghost.style.transform = `translate(${e.clientX + 12}px,${e.clientY + 10}px)`;
  // 列表隔几秒会重画，样子每次都重新标
  document.querySelector(`#list [data-open="${d.id}"]`)?.closest('.tgroup')?.classList.add('dragging');
  const ok = new Set(moveTo(c).map(p => p.id)), rows = [...document.querySelectorAll('#rail [data-project]')];
  const over = document.elementFromPoint(e.clientX, e.clientY)?.closest?.('#rail [data-project]');
  rows.forEach(r => { r.classList.toggle('drop-no', !ok.has(r.dataset.project)); r.classList.toggle('drop-into', r === over && ok.has(r.dataset.project)); });
  d.to = over?.dataset.project ?? null;
  // 项目多、要滚动时：拖到最上 / 最下边自动滚
  let box = rows[0]?.parentElement; while (box && box.scrollHeight <= box.clientHeight + 1 && box.id !== 'rail') box = box.parentElement;
  const b = box?.getBoundingClientRect();
  if (b && e.clientX < b.right) box.scrollTop += e.clientY < b.top + 28 ? -10 : e.clientY > b.bottom - 28 ? 10 : 0;
});
document.addEventListener('pointerup', () => {
  const d = taskDrag, c = d && convOf(d.id); endTaskDrag();
  if (!d?.ghost) return;
  taskDragged = Date.now();
  if (!c || !d.to || d.to === c.project) return;
  if (!moveTo(c).some(p => p.id === d.to)) return toast(_t('两个项目不在同一台电脑上，移不过去'), true);
  taskAct('move', d.id, d.to);
});
document.addEventListener('pointercancel', endTaskDrag);
window.addEventListener('blur', endTaskDrag);
document.addEventListener('keydown', e => { if (e.key === 'Escape' && taskDrag?.ghost) { e.preventDefault(); e.stopImmediatePropagation(); endTaskDrag(); taskDragged = Date.now(); } }, true);
document.addEventListener('click', e => { if (Date.now() - taskDragged < 300) { e.stopImmediatePropagation(); e.preventDefault(); } }, true);

let editDirs = null;   // {project, dirs}
function dirsDialog(path) {
  document.querySelector('.menu')?.remove();
  const p = projectOf(path);
  editDirs = {project: path, dirs: [...(p.dirs || [])]};
  renderDirsDialog();
}
function renderDirsDialog() {
  const p = projectOf(editDirs.project);
  modal(`<h3>「${esc(p.name)}${_t(`」的关联目录`)}</h3><div class="meta" style="margin:6px 0 12px">${_t(`项目目录是`)} ${esc(p.path_display)}${_t(`。加在这里的目录，以后新开的任务都能改。`)}</div>
    <div id="edirs">${dirList(editDirs.dirs, 'ed')}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary" data-ed-save>${_t(`保存`)}</button></div>`);
}

function renameDialog(path) {
  const p = projectOf(path);
  modal(`<h3>${_t(`重命名项目`)}</h3><input id="rename" class="taginput" style="width:100%;margin-top:12px;font-size:14px;padding:6px 10px" value="${esc(p.name)}">
    <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary" data-rename-ok="${esc(path)}${_t(`">保存`)}</button></div>`);
  $('#rename').select();
}

function removeDialog(path) {
  const p = projectOf(path);
  modal(`<h3>${_t(`从 ADE 移出「`)}${esc(p.name)}」？</h3><div class="meta" style="margin-top:8px">${_t(`只是在 ADE 里不显示了，任务列表也会一起清掉。文件和模型自己的会话记录都不会删。`)}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary" style="background:var(--red)" data-remove-ok="${esc(path)}${_t(`">移出`)}</button></div>`);
}

document.addEventListener('click', async e => {
  if (!e.target.closest('.menu')) document.querySelector('.menu')?.remove();
  const fv = $('#fileview');
  if (fv && !fv.hidden && !e.target.closest('#fileview,[data-edit],[data-mate],[data-role-group],[data-report],[data-skill],[data-file],[data-skill-msg],#pick,#pop,.menu,#modal,.toast,#voicecap,#atpop,#askpane')) closeFile();
  if (S.pop && e.target.isConnected && !e.target.closest('#pop') && !e.target.closest('[data-pop]') && !e.target.closest('.toast') && !e.target.closest('#modal') && !(S.pop.kind === 'skills' && e.target.closest('#fileview'))) closePop();
  const oh = e.target.closest('[data-open-report]');
  if (oh) { e.stopPropagation(); e.preventDefault(); return invoke('open_report', {path: oh.dataset.openReport}).catch(err => toast(String(err))); }
  const syp = e.target.closest('[data-sync-peer]');
  if (syp) { try { await invoke('sync_set_peer', {peer: syp.checked ? syp.dataset.syncPeer : null}); } catch (err) { toast(String(err)); } return loadSync(); }
  if (e.target.closest('[data-sync-now]')) {
    S.sync = {...S.sync, status: {...(S.sync?.status ?? {}), running: true}}; renderPop();
    try { await invoke('sync_now'); } catch (err) { toast(String(err)); }
    return loadSync();
  }
  if (S.pop?.kind === 'skills' && await rulesClick(e)) return;
  if (e.target.closest('[data-skh-open]')) { S.skhOpen = !S.skhOpen; S.skhTrashOpen = false; return renderPop(); }
  if (e.target.closest('[data-skh-trashopen]')) { S.skhTrashOpen = !S.skhTrashOpen; S.skhOpen = false; return renderPop(); }
  if (e.target.closest('[data-skai-run]')) {
    const force = Object.keys(S.skillReview?.items ?? {}).length > 0;
    S.skillReview = {...S.skillReview, running: true}; renderPop();
    invoke('skill_review_run', {force}).then(ok => { if (!ok) toast(_t('AI 已经在看了')); }).catch(err => toast(String(err)));
    return;
  }
  const sko = e.target.closest('[data-skai-open]');
  if (sko) { S.skaiOpen = S.skaiOpen === sko.dataset.skaiOpen ? null : sko.dataset.skaiOpen; return renderPop(); }
  if (e.target.closest('[data-skh-rescan]')) { S.skillHealth = {...S.skillHealth, scanning: true}; renderPop(); return loadSkillHealth(true); }
  if (e.target.closest('[data-habits-edit]')) { S.habitsEdit = !S.habitsEdit; return renderPop(); }
  if (e.target.closest('[data-habits-refresh]')) { S.habitsBusy = true; renderPop(); invoke('habits_refresh').catch(err => { S.habitsBusy = false; toast(String(err), true); renderPop(); }); return; }
  if (e.target.closest('[data-habits-save]')) { const t = $('#habitstext').value; invoke('habits_set', {text: t}).then(() => { S.habits = t.trim() ? '手动\n' + t.trim() : ''; toast(_t('存好了')); renderPop(); }).catch(err => toast(String(err))); return; }
  if (e.target.closest('[data-skh-all]')) return trashSkills(skillCandidates().map(x => x.dir));
  const skd = e.target.closest('[data-skh-del]');
  if (skd) { e.stopPropagation(); return trashSkills([skd.dataset.skhDel]); }
  const skn = e.target.closest('[data-skh-delname]');
  if (skn) { e.stopPropagation(); return trashSkills(skillDirsOf(skn.dataset.skhDelname)); }
  const skr = e.target.closest('[data-skh-restore]');
  if (skr) {
    try { await invoke('skill_restore', {id: skr.dataset.skhRestore}); S.skillHealth = null; S.catalog = normCatalog(await invoke('local_catalog')); loadSkillHealth(); }
    catch (err) { toast(String(err)); }
    return;
  }
  if (e.target.closest('[data-skill-unify]')) {
    try { const n = await invoke('unify_skills'); toast(n ? `${_t(`补齐了`)} ${n} ${_t(`个，两边都能用了`)}` : _t('两边已经都有了')); S.catalog = normCatalog(await invoke('local_catalog')); renderPop(); } catch (err) { toast(String(err)); }
    return;
  }
  const sk = e.target.closest('[data-skill]');
  if (sk && !e.target.closest('.skbody')) return toggleSkill(sk.dataset.skill);
  const hf = e.target.closest('[data-hfold]');
  if (hf) {
    e.stopPropagation(); e.preventDefault();
    const g = [...roleGroupsAll()].find(x => x[0].id === hf.dataset.hfold) ?? [{id: hf.dataset.hfold}];
    const m = savedMap('helper-fold');
    m[hf.dataset.hfold] = !helpersFolded(g);
    try { localStorage.setItem('helper-fold', JSON.stringify(m)); } catch {}
    return renderItems();
  }
  const ko = e.target.closest('[data-kold]');
  if (ko) { e.stopPropagation(); const id = ko.dataset.kold; S.showOld.has(id) ? S.showOld.delete(id) : S.showOld.add(id); return renderItems(); }
  if (e.target.closest('[data-collab]')) {
    try { localStorage.setItem('collab-open', collabOpen() ? '0' : '1'); } catch {}
    const c = S.detail?.conversation; if (c) setHtml($('#head'), headHtml(S.detail));
    return;
  }
  const ag = e.target.closest('[data-attn-go]');
  if (ag) { e.stopPropagation(); goAttention(ag.dataset.attnGo); return; }
  const cr = e.target.closest('[data-codex-reset]');
  if (cr) { e.stopPropagation(); askCodexReset(cr.dataset.codexReset); return; }
  if (e.target.closest('[data-codex-login]')) { e.stopPropagation(); codexLogin(); return; }
  if (e.target.closest('[data-codex-reread]')) { e.stopPropagation(); S.codexResets = {loading: true}; if (S.pop?.kind === 'usage') renderPop(); loadCodexResets(true); return; }
  const cro = e.target.closest('[data-codex-reset-ok]');
  if (cro) { e.stopPropagation(); useCodexReset(cro.dataset.codexResetOk); return; }
  const kf = e.target.closest('[data-kfold]');
  if (kf) { e.stopPropagation(); return toggleKids(kf.dataset.kfold); }
  const pb = e.target.closest('[data-perm]');
  if (pb) { e.stopPropagation(); return permMenu(pb); }
  const trb = e.target.closest('[data-tr-menu]');
  if (trb) { e.stopPropagation(); return trMenu(trb, trb.dataset.trMenu); }
  const ps = e.target.closest('[data-perm-set]');
  if (ps) {
    const id = ps.dataset.permId, perm = ps.dataset.permSet;
    S.perm[id] = perm; document.querySelector('.menu')?.remove();
    document.querySelectorAll(`[data-perm="${id}"]`).forEach(b => { b.outerHTML = permPill(id, b.dataset.cli); });
    if (id !== 'new') invoke('set_task_perm', {id, perm}).then(toast).catch(err => toast(String(err)));
    return;
  }
  const rgp = e.target.closest('[data-role-group]');
  if (rgp) { e.stopPropagation(); const k = 'role:' + rgp.dataset.roleGroup + ':' + rgp.dataset.role; return S.mate === k && !$('#fileview')?.hidden ? closeFile() : openRoleGroup(rgp.dataset.roleGroup, rgp.dataset.role); }
  const skm = e.target.closest('[data-skill-msg]');
  if (skm) { const x = $('#msgs')?._skill?.[skm.dataset.skillMsg]; if (x) openSide(`${_t(`技能「`)}${x.name}」`, x.dir.replace(/^\/Users\/[^/]+/, '~'), md(x.body)); return; }
  const ro = e.target.closest('[data-rev-off],[data-rev-on]');
  if (ro) {
    const id = ro.dataset.revOff ?? ro.dataset.revOn, off = 'revOff' in ro.dataset;
    (S.revOff ??= {})[id] = off; closePick(); renderItems();
    invoke('set_review_off', {id, off}).catch(err => toast(String(err)));
    const el = $('#rvpick'); if (el) el.innerHTML = revPill(id);
    toast(off ? _t('这个任务不交叉评审了') : _t('交叉评审打开了：改动较大时自动审，小改动不审'));
    if (!off) openPick('rev:' + id, $('#rvpick button') ?? ro);   // 打开的同时就能选用谁审，不用再点一次
    return;
  }
  const rr = e.target.closest('[data-rev-reset]');
  if (rr) { const id = rr.dataset.revReset; closePick(); delete S.revSpec[id]; invoke('set_review_spec', {id, spec: null}).catch(err => toast(String(err))); const el = $('#rvpick'); if (el) el.innerHTML = revPill(id); return; }
  const rm = e.target.closest('[data-rc-model-reset]');
  if (rm) { closePick(); rcSetModel(rm.dataset.rcModelReset, null); return; }
  const kr = e.target.closest('[data-kid-reset]');
  if (kr) { const id = kr.dataset.kidReset; closePick(); delete S.kidSpec[id]; invoke('set_kid_spec', {id, spec: null}).catch(err => toast(String(err))); const kp = $('#kpick'); if (kp) kp.innerHTML = kidPill(id); return; }
  const mt = e.target.closest('[data-mate]');
  if (mt) { e.stopPropagation(); return S.mate === mt.dataset.mate && !$('#fileview')?.hidden ? closeFile() : openMate(mt.dataset.mate); }
  const rv = e.target.closest('[data-review]');
  if (rv) { e.stopPropagation(); e.preventDefault(); return reviewPop(rv.dataset.review, rv); }
  const rg = e.target.closest('[data-review-go]');
  if (rg) return startReview(rg.dataset.reviewGo);
  const rp = e.target.closest('[data-report]');
  if (rp) return openReport(rp.dataset.report);
  const fl = e.target.closest('a[data-file]');
  if (fl) { e.preventDefault(); return openFile(fl.dataset.file, fl); }
  if (e.target.closest('[data-file-close]')) { closeFile(); const o = e.target.closest('[data-open]'); if (o) open(o.dataset.open); return; }
  const edc = e.target.closest('[data-edit]');
  if (edc) { e.preventDefault(); return openEdit(edc.dataset.edit, edc.dataset.steps.split(',')); }
  const link = e.target.closest('a[data-url]');
  if (link) { e.preventDefault(); return invoke('open_link', {url: link.dataset.url}).catch(err => toast(String(err))); }
  const stb = e.target.closest('[data-stats-tab]');
  if (stb) { try { localStorage.setItem('statsTab', stb.dataset.statsTab); } catch {} return renderPop(); }
  const ghm = e.target.closest('[data-gh-more]');
  if (ghm) { ghCommits.get(ghm.dataset.ghMore).shown += 100; return renderPop(); }
  if (e.target.closest('[data-gh-all]')) { S.ghAll = !S.ghAll; return renderPop(); }
  const ghc = e.target.closest('[data-gh-commit]');
  if (ghc) return invoke('open_link', {url: 'https://github.com/' + ghc.dataset.ghCommit}).catch(err => toast(String(err), true));
  const sr = e.target.closest('[data-stats-range]');
  if (sr) { try { localStorage.setItem('statsRange', sr.dataset.statsRange); } catch {} return renderPop(); }
  const ad = e.target.closest('[data-att-del]');
  if (ad) {
    const sub = ad.closest('.atts')?.dataset.for, [gone] = S.atts[sub ?? mainKey()]?.splice(+ad.dataset.attDel, 1) ?? [];
    const ta = sub ? subTa() : $('#reply') || $('#prompt');
    if (gone?.tag && ta?.value.includes(gone.tag)) { ta.value = ta.value.split(gone.tag).join(''); ta.dispatchEvent(new Event('input', {bubbles: true})); }
    return renderAtts();
  }
  const mobile = e.target.closest('[data-mobile]');
  if (mobile) return mobileAccess(mobile.dataset.mobile);
  const kp = e.target.closest('[data-key-press]');
  if (kp) { const undo = cardAnswered(kp.dataset.keyPress === 'enter' ? _t('选了：确认') : _t('选了：取消')); return invoke('term_key', {id: kp.dataset.id, key: kp.dataset.keyPress}).catch(err => { toast(String(err)); undo(); }); }
  const t = e.target.closest('[data-close],[data-project-menu],[data-open],[data-project],[data-set],[data-tag],[data-tags],[data-copy],button[data-theme],[data-focus],[data-new],[data-start],[data-hint],[data-send],[data-stash],[data-menu],[data-ask],[data-ask-submit],[data-ask-skip],[data-add-project],[data-create],[data-close-modal],[data-rename],[data-rename-ok],[data-task-act],[data-show-arch],[data-todo-hide],[data-todo-pick],[data-tpick],[data-texpand],[data-earlier],[data-tundo],[data-tsend],[data-quick],[data-cli-upd],[data-go-on],[data-switch-go],[data-ctx-menu],[data-tgt-menu],[data-lang],[data-rmore],[data-remove],[data-remove-ok],[data-cli],[data-import],[data-pop],[data-rail],[data-rail-open],[data-new-host],[data-edit-host],[data-add-host],[data-cancel-host],[data-remove-host],[data-remove-host-ok],[data-phost],[data-fix-host],[data-machine],[data-model-row],[data-role-new],[data-role-edit],[data-role-save],[data-role-cancel],[data-role-del],[data-mo-up],[data-mo-down],[data-mo-del],[data-mo-add],[data-role-pick],[data-hand],[data-hand-pick],[data-pin-project],[data-pd-add],[data-pd-del],[data-pd-main],[data-ed-add],[data-ed-del],[data-ed-save],[data-dirs],[data-drawer],[data-drawer-new],[data-pop-close]');
  if (!t) { if (e.target.id === 'modal') closeModal(); return; }
  const d = t.dataset;
  if (d.close) {
    e.stopPropagation();
    S.tabs = S.tabs.filter(x => x !== d.close);
    if (S.sel && tabOf(S.sel) === d.close) { S.sel = S.tabs.at(-1) || null; lastDetail = ''; refreshDetail(); }
    renderTabs(); renderItems(); return;
  }
  if (d.projectMenu) { e.stopPropagation(); const r = t.getBoundingClientRect(); return projectMenu(d.projectMenu, r.left, r.bottom + 4); }
  if ('import' in d) return importModels(d.import);
  if ('popClose' in d) return closePop();

  if ('newHost' in d) { S.addingHost = true; if (S.hostDraft.edit) { S.hostDraft = {name: '', target: '', port: '22'}; S.hostError = null; } renderPop(); $('#hname')?.focus(); return; }
  // 改地址：同一个表单，存的时候按原来的 id 存，那台机器上的项目和任务不受影响
  if (d.editHost) { const h = hostOf(d.editHost); if (!h) return; S.addingHost = true; S.hostDraft = {name: h.name, target: h.target, port: String(h.port || 22), edit: h.id}; S.hostError = null; renderPop(); $('#htarget')?.focus(); $('#htarget')?.select(); return; }
  if ('cancelHost' in d) { S.addingHost = false; S.hostError = null; if (S.hostDraft.edit) S.hostDraft = {name: '', target: '', port: '22'}; return renderPop(); }
  if (d.fixHost) return fixHost(d.fixHost);
  if (d.handPick) {
    const [cli, model] = d.handPick.split('|'), h = hostOf(d.host), c = S.detail?.conversation;
    closeModal(); if (!c || !h) return;
    const x = remoteChoices(h.id).find(y => y.cli === cli && y.model === model);
    try { await handoffSend(c, h, {cli, model, label: x?.label || modelName(cli)}); } catch (e) { toast(String(e)); }
    return;
  }
  if (d.hand) return handoffAction(d.hand, d.host);
  if ('drawer' in d) return toggleDrawer();
  if ('drawerNew' in d) { const p = projectOf(S.project); if (p) mountDrawer(p, true); return; }
  if ('pdAdd' in d) return pickDirInto(pickedDirs, () => {
    const n = $('#pname'); if (n && !n.value.trim() && pickedDirs[0]) n.value = pickedDirs[0].split('/').filter(Boolean).pop();
    updateWhere();
  });
  if ('pdMain' in d) { pickedDirs.unshift(...pickedDirs.splice(+d.pdMain, 1)); return updateWhere(); }
  if ('pdDel' in d) { pickedDirs.splice(+d.pdDel, 1); return updateWhere(); }
  if (d.dirs) return dirsDialog(d.dirs);
  if ('edAdd' in d) return pickDirInto(editDirs.dirs, () => { $('#edirs').innerHTML = dirList(editDirs.dirs, 'ed'); });
  if ('edDel' in d) { editDirs.dirs.splice(+d.edDel, 1); $('#edirs').innerHTML = dirList(editDirs.dirs, 'ed'); return; }
  if ('edSave' in d) {
    // 显示的是 ~ 开头的路径，存的时候还原成完整路径
    await invoke('set_project_dirs', {project: editDirs.project, dirs: editDirs.dirs.map(expandHome)});
    closeModal(); lastOverview = ''; refreshOverview(); toast(_t('保存好了，之后新开的任务都能用这些目录')); return;
  }
  if ('machine' in d) { S.popMachine = d.machine; S.addingHost = false; S.hostError = null; return renderPop(); }
  if (d.modelRow) { S.openModel = S.openModel === d.modelRow ? null : d.modelRow; return renderPop(); }
  if ('roleNew' in d) { S.editRole = {isNew: true, name: '', duty: '', prompt: '', models: [{cli: 'claude'}], builtin: false}; renderPop(); return $('#rname')?.focus(); }
  if (d.roleEdit) {
    const r = S.catalog.roles.find(x => x.name === d.roleEdit);
    S.editRole = {...r, models: r.models.map(m => ({...m})), old: r.name, isNew: false}; return renderPop();
  }
  if ('roleCancel' in d) { S.editRole = null; return renderPop(); }
  if ('roleSave' in d) return saveRole();
  if ('roleDel' in d) return deleteRole();
  if (d.moUp || d.moDown || d.moDel || 'moAdd' in d) {
    syncRoleForm();
    const m = S.editRole.models, i = +(d.moUp ?? d.moDown ?? d.moDel);
    if (d.moUp) [m[i - 1], m[i]] = [m[i], m[i - 1]];
    else if (d.moDown) [m[i + 1], m[i]] = [m[i], m[i + 1]];
    else if (d.moDel) m.splice(i, 1);
    else m.push({cli: 'claude'});
    return renderPop();
  }
  if ('addHost' in d) return addHost();
  if (d.removeHost) return removeHost(d.removeHost);
  if (d.removeHostOk) return removeHostNow(d.removeHostOk);
  if ('phost' in d) {
    pickedHost = d.phost || null;
    document.querySelectorAll('[data-phost]').forEach(x => x.classList.toggle('on', x.dataset.phost === d.phost));
    return updateWhere();
  }
  if (d.pop) return openPop(d.pop, t);
  if ('rail' in d) return toggleRail();
  if ('railOpen' in d) { if (document.body.classList.contains('rail-min')) toggleRail(); return; }
  if (d.open) { if (t.closest("#pop")) closePop(); return open(d.open); }
  if (d.project) {
    // 换项目：右边换成那个项目上次开着的任务；没开过就打开它最近的一个任务；一个任务都没有才是输入框
    S.project = d.project; S.tag = null;
    // 先用你在这个项目里最后选的那个任务（还在的话），再退回到打开过的标签、最近的任务
    const mine = projSel()[d.project];
    if (mine && convOf(mine)?.project === d.project) S.sel = mine;
    else if (!projectTabs().includes(tabOf(S.sel))) S.sel = projectTabs().filter(x => x !== 'new').at(-1) || latestTask(d.project) || null;
    if (S.sel && !S.tabs.includes(tabOf(S.sel))) S.tabs.push(tabOf(S.sel));
    lastDetail = ''; renderRail(); renderItems(); renderTabs();
    if (S.sel && S.sel !== 'new') refreshDetail(); else renderBody();
    followDrawer(); return;
  }
  if (d.theme) { applyTheme(d.theme); renderSettings(); renderPop(); invoke('set_theme', {theme: d.theme}).catch(() => {}); return; }
  if (d.tag) { S.tag = S.tag === d.tag ? null : d.tag; renderItems(); return; }
  if (d.tags) return editTags(t, d.tags);
  if (d.copy) return copy(d.copy);
  if ('focus' in d) return toggleFocus();
  if ('new' in d) return newTask();
  if (d.start) return start(d.start === 'blank' ? '' : $('#prompt').value);
  if (d.hint) { const p = $('#prompt'); p.value = d.hint; p.focus(); return; }
  if (d.send) return t.classList.contains('stop') ? (pending[d.send]?.length ? invoke('flush_queued', {id: d.send}).catch(err => toast(String(err))) : taskAct('interrupt', d.send)) : sendReply(d.send);
  if (d.stash) return stashMenu(t, d.stash);
  if (d.lang) {
    if ((localStorage.getItem('lang') || 'auto') === d.lang) return;
    localStorage.setItem('lang', d.lang);
    return location.reload();
  }
  if ('ctxMenu' in d) return ctxMenu(t);
  if (d.tgtMenu) return tgtMenu(t, d.tgtMenu);
  if (d.rmore) {
    document.querySelector('.menu')?.remove();
    const r = t.getBoundingClientRect(), m = Object.assign(document.createElement('div'), {className: 'menu'});
    m.innerHTML = roleGroups(d.rmore).filter(([, g]) => !roleHot(currentOf(g))).slice(3).map(([role, g]) => { const k = currentOf(g), f = mateFacts(k); return `<button data-open="${k.id}"><span class="rchip ${f.cls}"><i></i>${esc(role)}</span><span class="mstate">${esc(f.state)}</span></button>`; }).join('');
    m.style.left = r.left + 'px'; m.style.top = (r.bottom + 4) + 'px';
    m.addEventListener('click', () => setTimeout(() => m.remove()));
    return document.body.append(m);
  }
  if (d.goOn) {
    return sendReply(d.goOn, _t('接着做你刚才说的这些，一件件做完；全部做完、或者真需要我定的时候再停下来回我'));
  }
  if (d.switchGo) {
    const b = t; b.disabled = true; b.textContent = _t('在交接…');
    try {
      const nid = await invoke('switch_vendor', {id: d.switchGo, spec: JSON.parse(d.switchSpec)});
      closeModal(); lastOverview = ''; await refreshOverview(); open(nid);
      toast(_t('交接好了，新任务在读交接说明，接着做'));
    } catch (err) { closeModal(); toast(String(err)); }
    return;
  }
  if ('cliUpd' in d) {
    invoke('update_cli', {host: d.cliHost || null, cli: d.cliUpd || null});
    (S.cliUpd ?? []).filter(u => (u.host ?? '') === (d.cliHost || '') && (!d.cliUpd || u.cli === d.cliUpd)).forEach(u => { u.state = 'running'; });
    return renderPop();
  }
  if (d.tpick) {
    // 改选、取消选：之前那个「2 秒后发出」作废
    clearTimeout(S.todoTimer); S.todoTimer = null;
    const p = S.todoPicks[d.tpick] ??= {};
    p[d.tk] === d.tv ? delete p[d.tk] : p[d.tk] = d.tv;
    // 换成不用写字的选项：之前在「其他…」里写的字不要了，免得一起发出去
    if (!needNote(p[d.tk]) && S.todoNotes[d.tpick]) delete S.todoNotes[d.tpick][d.tk];
    const box = $('#todocard'), td = box?._todo;
    // 只有一处要回（一组按钮）：点了就发，不用再点「发送」
    // 点了马上发、卡片马上收起、你的回答马上上屏（以前要等 2 秒）；没发出去卡片和选的都回来
    if (td && box.querySelectorAll('.tbtns').length === 1 && !box.querySelector('.tnote') && p[d.tk] && !needNote(p[d.tk])) {
      const msg = todoReply(td.key, td.items), keep = {...p};
      delete S.todoPicks[td.key]; dropKept(td.id);
      sendReply(td.id, msg).then(ok => {
        if (ok !== false) return;
        S.todoPicks[td.key] = keep; keepTodo(td);
        if (S.detail?.conversation?.id === td.id) setTodo(S.detail, S.detail.conversation);
      });
      return;
    }
    if (td) {
      redrawTodo(box, td); keepTodo(td);
      if (needNote(p[d.tk])) box.querySelector(`.tnote[data-tk="${d.tk}"]`)?.focus();
    }
    return;
  }
  if (d.earlier) {
    S.earlierOpen.has(d.earlier) ? S.earlierOpen.delete(d.earlier) : S.earlierOpen.add(d.earlier);
    const c = S.detail?.conversation; if (c) renderEarlier(c);
    return;
  }
  if (d.texpand != null) {
    const box = $('#todocard'), td = box?._todo; if (!td) return;
    (S.todoExp[td.key] ??= new Set()).add(+d.texpand);
    redrawTodo(box, td); keepTodo(td);
    return;
  }
  if ('tundo' in d) {
    clearTimeout(S.todoTimer);
    const box = $('#todocard'), td = box?._todo; if (!td) return;
    delete S.todoPicks[td.key];
    redrawTodo(box, td); keepTodo(td);
    return;
  }
  if (d.tsend) {
    const td = $('#todocard')?._todo;
    if (!td) return;
    const msg = withCardAtts(td.key, todoReply(td.key, td.items)); if (!msg) return;
    // 发出去了再清；没发出去（终端关了、在等确认…）选的和写的都留着，卡片照原样
    const keep = [S.todoPicks[td.key], S.todoNotes[td.key]];
    delete S.todoPicks[td.key]; delete S.todoNotes[td.key]; dropKept(td.id);
    const ok = await sendReply(td.id, msg);
    if (ok === false) {
      if (keep[0]) S.todoPicks[td.key] = keep[0];
      if (keep[1]) S.todoNotes[td.key] = keep[1];
      keepTodo(td);
      const box = $('#todocard'); if (box?._todo?.key === td.key) redrawTodo(box, td);
    }
    return;
  }
  if (d.quick) {
    const id = S.detail?.conversation?.id; if (!id) return;
    return sendReply(id, d.quick, true);
  }
  if (d.todoPick) {
    return sendReply(d.id, d.todoPick);
  }
  if (d.todoHide) { clearTimeout(S.todoTimer); S.todoTimer = null; todoHidden.add(d.todoHide); dropKept(S.sel); const b = $('#todocard'); if (b) { b.hidden = true; b.innerHTML = ''; } foldTodoSection(); const cc = convOf(S.sel); if (cc) renderAttn(cc); return; }
  if (d.menu) return chooseMenu(d.menu, d.key, t.textContent.trim());
  if (d.ask != null && asking) {
    const qi = +d.ask, oi = +d.opt;
    if (asking.questions[qi]?.multi) {
      const cur = Array.isArray(asking.picks[qi]) ? asking.picks[qi] : [];
      asking.picks[qi] = cur.includes(oi) ? cur.filter(x => x !== oi) : [...cur, oi];
      return renderAsking();
    }
    asking.picks[qi] = oi;
    // 只问一个单选：点了就答；问好几个、或者有多选题：选完点提交
    if (asking.questions.length === 1) return answerAsking(null);
    return renderAsking();
  }
  if ('askSubmit' in d) return answerAsking(null);
  if (d.askSkip != null && asking) { asking.picks[+d.askSkip] = {text: _t('不用')}; return renderAsking(); }
  if ('addProject' in d) return addProjectDialog();
  if ('create' in d) return createProject();
  if ('closeModal' in d) return closeModal();
  if (d.rename) { document.querySelector('.menu')?.remove(); return renameDialog(d.rename); }
  if (d.taskAct === 'pin') { document.querySelector('.menu')?.remove(); return togglePin('task', d.id); }
  if (d.pinProject) { document.querySelector('.menu')?.remove(); return togglePin('project', d.pinProject); }
  if (d.taskAct) return taskAct(d.taskAct, d.id, 'ok' in d ? (d.taskAct === 'rename' ? $('#trename').value : '') : null);
  if ('showArch' in d) { S.showArch = !S.showArch; return renderItems(); }
  if (d.renameOk) {
    const name = $('#rename').value.trim(), pid = d.renameOk; if (!name) return toast(_t('名字不能空着'));
    closeModal();
    return change(ov => { const p = ov.projects.find(p => p.id === pid); if (p) p.name = name; }, () => invoke('rename_project', {id: pid, name})).catch(e => toast(String(e)));
  }
  if (d.remove) { document.querySelector('.menu')?.remove(); return removeDialog(d.remove); }
  if (d.removeOk) {
    const pid = d.removeOk; closeModal();
    const saving = change(ov => { ov.projects = ov.projects.filter(p => p.id !== pid); }, () => invoke('remove_project', {id: pid}));
    if (S.project === pid) { S.project = S.overview.projects[0]?.id ?? null; renderRail(); renderItems(); renderTabs(); }
    renderBody(); return saving.catch(e => { toast(String(e)); renderBody(); });
  }
});

document.addEventListener('input', e => {
  if (e.target.id === 'pname') updateWhere();
  if (['hname', 'htarget', 'hport'].includes(e.target.id)) syncHostDraft();
});

document.addEventListener('contextmenu', e => {
  // 回复里的链接：系统自带的右键菜单会复制出「tauri://localhost/#」、点了还会把窗口带走，换成自己的
  const ln = e.target.closest('a[data-file],a[data-url]');
  if (ln) { e.preventDefault(); return linkMenu(ln, e.clientX, e.clientY); }
  const task = e.target.closest('#list [data-open]');
  if (task) { e.preventDefault(); return taskMenu(task.dataset.open, e.clientX, e.clientY); }
  const t = e.target.closest('[data-project]');
  if (!t) return;
  e.preventDefault(); projectMenu(t.dataset.project, e.clientX, e.clientY);
});

// 链接的右键菜单：打开、复制完整路径 / 链接
function linkMenu(a, x, y) {
  document.querySelector('.menu')?.remove();
  const url = a.dataset.url, file = a.dataset.file;
  let full = url;
  if (file) {
    let p = file.replace(/^file:\/\/(localhost)?/i, '').replace(/^<(.*)>$/, '$1').replace(/[?#].*$/, '');
    try { p = decodeURI(p); } catch {}
    const base = S.detail?.conversation?.cwd || '';
    full = p.startsWith('/') ? p : p.startsWith('~/') && S.home ? S.home + p.slice(1) : `${base}/${p.replace(/^\.\//, '')}`;
  }
  const m = Object.assign(document.createElement('div'), {className: 'menu'});
  m.innerHTML = (url ? `<button data-url="${esc(url)}${_t(`">在浏览器打开`)}</button>` : `<button data-file="${esc(file)}${_t(`">打开`)}</button>`)
    + `<button data-copy="${esc(full)}">${url ? _t('复制链接') : _t('复制路径')}</button>`;
  m.style.left = Math.min(x, innerWidth - 180) + 'px'; m.style.top = Math.min(y, innerHeight - 100) + 'px';
  m.addEventListener('click', () => setTimeout(() => m.remove()), {once: true});
  document.body.append(m);
}
// 任务的右键菜单：重命名、打断（在干活时）、归档 / 取消归档、从 ADE 删除
function taskMenu(id, x, y) {
  document.querySelector('.menu')?.remove();
  const c = convOf(id); if (!c) return;
  const m = Object.assign(document.createElement('div'), {className: 'menu'});
  m.innerHTML = `<button data-task-act="pin" data-id="${id}">${pinnedTask(id) ? _t('取消置顶') : _t('置顶')}</button><button data-task-act="rename" data-id="${id}${_t(`">重命名`)}</button>`
    + (c.terminal && working(c) ? `<button data-task-act="interrupt" data-id="${id}${_t(`" data-tip="像在终端里按 Esc：停下手上这一步，对话还在，接着跟它说怎么改">打断`)}</button>` : '')
    + (!c.parent && !c.host ? `<button ${S.bridge ? 'data-recept-add' : 'data-rc-setup'}="${id}" data-tip="${_t('机器人收到、分到这个任务的消息，由它查完替你回复')}">${_t('加一个接待')}</button>` : '')
    + (moveTo(c).length ? `<button data-move-list="${id}">${_t('移到其他项目…')}</button>` : '')
    + `<button data-task-act="${c.archived ? 'unarchive' : 'archive'}" data-id="${id}">${c.archived ? _t('取消归档') : _t('归档')}</button>`
    + `<button class="danger" data-task-act="remove" data-id="${id}${_t(`">从 ADE 删除`)}</button>`;
  m.style.left = Math.min(x, innerWidth - 180) + 'px'; m.style.top = Math.min(y, innerHeight - 160) + 'px';
  document.body.append(m);
}
// 能移过去的项目：同一台电脑上的（对话记录和代码都在那台电脑上）；子任务跟着主任务走
function moveTo(c) {
  const from = projectOf(c.project);
  return c.parent ? [] : (S.overview?.projects ?? []).filter(p => p.id !== c.project && (p.host ?? null) === (from?.host ?? null));
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-move-list],[data-move-to]'); if (!b) return;
  e.preventDefault(); e.stopImmediatePropagation();
  const m = b.closest('.menu');
  if (b.dataset.moveTo) { m?.remove(); return taskAct('move', b.dataset.id, b.dataset.moveTo); }
  const id = b.dataset.moveList, c = convOf(id); if (!c || !m) return m?.remove();
  // 还在原地，换成项目列表
  m.classList.add('movemenu');
  m.innerHTML = `<div class="mm-h">${_t('移到哪个项目')}</div>` + moveTo(c).map(p => `<button data-move-to="${esc(p.id)}" data-id="${id}" data-tip="${esc(p.path_display ?? '')}">${esc(p.name)}</button>`).join('');
  const r = m.getBoundingClientRect();
  m.style.top = Math.max(8, Math.min(r.top, innerHeight - m.offsetHeight - 8)) + 'px'; m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)) + 'px';
}, true);
async function taskAct(act, id, title) {
  document.querySelector('.menu')?.remove();
  const c = convOf(id);
  if (act === 'rename' && title == null) {
    modal(`<h3>${_t(`重命名任务`)}</h3><input id="trename" value="${esc(c?.title ?? '')}" maxlength="60" autocomplete="off" style="width:100%;margin-top:12px">
      <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary" data-task-act="rename" data-id="${id}${_t(`" data-ok>保存`)}</button></div>`);
    return $('#trename').select();
  }
  if (act === 'remove' && title == null) {
    return modal(`<h3>${_t(`从 ADE 删除「`)}${esc(c?.title ?? '')}」？</h3><div class="meta" style="margin-top:8px">${_t(`它派出去的子任务也一起删。先放进回收站，7 天内能拿回来，之后自动删掉。代码和模型自己的对话记录都不动。`)}</div>
      <div class="foot"><button class="ghost" data-close-modal>${_t(`取消`)}</button><button class="primary danger" data-task-act="remove" data-id="${id}${_t(`" data-ok>删除`)}</button></div>`);
  }
  try {
    const name = (title ?? '').trim();
    if (act === 'rename' && !name) return toast(_t('名字不能空着'));
    const mine = x => x.id === id || x.parent === id;
    const apply = {rename: edit(id, x => { x.title = name; }), archive: edit(id, x => { x.archived = true; }), unarchive: edit(id, x => { x.archived = false; }),
      move: ov => ov.conversations.filter(mine).forEach(x => { x.project = title; }), remove: ov => { ov.conversations = ov.conversations.filter(x => !mine(x)); }}[act];
    const job = () => invoke('task_action', {id, action: act, title: title ?? null});
    closeModal();
    // 打断要等它真停下；别的先改页面、后台再存
    const from = S.project, here = S.sel === id;
    if (act === 'move' && here) S.project = title;   // 正开着它：跟着去新项目（要在重画之前，不然会先跳到别的任务）
    if ((act === 'archive' || act === 'remove') && here) S.sel = null;
    if (act === 'archive' && here || act === 'remove') S.tabs = S.tabs.filter(x => x !== id);
    const saving = apply ? change(apply, job) : job();
    if (!apply) await saving; else saving.catch(e => { toast(String(e)); if (act === 'move' && S.project === title) { S.project = from; redrawList(); } });
    if (!apply) refreshOverview();
    renderRail(); renderItems(); renderTabs();
    if (S.sel && S.sel !== 'new') refreshDetail(); else { $('#body').dataset.key = ''; renderBody(); }
    toast({archive: _t('已归档，在列表最下面「已归档」里'), unarchive: _t('已放回列表'), interrupt: _t('打断了，接着跟它说怎么改'), remove: _t('已放进回收站，7 天内能拿回来'), rename: _t('改好了'), move: _t('移到「{0}」了，对话都在，还在原来的目录里干活', projectOf(title)?.name ?? '')}[act]);
  } catch (e) { toast(String(e)); }
}

// 输入法正在选字（拼音还没上屏）时按的回车是确认候选词，不是提交
// 输入法在拼字：这时的回车是选字，不是发送。macOS 的 WebKit 先发 compositionend 再发这个回车的 keydown（那时 isComposing 已经是 false），
// 所以刚结束拼字 100 毫秒内的回车也算选字
// 只算刚在同一个输入框里拼完字的那一下回车，别的框里的回车照常
let compEnd = 0, compEl = null;
document.addEventListener('compositionend', e => { compEnd = performance.now(); compEl = e.target; }, true);
const composing = e => e.isComposing || e.keyCode === 229 || (e.key === 'Enter' && e.target === compEl && performance.now() - compEnd < 100);

// 输入框里按 ↑ / ↓：翻你在这个任务里发过的话（像终端那样），翻出来可以改了再发。
// 只在输入框空着、或者正停在翻出来、还没改过的那句上时才翻，写了一半的话不会被盖掉
let hist = null;   // {id, list, i}
function sentList(id) {
  const ms = S.detail?.conversation?.id === id ? S.detail.messages ?? [] : [];
  const out = [];
  for (const t of [...ms.filter(m => m.role === 'user' || m.role === 'command').map(m => m.text), ...(pending[id] ?? []).filter(p => !p.pick).map(p => p.text)]) {
    const x = String(t).replace(/<\/?pasted_content[^>]*>/g, '').trim();
    if (!x || x.startsWith('[ADE') || x.startsWith('（ADE')) continue;
    if (out.at(-1) !== x) out.push(x);
  }
  return out;
}
function histKey(e) {
  const ta = e.target;
  if (ta.id !== 'reply' || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') || e.shiftKey || e.metaKey || e.ctrlKey || e.altKey) return false;
  const id = S.sel, on = hist && hist.id === id && ta.value === hist.list[hist.i];
  if (!on && ta.value.trim()) return false;
  // 停在没改过的那句上：↑↓ 只管翻（多行的也是）；改过了就是普通的上下移光标
  if (e.key === 'ArrowDown' && !on) return false;
  if (!on) { const list = sentList(id); if (!list.length) return false; hist = {id, list, i: list.length}; }
  const i = hist.i + (e.key === 'ArrowUp' ? -1 : 1);
  if (i < 0) { e.preventDefault(); return true; }
  e.preventDefault();
  hist.i = i;
  // 翻过最新那句：回到空的输入框
  ta.value = i >= hist.list.length ? '' : hist.list[i];
  if (i >= hist.list.length) hist = null;
  ta.setSelectionRange(ta.value.length, ta.value.length);
  ta.dispatchEvent(new Event('input', {bubbles: true}));
  return true;
}

// Esc 一次只退一层：先收最上面的弹层，再取消正在编辑的，最后才是收起右边、退出专注。
// 不管有没有东西可退都要接住：漏给系统的话，全屏时会变成退出全屏、窗口缩小
function escBack(e) {
  if (e.defaultPrevented) return;   // 看图、语音、@ 和 / 的列表、改标签自己处理过了
  e.preventDefault();
  if (!$('#modal').hidden) return closeModal();
  const menu = document.querySelector('.menu'); if (menu) return menu.remove();
  const quote = $('#qbox'); if (quote) return quote.remove();
  if (pk) return closePick();
  const file = $('#fileview'), open = file && !file.hidden, el = document.activeElement;
  // 设置里正在填的表单：和点「取消」一样，回到列表
  if (S.pop) { if (open && file.classList.contains('skill')) return closeFile(); const no = $('#pop').querySelector('[data-role-cancel],[data-cancel-host]'); return no ? no.click() : closePop(); }
  if (el?.matches?.('input,textarea,[contenteditable="true"]')) {
    const no = el.id === 'rc-say' ? $('#rc-to [data-rc-to-x]') : null;
    if (no && rcTarget) return no.click();   // 接待里「自己写 / 回复某条」：先取消对着谁写
    if (hist && el.value === hist.list[hist.i]) { hist = null; el.value = ''; el.dispatchEvent(new Event('input', {bubbles: true})); return; }   // ↑ 翻出来的旧话：回到空的
    return el.blur();   // 写了一半的字都留着
  }
  const deny = document.querySelector('[data-deny-no]'); if (deny) return deny.click();
  if (open) return closeFile();
  if (document.body.classList.contains('focus')) toggleFocus(false);
}

document.addEventListener('keydown', e => {
  if (composing(e)) return;
  if (slashKey(e)) return;
  if (histKey(e)) return;
  const inTerm = e.target.closest?.('.xterm');
  if (e.metaKey && e.key === '\\') { e.preventDefault(); return toggleFocus(); }
  if (e.metaKey && e.key.toLowerCase() === 'b') { e.preventDefault(); return toggleRail(); }
  if ((e.metaKey && e.key.toLowerCase() === 'j') || (e.ctrlKey && e.key === '`')) { e.preventDefault(); return toggleDrawer(); }
  if (e.metaKey && e.key.toLowerCase() === 'n' && S.project) { e.preventDefault(); return newTask(); }
  if (e.metaKey && e.key.toLowerCase() === 's' && e.target.id === 'reply') { e.preventDefault(); const id = $('#resume')?.dataset.key; if (id && id === S.sel) stashNow(id); return; }
  // 回车发送，Shift+回车换行；输入法还在选字时的回车不算
  if (e.key === 'Enter' && !e.shiftKey && !composing(e) && e.target.id === 'prompt') { e.preventDefault(); return start(e.target.value); }
  if (e.key === 'Enter' && !e.shiftKey && !composing(e) && e.target.id === 'reply') {
    e.preventDefault();
    // 输入框是哪个任务的（切任务时新任务还没画出来，框里还是上一个的草稿）：对不上就不发
    const k = $('#resume')?.dataset.key;
    if (!k || k !== S.sel) return;
    return sendReply(k);
  }
  if (e.key === 'Escape' && !inTerm) return escBack(e);
  if (e.key === 'Enter' && e.target.id === 'rename') $('[data-rename-ok]')?.click();
  if (e.key === 'Enter' && !composing(e) && e.target.id === 'trename') $('[data-task-act="rename"][data-ok]')?.click();
  if (e.key === 'Enter' && (e.target.id === 'pname' || e.target.id === 'pdir')) createProject();
  if (e.key === 'Enter' && ['hname', 'htarget', 'hport'].includes(e.target.id)) addHost();
});

// ---------- 定时刷新（只在窗口可见时） ----------
let tickN = 0;
setInterval(() => {
  if (document.hidden) return;
  tickN++;
  if (tickN % 2 === 0) refreshOverview();
  // 「刚刚」「3 分钟前」这类时间就地更新，不重画消息
  // 「刚刚 / 3 分钟前」：消息区和任务列表都跟着走，不然列表一直停在「刚刚」
  if (tickN % 15 === 0) document.querySelectorAll('#msgs time[data-at], #items time[data-at]').forEach(t => { t.textContent = when(+t.dataset.at); });
  // 任务有新内容后端会推（task-live），这里只是兜底
  if (S.sel && S.sel !== 'new' && tickN % 5 === 0) refreshDetail();
}, 2000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) { refreshOverview(); refreshDetail(); } });

document.body.classList.toggle('rail-min', railMin());
try { document.body.classList.toggle('focus', localStorage.getItem('focus') === '1'); } catch {}
try { drawerHeight(+localStorage.getItem('drawer-h') || 0); } catch {}
document.addEventListener('scroll', e => {
  const el = e.target;
  if (el instanceof Element && el.closest('#rail') && el.scrollLeft) el.scrollLeft = 0;
}, true);
invoke('get_theme').then(applyTheme).catch(() => {});
invoke('local_models').then(m => { S.models = m; renderSettings(); }).catch(() => {});
invoke('hosts').then(h => { S.hosts = h; renderRail(); refreshProjectForm(); }).catch(() => {});
// 模型和机器都读到了再看有没有从没试过的
Promise.all([invoke('local_models'), invoke('hosts')]).then(([m, h]) => { S.models = m; S.hosts = h; checkUntested(); }).catch(() => {});
refreshUsage(); setInterval(refreshUsage, 60000);
// 用量窗口开着：Codex 服务端的额度 2 分钟重读一次（后台 2 分钟内读过就直接用）
setInterval(() => { if (S.pop?.kind === 'usage' && !document.hidden) loadCodexResets(); }, 120000);
invoke('get_coordinator').then(c => { S.coord = c; refreshPick(); }).catch(() => {});
// 步骤的总结写好了，正看着的就是它：重新取一次
T.event.listen('step-notes', ({payload: id}) => { if (S.sel === id) refreshDetail(); });
T.event.listen('tasks-changed', () => {
  lastOverview = ''; refreshOverview();
  const c = S.detail?.conversation; if (c) loadThreads(c.parent ?? c.id, true);
});
invoke('local_catalog').then(c => { S.catalog = normCatalog(c); renderSettings(); }).catch(e => toast(_t('读取角色和技能失败：') + e));
invoke('workspace_root').then(r => { S.root = r; updateWhere(); }).catch(() => {});
invoke('home_dir').then(h => { S.home = h; }).catch(() => {});
invoke('get_compact_at').then(v => { S.compactAt = v ?? null; }).catch(() => {});
refreshOverview().then(() => {
  renderBody();
  invoke('ui_ready', {projects: S.overview?.projects.length ?? 0, conversations: S.overview?.conversations.length ?? 0});
});

// ---------- 两条竖分割线可以拖：项目栏、任务栏的宽度，记在本机 ----------
(() => {
  const app = $('#app');
  const put = (k, v) => app.style.setProperty('--' + k, v + 'px');
  try { const w = JSON.parse(localStorage.getItem('col-widths') || '{}'); if (w.rail) put('rail', w.rail); if (w.items) put('items', w.items); } catch {}
  for (const k of ['rail', 'items']) {
    const g = Object.assign(document.createElement('div'), {className: 'colgrip ' + k, title: _t('拖动调宽度，双击恢复')});
    app.append(g);
    g.addEventListener('dblclick', () => { app.style.removeProperty('--' + k); save(); place(); });
    g.addEventListener('pointerdown', e => {
      if (k === 'rail' && document.body.classList.contains('rail-min')) return;
      e.preventDefault(); g.setPointerCapture(e.pointerId);
      const start = e.clientX, from = (k === 'rail' ? $('#rail') : $('#items')).getBoundingClientRect().width;
      const [min, max] = k === 'rail' ? [160, 420] : [260, 640];
      document.body.classList.add('col-dragging');
      const move = ev => { put(k, Math.round(Math.min(max, Math.max(min, from + ev.clientX - start)))); place(); };
      const up = () => { g.removeEventListener('pointermove', move); g.removeEventListener('pointerup', up); document.body.classList.remove('col-dragging'); save(); };
      g.addEventListener('pointermove', move); g.addEventListener('pointerup', up);
    });
  }
  function save() {
    const v = k => parseInt(app.style.getPropertyValue('--' + k)) || undefined;
    try { localStorage.setItem('col-widths', JSON.stringify({rail: v('rail'), items: v('items')})); } catch {}
  }
  // 把手跟着两栏的右边沿走
  function place() {
    const r = $('#rail').getBoundingClientRect(), i = $('#items').getBoundingClientRect();
    app.querySelector('.colgrip.rail').style.left = (r.right - 3) + 'px';
    app.querySelector('.colgrip.items').style.left = (i.right - 3) + 'px';
  }
  place(); addEventListener('resize', place);
  new ResizeObserver(place).observe($('#rail')); new ResizeObserver(place).observe($('#items'));
})();


// 模型页「自动更新」开关
document.addEventListener('change', e => {
  const t = e.target.closest?.('[data-cli-auto]');
  if (t) invoke('set_cli_autoupdate', {on: t.checked}).then(() => { S.cliAuto = t.checked; toast(t.checked ? _t('自动更新开了：每 6 小时检查一次') : _t('自动更新关了，要升级就点「检查更新」')); });
});

// ---------- 选中一段话：选区留着（照常 ⌘C 复制），末尾冒个「引用」小按钮，点它或 ⌘L 放进下面的输入框 ----------
{
  const hide = () => $('#qbox')?.remove();
  const quoted = t => `『${t.replace(/\s+\n/g, '\n').trim()}』 `;
  const picked = () => {
    const sel = window.getSelection(), text = sel?.toString().trim() ?? '';
    if (!S.detail?.conversation?.id || !text || text.length < 2 || text.length > 4000 || !sel.rangeCount) return null;
    const r = sel.getRangeAt(0), host = r.commonAncestorContainer.nodeType === 1 ? r.commonAncestorContainer : r.commonAncestorContainer.parentElement;
    return host?.closest?.('#msgs .msg') ? {text, r} : null;
  };
  const put = text => {
    const rb = $('#reply'), id = S.detail?.conversation?.id; hide(); if (!rb || !id) return;
    const q = quoted(text);
    rb.value = rb.value ? `${rb.value.replace(/\s*$/, '')}\n${q}` : q; saveDraft(id, rb.value); autoGrow(rb); syncSendBtn(); syncQuick();
    window.syncTokens?.(rb);
    rb.focus(); rb.setSelectionRange(rb.value.length, rb.value.length);
    toast(_t('放进输入框了'));
  };
  document.addEventListener('mouseup', e => {
    if (e.target.closest('#qbox')) return;
    setTimeout(() => {
      const p = picked(); hide(); if (!p) return;
      const rects = [...p.r.getClientRects()].filter(x => x.width), last = rects[rects.length - 1] ?? p.r.getBoundingClientRect();
      const box = Object.assign(document.createElement('button'), {id: 'qbox', type: 'button'});
      box.innerHTML = `${_t('引用')}<kbd>⌘L</kbd>`;
      box.dataset.tip = _t('放进下面的输入框');
      document.body.append(box);
      // 贴在选中那段最后一行的右上方：不挡字，也不跟划词翻译这类贴在下面的工具条叠在一起
      const w = box.offsetWidth, h = box.offsetHeight;
      box.style.left = Math.max(8, Math.min(last.right + 6, innerWidth - w - 8)) + 'px';
      box.style.top = Math.max(8, last.top - h - 4) + 'px';
      box.addEventListener('mousedown', ev => ev.preventDefault()); // 点按钮不清掉选区
      box.onclick = () => put(p.text);
    }, 0);
  });
  document.addEventListener('mousedown', e => { if (!e.target.closest('#qbox')) hide(); });
  document.addEventListener('keydown', e => {
    if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'l') {
      const p = picked(); if (!p) return;
      e.preventDefault(); e.stopPropagation(); put(p.text);
    }
  }, true);
  $('#body')?.addEventListener('scroll', hide, {passive: true});
}

// ---------- 输入框里的「[图1]」：看着是一块（背后垫一层画出底色），删的时候整块删，附件跟着删 ----------
{
  const TOKEN = /\[(?:图|视频|文件|Image|Video|File)\s*\d+\]|@{1,2}「[^」\n]{1,60}」/g;
  const hasToken = v => /\[(?:图|视频|文件|Image|Video|File)\s*\d+\]|@{1,2}「[^」\n]{1,60}」/.test(v);
  // 垫层记在输入框自己身上，不靠「紧挨在前面」去找：别的东西插到中间时，旧层会被丢下、带着旧色块一直留在空输入框上
  const layerOf = ta => {
    let l = ta._tokhl;
    if (!l?.isConnected || l.nextElementSibling !== ta) { l?.remove(); l = ta._tokhl = Object.assign(document.createElement('div'), {className: 'tokhl'}); ta.before(l); ta.parentElement.classList.add('has-tokhl'); }
    return l;
  };
  window.syncTokens = ta => {
    if (!ta) return;
    if (!hasToken(ta.value)) { ta.classList.remove('tok-on'); if (ta._tokhl) ta._tokhl.innerHTML = ''; return; }
    const l = layerOf(ta), cs = getComputedStyle(ta);
    for (const k of ['font', 'letterSpacing', 'lineHeight', 'padding', 'borderWidth', 'boxSizing', 'whiteSpace', 'wordBreak', 'overflowWrap', 'tabSize']) l.style[k] = cs[k];
    l.style.width = ta.offsetWidth + 'px'; l.style.height = ta.offsetHeight + 'px';
    l.style.top = ta.offsetTop + 'px'; l.style.left = ta.offsetLeft + 'px';
    l.innerHTML = esc(ta.value).replace(TOKEN, m => `<mark>${m}</mark>`) + '\n';
    l.scrollTop = ta.scrollTop;
    ta.classList.add('tok-on');
  };
  const ids = t => ['reply', 'prompt', 'sub-say'].includes(t?.id);
  document.addEventListener('input', e => { if (ids(e.target)) syncTokens(e.target); });
  document.addEventListener('scroll', e => { if (ids(e.target) && e.target._tokhl) e.target._tokhl.scrollTop = e.target.scrollTop; }, true);
  addEventListener('resize', () => { for (const t of tokBoxes()) syncTokens(t); });
  // 发出去、换任务时代码直接改了输入框（不触发 input）：对不上就重画
  setInterval(() => { for (const ta of tokBoxes()) { const l = ta._tokhl?.isConnected ? ta._tokhl : null; const shown = l ? l.textContent.slice(0, -1) : ''; const moved = !!l && (l.nextElementSibling !== ta || l.style.top !== ta.offsetTop + 'px' || l.style.left !== ta.offsetLeft + 'px' || l.style.width !== ta.offsetWidth + 'px' || l.style.height !== ta.offsetHeight + 'px'); if ((shown || ta.classList.contains('tok-on') || hasToken(ta.value)) && (shown !== ta.value || moved)) syncTokens(ta); } }, 150);
  // 退格紧挨着一块、或 Delete 紧挨着一块：整块删掉，对应的附件也拿掉
  document.addEventListener('keydown', e => {
    const ta = e.target;
    if (!ids(ta) || (e.key !== 'Backspace' && e.key !== 'Delete') || composing(e) || ta.selectionStart !== ta.selectionEnd) return;
    const v = ta.value, at = ta.selectionStart;
    let hit = null;
    for (const m of v.matchAll(TOKEN)) {
      const s = m.index, end = s + m[0].length;
      if ((e.key === 'Backspace' && at > s && at <= end) || (e.key === 'Delete' && at >= s && at < end)) { hit = [s, end, m[0]]; break; }
    }
    if (!hit) return;
    e.preventDefault();
    ta.value = v.slice(0, hit[0]) + v.slice(hit[1]);
    ta.setSelectionRange(hit[0], hit[0]);
    const list = S.atts[attKey()], i = list?.findIndex(a => a.tag === hit[2]) ?? -1;
    if (i >= 0) { list.splice(i, 1); renderAtts(); }
    ta.dispatchEvent(new Event('input', {bubbles: true}));
  });
}



// 命令后面的「!」：用 ! 在当前任务的终端里跑（Claude Code / Gemini / Codex 都认行首的 !），跑出来的东西它自己看得到
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-bang]'); if (!b) return;
  e.preventDefault(); e.stopPropagation();
  const id = S.detail?.conversation?.id; if (!id) return;
  sendReply(id, '!' + b.dataset.bang);
  toast(_t('在它的终端里跑了：') + b.dataset.bang.slice(0, 60));
}, true);

// 抽屉里开 / 收任务自己的 AI CLI 窗口：shell 那栏的「Claude Code」按钮打开；那个窗口的 ✕ 只收起它，shell 还在
document.addEventListener('click', e => {
  const p = projectOf(S.project); if (!p) return;
  if (e.target.closest?.('#dcli')) { e.preventDefault(); if (drawerTask()) setCliShown(drawerTask().id, true); mountDrawer(p); return; }
  const x = e.target.closest?.('#dxa');
  if (x && showShellPane(p)) { e.preventDefault(); e.stopPropagation(); if (drawerTask()) setCliShown(drawerTask().id, false); mountDrawer(p, false, true); }
}, true);


// ---------- 语音输入（照 Typeless 的样子）：按住右 ⌘ 说话、松开结束；或者点麦克风开始、再点结束；Esc 不要了。右 ⌥ 留给 Typeless ----------
// 说的时候输入框上面浮一个胶囊：跟着声音跳的波形 + 说到现在的字。说完先把原话放进光标处，再用这一家最便宜的模型去口癖、改错字、补标点，换上整理好的
ICONS.download ??= '<path d="M12 15V3" /> <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" /> <path d="m7 10 5 5 5-5" />';
ICONS.mic ??= '<path d="M12 19v3" /> <path d="M19 10v2a7 7 0 0 1-14 0v-2" /> <rect x="9" y="2" width="6" height="13" rx="3" />';
{
  // 语音直接接管输入框：说的字实时写进去，最便宜的模型整理全文、听指令、判断发不发。
  // 什么时候读、什么时候发都在 voice-core.js（能拿录音直接测）；这里管页面：框里的字、胶囊、你随时插手
  let rec = null;
  let writing = false;
  const BARS = 18;
  // 在接待页就写进接待的输入框，别的地方写进任务的
  const ta = () => subTa() ?? $('#rc-say') ?? $('#reply');
  // 这次说话写进的是开始时那个框：中途开关抽屉，不会写到另一个框里去
  const boxOf = r => r.key ? (subTa()?.dataset.key === r.key ? subTa() : null) : $('#rc-say') ?? $('#reply');
  // 代码改了框里的字：高度、发送按钮、草稿跟着变
  const grew = t => { if (t.id === 'sub-say') t.dispatchEvent(new Event('input')); else { autoGrow(t); syncSendBtn(); syncQuick(); } };
  const keepDraft = (t, id) => { if (t.id === 'rc-say') rcSay[rcKey(id)] = t.value; else if (t.id !== 'sub-say') saveDraft(id, t.value); };   // 子代理的框：oninput 里已经记了草稿
  const cap = () => {
    let c = $('#voicecap');
    if (!c) {
      c = Object.assign(document.createElement('div'), {id: 'voicecap'});
      c.innerHTML = `<span class="vdot"></span><span class="vwave">${'<i></i>'.repeat(BARS)}</span><span class="vtext"></span><span class="vhint"></span>`;
      document.body.append(c);
    }
    const rb = (rec ? boxOf(rec) : ta())?.closest('.composer')?.getBoundingClientRect();
    if (rb) { c.style.left = (rb.left + rb.width / 2) + 'px'; c.style.bottom = (innerHeight - rb.top + 10) + 'px'; }
    return c;
  };
  const hint = t => { const h = $('#voicecap .vhint'); if (h) h.textContent = t; };
  const defaultHint = () => rec?.hold ? _t('松开结束 · 点输入框接着改') : _t('再点一下结束 · 点输入框接着改');
  const paint = st => {
    for (const b of document.querySelectorAll('.micbtn[data-mic]')) { b.classList.toggle('on', st === 'on'); b.classList.toggle('fixing', st === 'fixing'); }
    if (!st) return $('#voicecap')?.remove();
    const c = cap(); c.className = st;
    hint(st === 'fixing' ? _t('在整理…') : defaultHint());
  };
  const wave = v => {
    const w = $('#voicecap .vwave'); if (!w) return;
    for (let i = 0; i < w.children.length; i++) {
      const shape = 1 - Math.abs(i - (w.children.length - 1) / 2) / w.children.length * 1.4;
      w.children[i].style.height = Math.max(3, Math.round(4 + v * 22 * shape * (0.6 + Math.random() * 0.4))) + 'px';
    }
  };
  // 胶囊上一直写着它现在在干嘛：不用猜它听完没有、会不会发
  const TIP = {
    listening: () => defaultHint(),
    judging: () => _t('在看你说完没有…'),
    wait: () => _t('还没说完？接着说；要发就说「发了」或按回车'),
    ring: () => _t('说完了？转完一圈就发 · 接着说或点一下就不发'),
    failed: () => _t('没整理成，字留着，你自己看一下再发'),
  };
  function render(r, mid) {
    const t = boxOf(r); if (!t || r.edited || S.detail?.conversation?.id !== r.id) return;
    writing = true;
    if (t.id === 'reply') { if (mid) S.voiced[r.id] = true; else if (!r.had) delete S.voiced[r.id]; }
    t.value = r.before + mid + r.after;
    const at = (r.before + mid).length; t.setSelectionRange(at, at);
    grew(t);
    writing = false;
  }
  // 屏幕上带说明的按钮都能说：开面板、换模型、看用量…；会删东西、停东西的要自己点
  const DOS = '#rail [data-tip], #resume .composer [data-tip], header [data-tip], [data-pop][data-tip]';
  const RISK = /删|移除|归档|退出|清空|重置|停|打断|关掉|发送|语音|说话|同意|批准|remove|delete|archive|quit|clear|reset|stop|send|voice|approve/i;
  const doable = () => [...document.querySelectorAll(DOS)].filter(b => b.offsetParent && !b.matches('[data-quick],[data-sug],#micbtn,#sendbtn,#stopbtn') && b.dataset.tip.length <= 30 && !RISK.test(b.dataset.tip + (b.dataset.tipSub ?? '')));
  S.vox = {doable, busy: () => !!rec};   // 语音模式也用
  const BTNS = '#todocard button, #menucard button, #qprompts button, .aopt';
  const labelOf = b => b.textContent.replace(/\s+/g, ' ').trim();
  const visible = () => [...document.querySelectorAll(BTNS)].filter(b => b.offsetParent);
  function screen(r) {
    const btns = visible().map(labelOf).filter(t => t && t.length <= 40);
    const tasks = (S.overview?.conversations ?? []).filter(c => !c.parent && !c.archived && c.id !== r.id).sort((a, b) => (b.project === S.project) - (a.project === S.project) || b.last_at - a.last_at).map(c => niceTitle(c.title)).slice(0, 30);
    const msgs = (S.detail?.conversation?.id === r.id ? S.detail.messages ?? [] : []).filter(m => m.role === 'user' || m.role === 'assistant').slice(-4);
    return {
      title: niceTitle(convOf(r.id)?.title ?? ''),
      recent: msgs.map(m => `- ${m.role === 'user' ? 'user' : 'assistant'}: ${m.text.slice(-600)}`).join('\n'),
      capabilities: {interrupt: !!$('#stopbtn:not([hidden])'), terminal: true, buttons: [...new Set(btns)].map(b => ({id: b, label: b})), tasks: tasks.map(t => ({id: t, name: t})), actions: [...new Set(doable().map(b => b.dataset.tip))].slice(0, 40).map(t => ({id: t})), people: !!S.bridge},
      before: r.before, after: r.after,
    };
  }
  function ring(on, ms = 2000) {
    $('#voicecap .vring')?.remove(); $('#voicecap')?.classList.toggle('arming', on);
    if (on) $('#voicecap')?.insertAdjacentHTML('afterbegin', `<svg class="vring" style="--ring:${ms}ms" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" class="bg"/><circle cx="12" cy="12" r="10" class="fg"/></svg>`);
  }
  function sendNow(r) {
    const t = boxOf(r); if (!t || r.edited || S.detail?.conversation?.id !== r.id) return;
    if (!t.value.trim()) return toast(_t('输入框是空的，没东西可发'));
    stopAsr(r); r.sending = true; pickBox(null);
    keepDraft(t, r.id);
    if (t.id === 'rc-say') return rcSend(r.id);
    (t.id === 'sub-say' ? t.closest('.composer').querySelector('[data-sub-send]') : $('#sendbtn'))?.click(); toast(_t('发了'));
  }

  // ---- 指令 ----
  function act(r, a) {
    const t = ta();
    switch (a.do) {
      case 'interrupt': { const b = $('#stopbtn:not([hidden])'); if (b) { b.click(); toast(_t('打断了')); } else toast(_t('它现在没在干活')); break; }
      case 'clear': r.core.clear(); toast(_t('清掉了')); break;
      case 'undo': { const parts = r.core.shown().split(/(?<=[。？！?!])/).filter(x => x.trim()); parts.pop(); r.core.setText(parts.join('')); break; }
      case 'cancel': cancel(); break;
      case 'click': {
        const b = visible().find(x => labelOf(x) === a.id);
        if (b) { stopAsr(r); b.click(); toast(`${_t('点了')}「${a.id.slice(0, 20)}」`); end(r); } else toast(`${_t('屏幕上没找到')}「${(a.id ?? '').slice(0, 20)}」`);
        break;
      }
      case 'mention': r.core.setText(r.core.shown() + `@「${a.id}」${a.text ?? ''}`); break;
      case 'run': {
        const b = doable().find(x => x.dataset.tip === a.id);
        if (b) { stopAsr(r); r.dropped = true; restore(r); end(r); setTimeout(() => b.click(), 0); } else toast(`${_t('屏幕上没找到')}「${(a.id ?? '').slice(0, 20)}」`);
        break;
      }
      case 'new': stopAsr(r); r.dropped = true; restore(r); end(r); newTask(); setTimeout(() => { const p = $('#prompt'); if (p && a.text) { p.value = a.text; p.dispatchEvent(new Event('input', {bubbles: true})); p.focus(); } }, 150); break;
      case 'open': { const c = (S.overview?.conversations ?? []).find(x => niceTitle(x.title) === a.id || x.title === a.id); if (c) { stopAsr(r); end(r); open(c.id); } else toast(`${_t('没找到任务')}「${a.id ?? ''}」`); break; }
      case 'terminal': toggleDrawer(true); break;
    }
  }

  // ---- 开始 / 结束 ----
  async function start(hold) {
    const t = ta(), id = S.detail?.conversation?.id; if (!t || !id || rec) return;
    const s0 = t.selectionStart ?? t.value.length, e0 = t.selectionEnd ?? s0;
    const pad = s0 > 0 && !/\s$/.test(t.value.slice(0, s0)) ? ' ' : '';
    const r = rec = {id, key: t.dataset.key, hold, before: t.value.slice(0, s0) + pad, after: t.value.slice(e0), orig: t.value, had: !!S.voiced[id]};
    r.core = new VoiceCore({
      show: mid => render(r, mid),
      read: async x => { const v = await invoke('asr_read', {id, text: x.text, ctx: {...screen(r), ...x}}); if (v?.to) people(r, v.to); else if (v) pickBox(null); return v; },
      live: x => invoke('asr_live', x),
      canSend: () => !!boxOf(r)?.value.trim(),
      ring, status: st => { if (rec === r) hint(TIP[st]()); if (st === 'failed') toast(TIP.failed()); },
      act: a => act(r, a), send: () => sendNow(r), end: () => end(r),
    });
    dispatchEvent(new CustomEvent('dictate', {detail: true}));
    paint('on'); wave(0);
    r.up = invoke('asr_start', {id});
    try { await r.up; } catch (e) { if (rec !== r) return; rec = null; paint(); toast(String(e)); dispatchEvent(new CustomEvent('dictate', {detail: false})); }
  }
  // 点了马上又结束：等它起来了再叫停，不然停了个空、它自己一直录
  const afterUp = (r, cmd) => Promise.resolve(r.up).catch(() => {}).then(() => { if (!rec || rec === r) return invoke(cmd); }).catch(() => {});
  function stopAsr(r) { if (!r.asrDone) { r.asrDone = true; afterUp(r, 'asr_stop'); } }
  // 这次说话彻底结束：收起胶囊、换个干净的模型会话备着
  function end(r) {
    if (r.ended) return; r.ended = true;
    r.core.end(); stopAsr(r);
    const t = boxOf(r); if (t && !r.sending && !r.dropped && S.detail?.conversation?.id === r.id) keepDraft(t, r.id);
    if (rec === r) { rec = null; paint(); }
    invoke('asr_session_end').catch(() => {});
    dispatchEvent(new CustomEvent('dictate', {detail: false}));
  }
  // 你点了麦克风 / 松开右 ⌘：说完了，最后读一次；它判断说完了就转圈，说了发就发
  function stop() { if (rec && !rec.core.done) { stopAsr(rec); paint('fixing'); } }
  function restore(r) { if (!r.had) delete S.voiced[r.id]; const t = boxOf(r); if (t && S.detail?.conversation?.id === r.id) { writing = true; t.value = r.orig; grew(t); keepDraft(t, r.id); writing = false; } }
  // 说给谁发：确定是谁就直接换成真名；好几个、或者只是读音像的，列出来点一个
  function people(r, to) {
    const bad = to.find(x => !x.name);
    if (!bad) return pickBox(null);
    pickBox(bad.options?.length ? {id: r.id, said: bad.said, list: bad.options} : {id: r.id, said: bad.said, list: []});
  }
  function pickBox(p) {
    $('#whopick')?.remove(); if (!p) return;
    const box = Object.assign(document.createElement('div'), {id: 'whopick', className: 'whopick'});
    box.innerHTML = p.list.length ? `<span>${_t('发给哪一位？')}</span>${p.list.map(n => `<button type="button" data-who="${esc(n)}">${esc(n)}</button>`).join('')}` : `<span>${_t('通讯录里没找到')}「${esc(p.said)}」</span>`;
    ta()?.closest('.composer')?.prepend(box);
    box.addEventListener('mousedown', e => {
      const b = e.target.closest('[data-who]'); if (!b) return; e.preventDefault(); e.stopPropagation();
      const t = ta(); if (!t || S.detail?.conversation?.id !== p.id) return pickBox(null);
      const v = t.value.replace(`@@「${p.said}」`, `@@「${b.dataset.who}」`);
      if (rec) takeOver();
      t.value = v; keepDraft(t, p.id); grew(t); t.focus(); pickBox(null);
    });
  }
  document.addEventListener('input', e => { if (!writing && ['reply', 'rc-say', 'sub-say'].includes(e.target.id)) pickBox(null); });
  // Esc / 「算了」：不要这次说的，输入框回到开始前
  function cancel() {
    const r = rec; if (!r) return;
    r.dropped = r.asrDone = true; afterUp(r, 'asr_cancel');
    restore(r); end(r);
  }
  // 你在输入框里点了 / 打字了：停止听写，字留着，之后整理好的不再动它
  function takeOver() {
    const r = rec; if (!r) return;
    r.edited = true; end(r);
  }
  T.event.listen('asr', ({payload: p}) => {
    const r = rec; if (!r) return;
    if (p.error) { toast(p.error); return end(r); }
    if (p.level != null) wave(p.level);
    if (p.voice != null) r.core.voice(p.voice);
    if (p.also != null) r.core.also(p.also);
    if (p.partial != null) r.core.text(p.partial);
    if (p.final != null) r.core.finish(p.final);
    if (p.end) r.core.finish(null);
  });
  setInterval(() => { const r = rec; if (!r) return; if (S.detail?.conversation?.id !== r.id || !boxOf(r)) return cancel(); r.core.tick(); }, 100);

  // 你接手：在输入框里点、打字（输入法开始拼字也算）；转圈时点哪儿、按什么键都不发
  document.addEventListener('mousedown', e => { if (!rec) return; if (rec.core.ringAt) rec.core.hold(); if (e.target.closest?.('#voicecap')) return; if (e.target.closest?.('#reply, #rc-say, #sub-say')) takeOver(); }, true);
  document.addEventListener('input', e => { if (!writing && rec && ['reply', 'rc-say', 'sub-say'].includes(e.target.id)) takeOver(); }, true);
  document.addEventListener('compositionstart', e => { if (rec && ['reply', 'rc-say', 'sub-say'].includes(e.target.id)) takeOver(); }, true);
  document.addEventListener('click', e => {
    if (!e.target.closest?.('[data-mic]')) return;
    e.preventDefault();
    if (rec && !rec.core.done) stop(); else if (!rec) start(false);
  });
  // 你自己点了发送：这次说话结束（之后整理好的不会再发一次）
  document.addEventListener('click', e => { if (rec && e.target.closest?.('#sendbtn, [data-rc-send], [data-sub-send]') && !writing) { if (!rec.sending) { rec.edited = true; end(rec); } } }, true);
  // 按住右 ⌘ 超过 0.3 秒才开始；中间按了别的键（⌘C 这种组合键）就不算
  let holdTimer = null;
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && rec) { e.preventDefault(); e.stopPropagation(); cancel(); return; }
    if (e.code === 'MetaRight' && !e.repeat && !rec && S.detail?.conversation?.id && ta()) { clearTimeout(holdTimer); holdTimer = setTimeout(() => { holdTimer = null; start(true); }, 300); return; }
    if (holdTimer) { clearTimeout(holdTimer); holdTimer = null; }
    if (rec && !['Meta', 'Shift', 'Control', 'Alt', 'CapsLock'].includes(e.key)) takeOver();
  }, true);
  document.addEventListener('keyup', e => {
    if (e.code !== 'MetaRight') return;
    if (holdTimer) { clearTimeout(holdTimer); holdTimer = null; return; }
    if (rec?.hold) stop();
  }, true);
  addEventListener('blur', () => { clearTimeout(holdTimer); holdTimer = null; if (rec?.hold) stop(); });
}

// ---------- 接待子任务：主任务下面一个「接待」子任务。消息桥把别人的消息分过来，每批起独立进程处理、以机器人身份回复；这一页像普通对话一样看经过、定事情、发消息 ----------
const RECEPT_ROLE = '接待';
S.newRecept ??= {on: false, name: '', bot: ''};
S.bridge = null;   // 本机装了消息桥才有：{name, reception}；没有就不显示 @@ 找人；接待的入口一直在，点开说明怎么接上
const loadBridge = () => invoke('bridge_info').then(v => {
  S.bridge = v; S.bridgeSeen = true; if (v) loadRcBots();   // 查过了才知道是没装，免得刚打开闪一下
  const c = S.detail?.conversation;
  if (c && $('#rcpill')) setHtml($('#rcpill'), taskReceptPill(c));
  if ($('#rcpick')) setHtml($('#rcpick'), v ? receptPill() : rcSetupPill(''));
  if (v && S.pop?.kind === 'guide') renderPop();
}).catch(() => {});
loadBridge();
addEventListener('focus', () => { if (!S.bridge) loadBridge(); });   // 刚在终端装好消息桥，切回来就有，不用重开
// 还没装消息桥：图标照样在，点开就是安装和完整说明
function rcSetupPill(id) { return !S.bridgeSeen ? '' : `<button class="mpill kid" data-rc-setup="${id}" data-tip="${_t('接待：别人发给机器人的消息，由这个任务查完替你回复。这台电脑还没接上，点开看怎么接')}">${icon('headset')}<span class="pre">${_t('接待：')}</span><span class="val">${_t('还没接上')}</span></button>`; }
const RC_INSTALL = 'curl -fsSL https://uno.iauroramob.com/bot-relay/install.sh | sh', RC_LOGIN = '~/.local/bin/uno-relay login';
// 上面是这台电脑的安装（命令直接在这里运行），下面是 Uno 上那份完整说明
function rcSetup(main) {
  modal(`<h3>${_t('接入飞书机器人')}</h3>
    <div class="rcs"><p id="rcs-st">${_t('正在检查这台电脑…')}</p>
      <div class="rcs-cmd" hidden><code id="rcs-cmd"></code><button class="icon-btn" id="rcs-copy" data-tip="${_t('复制')}">${icon('copy')}</button><button class="primary sm" id="rcs-go">${icon('play')}${_t('运行')}</button></div>
      <div id="rcs-term" hidden></div></div>
    <div class="rcs-page"><div class="empty">${_t('正在打开说明…')}</div></div>
    <div class="foot"><button class="ghost" data-close-modal>${_t('关闭')}</button><button class="primary" id="rcs-next" disabled>${_t('下一步')}</button></div>`);
  const box = $('#modal .rcs'), row = box.querySelector('.rcs-cmd'), page = $('#modal .rcs-page'), go = $('#rcs-go'), here = () => box.isConnected;
  let sid = null, cmd = RC_INSTALL;
  const guide = () => invoke('bridge_guide').then(p => {
    if (here()) page.innerHTML = `<iframe class="htmlframe" sandbox="allow-scripts allow-popups allow-modals" src="${esc(`adefile://localhost${encodeURI(p)}#setup`)}"></iframe>`;
  }).catch(err => {
    if (!here()) return;
    page.innerHTML = `<div class="empty">${esc(String(err))}<button class="ghost sm">${_t('重试')}</button></div>`;
    page.querySelector('button').onclick = guide;
  });
  guide();
  $('#rcs-copy').onclick = () => copy(cmd);
  go.onclick = async () => {
    go.disabled = true;
    try {
      const first = !sid;
      sid = await invoke('open_shell', {project: S.home, n: 99});
      if (!here()) return invoke('close_shell', {id: sid}).catch(() => {});
      $('#rcs-term').hidden = false;
      if (first) mountTerm(sid, $('#rcs-term'));
      // 终端刚开要等它准备好再输
      setTimeout(() => invoke('pty_write', {id: sid, data: cmd + '\r'}).catch(err => toast(String(err), true)), first ? 1200 : 0);
    } catch (err) { toast(_t('打不开终端：') + err, true); }
    setTimeout(() => { go.disabled = false; }, 3000);   // 没成可以再跑一次
  };
  $('#rcs-next').onclick = () => { if (main && convOf(main)) return receptDialog(main, false); closeModal(); if ($('#rcpick')) receptDialog('', true); else toast(_t('接上了：打开一个任务，点输入框下面的耳机图标开始接待')); };
  // 装没装、登没登录、有没有机器人：隔几秒看一次，屏幕跟着变
  const show = (text, run, bad = false) => {
    $('#rcs-st').textContent = text; $('#rcs-st').classList.toggle('bad', bad);
    row.hidden = !run; if (run) $('#rcs-cmd').textContent = cmd = run;
    $('#rcs-next').disabled = !!run || !rcBots?.length;
  };
  const look = async () => {
    if (here()) await loadBridge();
    const bots = here() && S.bridge ? await invoke('reception_bots').catch(() => []) : [];
    // 没查到机器人：问一句找人，能分清是没登录好还是真没有
    const why = here() && S.bridge && !bots.length ? await invoke('bridge_people', {q: 'a'}).then(() => '', String) : '';
    if (!here()) { if (sid) { terms.get(sid)?.term.dispose(); terms.delete(sid); invoke('close_shell', {id: sid}).catch(() => {}); } return; }
    if (S.bridge) rcBots = bots;
    if (!S.bridge) show(_t('这台电脑还没有安装接入工具（说明的第 4 步）。点击「运行」即可安装，终端提示粘贴 Key 时，粘贴后按回车，屏幕上不显示内容是正常的。'), RC_INSTALL);
    else if (why) show(_t('接入工具已安装，但没有连上：') + why + _t('。如果是 Key 的问题，点击「运行」重新登录。'), RC_LOGIN, true);
    else if (!bots.length) show(_t('接入工具已安装并登录，你名下还没有机器人。按下面第 1 至 3 步申请，完成后这里会自动更新。'));
    else show(_t('这台电脑已接好，可用的机器人：') + bots.join('、') + _t('。点击「下一步」开始接待。'));
    setTimeout(look, bots.length ? 15_000 : S.bridge ? 8000 : 4000);
  };
  look();
}
// 嵌在页面里的 HTML（报告、说明）点了网页链接：用浏览器打开
addEventListener('message', e => {
  if (e.data?.ade !== 'open' || !/^https?:\/\//.test(e.data.url)) return;
  if ([...document.querySelectorAll('iframe.htmlframe')].some(f => f.contentWindow === e.source)) invoke('open_link', {url: e.data.url}).catch(err => toast(String(err), true));
});
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-rc-setup]'); if (!b) return;
  document.querySelector('.menu')?.remove(); closePop(); rcSetup(b.dataset.rcSetup);
});
// 消息桥自带的说明页：怎么申请机器人、配权限
const rcGuide = main => `<button class="link rc-guide" data-rc-setup="${esc(main ?? '')}">${_t('怎么申请机器人、配权限')}</button>`;
// 每一项是什么意思：桥可以给更具体的（tips），没给就用通用的
const rcTip = k => (LANG !== 'en' && S.bridge?.tips?.[k]) || {
  name: _t('给你自己看的，显示在任务列表里。不改也行'),
  bot: _t('别人找的就是它。同一个机器人可以接到好几个任务，消息会自动分'),
  duty: _t('消息按这句话分到各个任务，写得越具体分得越准。比如：风控规则、拦截记录'),
}[k];
const rcNoBot = () => rcBots && !rcBots.length ? `${esc((LANG !== 'en' && S.bridge?.tips?.nobot) || _t('还没有能用的机器人，照下面的说明申请一个'))}` : '';
const rcDefault = () => S.bridge?.reception || _t('接待');
function receptPill() {
  const r = S.newRecept;
  return `<button class="mpill kid ${r.on ? 'on' : ''}" data-recept-new data-tip="${_t('建任务时顺手开一个接待子任务：机器人分到这个任务的消息由它处理、替你回复')}">${icon('headset')}<span class="pre">${_t('接待：')}</span><span class="val">${r.on ? esc(r.name || rcDefault()) : _t('不开')}</span></button>`;
}
// 机器人列表：打开 ADE 时就取好记住
let rcBots = null; try { rcBots = JSON.parse(localStorage.getItem('rcBots')); } catch {}
const loadRcBots = () => invoke('reception_bots').then(l => { if (l.length || !rcBots) { rcBots = l; try { localStorage.setItem('rcBots', JSON.stringify(l)); } catch {} } return rcBots; }).catch(() => rcBots ?? []);
const rcBotOpts = pick => rcBots?.length ? rcBots.map((b, i) => `<option ${b === pick || (!rcBots.includes(pick) && !i) ? 'selected' : ''}>${esc(b)}</option>`).join('') : `<option value="">${rcBots ? _t('没有能用的机器人') : _t('正在查有哪些机器人…')}</option>`;
async function receptDialog(main, forNew) {
  // 先用记住的列表马上弹出来，最新的在后面更新（问一次要一两秒）
  const fresh = loadRcBots();
  const c = main && convOf(main);
  modal(`<h3>${forNew ? _t('建任务时开一个接待') : _t('加一个接待')}</h3>
    <div class="pop-note">${`${esc(S.bridge?.name ?? '')} ${_t('收到、分到这个任务的消息，每一批由一个独立的处理进程查代码、查日志后替你回复。它会读这个项目；别人要改东西、往外发，按消息渠道那边的规则找你批。')}`}</div>
    <label class="fl"><span class="flh">${_t('名字')}${qm(rcTip('name'))}</span><input id="rc-name" value="${esc((forNew ? S.newRecept.name : '') || rcDefault())}"></label>
    <label class="fl"><span class="flh">${_t('机器人')}${qm(rcTip('bot'))}</span><select id="rc-bot">${rcBotOpts(forNew ? S.newRecept.bot : '')}</select></label>
    <div class="rc-nobot" id="rc-nobot">${rcNoBot()}</div>
    ${rcGuide(main)}
    ${forNew ? '' : `<label class="fl"><span class="flh">${_t('负责什么（按这个分派消息）')}${qm(rcTip('duty'))}</span><input id="rc-duty" value="${esc(c?.title ?? '')}"></label>`}
    <div class="foot">${forNew ? `<button class="ghost" data-rc-off>${_t('不开')}</button>` : ''}<button class="ghost" data-close-modal>${_t('取消')}</button><button class="primary" data-rc-ok>${forNew ? _t('好') : _t('开始接待')}</button></div>`);
  const sel = $('#rc-bot'), had = JSON.stringify(rcBots);
  fresh.then(() => { if (sel.isConnected && JSON.stringify(rcBots) !== had) { sel.innerHTML = rcBotOpts(sel.value); $('#rc-nobot').innerHTML = rcNoBot(); } });
  $('#modal [data-rc-ok]').onclick = async e => {
    const name = $('#rc-name').value.trim() || rcDefault(), bot = $('#rc-bot').value;
    if (!bot && rcBots) return toast(_t('先选一个机器人'));   // 还没查完就点了：用默认的那个
    if (forNew) { S.newRecept = {on: true, name, bot}; closeModal(); setHtml($('#rcpick'), receptPill()); return; }
    const ok = e.currentTarget; ok.disabled = true; ok.textContent = _t('正在接上…');
    try { const r = await invoke('reception_create', {main, name, bot, duty: $('#rc-duty')?.value ?? ''}); loadRcBots(); await refreshOverview(); closeModal(); open(r.sub); toast(_t('开始接待了')); }
    catch (err) { toast(String(err)); ok.disabled = false; ok.textContent = _t('开始接待'); }
  };
  $('#modal [data-rc-off]')?.addEventListener('click', () => { S.newRecept.on = false; closeModal(); setHtml($('#rcpick'), receptPill()); });
}
document.addEventListener('click', e => {
  const a = e.target.closest?.('[data-recept-add]');
  if (a) { document.querySelector('.menu')?.remove(); receptDialog(a.dataset.receptAdd, false); return; }
  if (e.target.closest?.('[data-recept-new]')) { receptDialog(null, true); }
});

const rcFeeds = new Map();   // 每个接待最近一次读到的消息：偶尔没读到时接着用，不把页面清空
let receptTimer = null, rcTarget = null, rcTo = [];
const rcBusy = new Set(), rcGone = new Set(), rcAps = new Map(); // 正在提交的 / 刚批完的 / 眼前这些审批
const rcOpen = new Set(), rcSay = {}, rcWork = new Map(), rcAlive = new Map();
// 它怎么处理这条的：在做时一直摆着最近几步，做完收成一行，点开看
// 一个进程会接着处理几个人的消息：每一步算在当时手上那条头上，别人的不放进来
function rcOwn(x, rows, feed) {
  const same = feed.filter(y => y.handler === x.handler);
  // 当时手上是哪条：最后接手、还没办完的（刚办完几秒内的收尾也算它）
  const cur = t => same.filter(y => y.at <= t && (y.done_at == null || t <= y.done_at + 5000)).sort((p, q) => q.at - p.at)[0];
  let idle = 0;   // 从什么时候起在等新消息
  return rows.filter(r => {
    const named = r.said ? [] : same.filter(y => (r.cmd ?? '').includes(y.id));
    if (!r.said && !named.length && /\bnext --wait\b/.test(r.cmd ?? '')) { idle = r.at; return false; }
    // 等不到新消息，退出前写的总结：几个人的事混在一起，只是给日志看的
    if (r.said && idle && !same.some(y => y.at > idle && y.at <= r.at)) return false;
    if (!r.said) idle = 0;
    return named.length ? named.includes(x) : (cur(r.at) ?? x) === x;
  });
}
function rcWorkHtml(x) {
  if (!x.handler) return '';
  const key = 'w' + x.id, busy = x.state !== 'done', open = rcOpen.has(key), l = rcWork.get(x.id);
  // 连着发的几条是一起处理的：进度只摆在最后那条下面
  if (busy && x.along) return `<div class="rc-n"><span>${_t('和下面那条一起处理')}</span></div>`;
  if (!busy && !open) return `<button class="rcw-h" data-rc-more="${esc(key)}">${icon('right')}${_t('看它怎么处理的')}</button>`;
  const feed = rcFeeds.get(S.sel) ?? [], me = feed.find(y => y.id === x.id) ?? x;
  const rows = rcOwn(me, (l ?? []).flatMap(m => [...(m.text ? [{at: m.at, said: m.text, raw: m.raw}] : []), ...(m.ran ?? [])]).sort((p, q) => p.at - q.at), feed);
  // 同一个进程正忙着后来的那条
  const other = busy && feed.some(y => y.handler === x.handler && y.state !== 'done' && y.at > x.at && y.id !== x.id);
  const n = rows.filter(r => !r.said).length, last = rows.at(-1), wait = x.approvals.some(a => !a.stale), run = last && !last.said && !last.done;
  // 等审批时进程本来就会退出，不算停了
  const dead = busy && !wait && rcAlive.get(x.handler) === false, slow = run && Date.now() - last.at > 60e3;
  const few = busy && !open ? rows.slice(-5) : rows, t = rows.length ? Math.max(...rows.map(r => r.done ?? r.at)) : x.at;
  const head = !busy ? `${icon('down')}${n} ${_t('步')}${x.done_at ? ` · ${dur(x.done_at - x.at)}` : ''}`
    : `${wait || dead || other ? icon('clock') : '<span class="spin"></span>'}<b>${wait ? _t('停下来等你批') : dead ? _t('处理它的进程停了，还没回完') : other ? _t('先在回别的消息，回完接着办') : run ? _t('正在做') : rows.length ? _t('在想下一步') : _t('刚接手，还没动手')}</b><time data-tick="${run ? last.at : t}">${dur(Date.now() - (run ? last.at : t))}</time><span>${n} ${_t('步')}</span>${rows.length > 5 ? icon(open ? 'up' : 'down') : ''}`;
  return `<div class="rcw"><button class="rcw-h" data-rc-more="${esc(key)}">${head}</button>${few.map(r => r.said ? `<div class="rcw-s"${r.raw ? ` data-tip="${esc(_t('原文：') + r.raw.slice(0, 400))}"` : ''}>${esc(r.said)}</div>`
    : `<div class="rcw-r${r.failed ? ' bad' : ''}${!r.done && busy ? ' now' : ''}" data-tip="${esc((r.cmd ?? '').slice(0, 600))}"><i></i><span>${esc(_tb(r.text))}</span><em>${r.done ? dur(Math.max(0, r.done - r.at)) : busy && !dead ? `<time data-tick="${r.at}">${dur(Date.now() - r.at)}</time>` : ''}</em></div>`).join('')}${busy && slow && !wait && !dead && rcAlive.get(x.handler) ? `<div class="rcw-s">${_t('这一步比较久，还在跑，没有卡住')}</div>` : ''}</div>`;
}
// 头像：有照片用照片，没有就用名字最后一个字
const rcAv = (name, img) => img ? `<img class="rc-av" src="${esc(img)}" alt="">` : `<span class="rc-av" style="--h:${[...(name || '?')].reduce((n, ch) => (n * 31 + ch.codePointAt(0)) % 360, 7)}">${esc([...(name || '?')].slice(-1)[0])}</span>`;
const rcPic = name => (S.people ?? []).find(p => p.name === name)?.avatar ?? '';
// 长内容先露几行，点一下展开；到底长不长画完再量（rcFit）
const rcTr = x => x.tr ? `<div class="rc-tr">${esc(x.tr)}</div>` : '';
const rcText = (key, t, cls = '') => {
  const open = rcOpen.has(key);
  return `<div class="rc-tx ${cls} ${open ? 'full' : 'cut'}">${esc(t)}</div><button class="rc-more" data-rc-more="${esc(key)}"${open ? '' : ' hidden'}>${open ? _t('收起') : _t('展开全文')}</button>`;
};
// 真被截断的才给「展开全文」；只多出一两行的直接全露出来，不用多点一下
function rcFit() {
  const els = [...document.querySelectorAll('#rc-feed .rc-tx:not(.full), #apcards .rc-tx:not(.full)')].filter(el => el.offsetParent);
  for (const el of els) el.classList.add('cut');
  const all = els.map(el => [el, el.scrollHeight - el.clientHeight, parseFloat(getComputedStyle(el).lineHeight) || 22]);
  for (const [el, over, line] of all) {
    const fold = over > line * 2.5;
    el.classList.toggle('cut', fold);
    if (el.nextElementSibling?.matches('.rc-more')) el.nextElementSibling.hidden = !fold;
  }
}
addEventListener('resize', rcFit);
// 一个人一个会话、一个群一个会话，跟消息软件里一样。会话 key：p:名字 / g:群 / me（你跟接待说的、主任务发起的）
const rcChat = new Map(), rcChatList = new Map();   // 接待 → 正看着哪个会话 / 有哪些会话
const rcKey = sub => sub + '|' + (rcChat.get(sub) ?? '');
// 对方的 AI 代发的，开头都是同一句声明：左边列表里跳过它，露出正文
const pastNotice = t => t.replace(/^\s*(?:(?:【AI[^\n]*|[^\n]*建议人工复核。)[ \t]*\n\s*)+(?=\S)/, '');
// 真在处理才转圈：监听断了、处理它的进程没了、半小时没动静的都不算
const rcDoing = (x, on) => on && x.state !== 'done' && (rcAlive.get(x.handler) ?? Date.now() - x.at < 30 * 60e3);
// 交给主任务去办的事现在怎么样：照主任务真实的状态写，不是交出去了就一直写「在办」
const rcPushed = new Map();
function rcJob(a, sub) {
  const m = convOf(a.main) ?? convOf(convOf(sub)?.parent), say = (st, tag, text) => ({st, tag, text, main: m?.id ?? ''});
  if (!m) return say('stop', _t('没办完'), _t('办这件事的主任务已经删了'));
  // 它自己说了在等谁：照这句写。它可能正忙着别的事，不拿那件冒充这件的进展
  if (a.wait) return say('wait', _t('在等'), a.wait);
  // 一直开着的本地服务不是在办这件事；接待自己等你定的，也不算主任务停下来等你
  const real = k => ({...k, status: k.run ?? k.status, jobs: k.jobs?.filter(j => !j.service)});
  const st = shownStatus(real(m), (S.overview?.conversations ?? []).filter(k => k.role !== RECEPT_ROLE).map(real));
  if (working(m)) return say('busy', _t('在办'), m.doing ? `${_t('主任务正在做：')}${m.doing}` : _t('主任务正在干活'));
  if (st === 'attn') return say('attn', _t('等你'), _t('主任务有事要你处理，处理完它接着办'));
  if (st === 'bgrun') return say('busy', _t('在办'), _t('主任务在等后台命令跑完'));
  if (st === 'wait') return say('busy', _t('在办'), _t('主任务在等子任务做完'));
  // 刚交过去：它还没来得及动
  if (Date.now() - Math.max(a.at, rcPushed.get(a.id) ?? 0) < 60e3) return say('busy', _t('在办'), _t('刚交给主任务，等它开始'));
  return say('stop', _t('没办完'), _t('主任务停下来了，没说办得怎么样'));
}
// 要你管一下的：等你处理、停着没人办
const rcStuck = j => j.st === 'attn' || j.st === 'stop';
const rcTag = j => `<span class="rc-bs ${rcStuck(j) ? 'warn' : j.st}">${j.tag}</span>`;
function rcChats(feed, asks, on, sub) {
  const names = {}, byId = new Map(feed.map(x => [x.id, x])), chats = new Map();
  for (const x of feed) if (x.sender) names[x.sender_id] = x.sender;
  for (const a of asks) { const x = byId.get(a.from); if (a.who && x && !x.from_owner && !names[x.sender_id]) names[x.sender_id] = a.who; }
  const nameOf = x => x.sender || names[x.sender_id] || _t('同事');
  // 群名 → 群号：往群里发的记的是群名，收到的记的是群号，要归到同一个会话
  const gids = {}, title = {}; for (const x of feed) if (x.chat_type === 'group' && x.chat_id && x.chat_title) { gids[x.chat_title] = x.chat_id; title['g:' + x.chat_id] = x.chat_title; }
  const get = (key, name, group) => { if (!chats.has(key)) chats.set(key, {key, name, group, who: new Set(), feed: [], asks: [], at: 0, text: '', wait: 0, busy: false, job: null}); return chats.get(key); };
  const of = x => {
    const src = x.choice?.from && byId.get(x.choice.from);
    if (src && src !== x) return of(src);
    if (x.chat && x.chat !== 'me') return get(x.chat, x.chat_name || '', x.chat.startsWith('g:'));
    if (x.from_owner && x.chat_type === 'group' && (gids[x.to] || (!x.to && x.chat_id))) return get('g:' + (gids[x.to] ?? x.chat_id), '', true);
    if (x.from_owner) return x.to ? get((x.chat_type === 'group' ? 'g:' : 'p:') + x.to, x.to, x.chat_type === 'group') : get('me', _t('你和接待'));
    if (x.chat_type === 'group') { const g = get('g:' + (x.chat_id ?? ''), '', true); g.who.add(nameOf(x)); return g; }
    return get('p:' + nameOf(x), nameOf(x));
  };
  const seen = (h, at, text) => { if (at >= h.at) { h.at = at; if (text) h.text = text; } };
  for (const x of feed) {
    const h = of(x); h.feed.push(x);
    seen(h, x.at, x.choice ? `${_t('你定了')}：${x.choice.answer}` : x.texts.map(pastNotice).join(' ').trim() || (x.to && x.approvals.length ? _t('等你同意后发出') : ''));
    for (const y of x.replies) seen(h, y.at || x.at, y.text);
    h.wait += x.approvals.filter(a => !a.stale).length;
    if (!x.from_owner && rcDoing(x, on)) h.busy = true;
  }
  for (const a of asks) {
    const x = byId.get(a.from), who = a.who && !/^(主人|用户|你|同事)$/.test(a.who) ? a.who : '';
    const h = x ? of(x) : who ? chats.get('p:' + who) ?? [...chats.values()].find(g => g.who.has(who)) ?? get('p:' + who, who) : get('me', _t('你和接待'));
    h.asks.push(a);
    if (a.state !== 'done') { if (a.todo) { const j = rcJob(a, sub); if (!h.job || !rcStuck(h.job)) h.job = j; } else if (a.state !== 'fyi' && a.state !== 'going') h.wait++; seen(h, a.at, a.topic || a.text); } else if (!h.text) seen(h, a.at, a.text);
  }
  for (const h of chats.values()) if (title[h.key]) h.name = title[h.key]; else if (h.group && !h.name && !h.who.size) h.name = _t('群聊'); else if (h.group && h.who.size) h.name = [...h.who].slice(0, 3).join('、') + (h.who.size > 3 ? '…' : '');
  return [...chats.values()].sort((a, b) => b.at - a.at);
}
// 没指定给谁：这句是回他、定一件事，还是让它去办，发的时候 AI 看着办。点了「回复」「自己写」、用 @@ 选了人的，照你指定的来
function rcAim(sub) { rcTarget = null; rcTo = []; rcUnsure = null; rcDrawTo(); rcHint(sub); }
let rcUnsure = null, rcBusySay = false;
const rcNow = sub => (rcChatList.get(sub) ?? []).find(x => x.key === rcChat.get(sub));
function rcHint(sub) {
  const ta = $('#rc-say'), h = rcNow(sub); if (!ta) return;
  ta.placeholder = h && h.key !== 'me' ? `${_t('回')} ${h.name}${_t('，或者让它去办事…（回车发送，Shift+回车换行）')}` : _t('想让它办什么？给人发消息用 @@ 选人（回车发送，Shift+回车换行）');
}
// 给 AI 判断用的：跟谁在聊、最近几句、有什么等着定
function rcCtx(sub) {
  const h = rcNow(sub); if (!h || h.key === 'me') return {key: 'me', name: '', group: false, msg: '', open: false, recent: '', asks: (h?.asks ?? []).filter(a => a.state === 'open').map(a => ({id: a.id, text: a.text, options: a.options}))};
  const last = h.feed.filter(x => !x.from_owner && x.id.startsWith('om_')).at(-1);
  const lines = h.feed.flatMap(x => [{at: x.at, t: `${x.passed ? '（用户对 AI 说）' : x.from_owner ? '用户' : x.sender || h.name}：${x.texts.join(' ')}`}, ...x.replies.map(r => ({at: r.at || x.at, t: `用户：${r.text}`}))]).sort((a, b) => a.at - b.at).slice(-12);
  return {key: h.key, name: h.name === _t('同事') ? '' : h.name, group: !!h.group, msg: last?.id ?? '', open: !!last && last.state !== 'done', recent: lines.map(l => l.t.slice(0, 400)).join('\n'), asks: h.asks.filter(a => a.state === 'open').map(a => ({id: a.id, text: a.text, options: a.options}))};
}
function rcSide(chats, cur) {
  return chats.map(h => `<button class="rc-chat ${h.key === cur ? 'on' : ''}" data-rc-chat="${esc(h.key)}">${h.group ? `<span class="rc-av grp">${icon('users')}</span>` : rcAv(h.name, rcPic(h.name))}<span class="rc-cb"><span class="rc-cn"><b>${esc(h.name)}</b>${h.group ? `<i>${_t('群')}</i>` : ''}<time>${h.at ? when(h.at) : ''}</time></span><span class="rc-ct"><span>${esc(h.text.replace(/\s+/g, ' ').slice(0, 60))}</span>${h.wait ? `<em data-tip="${_t('等你处理')}">${h.wait}</em>` : h.busy ? `<span class="spin" data-tip="${_t('处理中')}"></span>` : h.job ? `<i class="rc-job ${h.job.st}" data-tip="${esc(h.job.text)}">${h.job.tag}</i>` : ''}</span></span></button>`).join('');
}
document.addEventListener('click', e => {
  const b = e.target.closest?.('[data-rc-chat]'), sub = $('#rc-feed')?.dataset.sub; if (!b || !sub) return;
  rcChat.set(sub, b.dataset.rcChat); rcAim(sub);
  const ta = $('#rc-say'); if (ta) { ta.value = rcSay[rcKey(sub)] ?? ''; autoGrow(ta); }
  rcJump = true;
  const c = convOf(sub); if (c) renderReception(c);
});
let rcJump = false;
async function renderReception(c) {
  const b = $('#body'), resume = $('#resume'), live = $('#live');
  resume.hidden = true; live.hidden = true; if ($('#drawer') && !$('#drawer').hidden) toggleDrawer(false, true); drawerFor = drawerKey();   // 接待页不放终端；只是收起，别的任务开没开照旧记着
  // 是不是已经画着这个接待，看页面上有没有它，不看 dataset.key：那个在代码仓库的 Git 状态变了时会被清掉，
  // 跟着整页重画的话，正在看的位置就没了
  const k = 'recept:' + c.id, here = () => $('#rc-feed')?.dataset.sub === c.id, first = !here();
  b.dataset.key = k;
  if (first) {
    rcTarget = null; rcTo = [];
    b.innerHTML = `<div class="page rc-page"><div id="rc-head"></div><div class="rc-cols"><div id="rc-side" class="rc-side" hidden></div><div class="rc-main"><div id="rc-feed" class="rc-feed" data-sub="${c.id}"></div>
      <div id="rc-secret"></div><div class="composer rc-box"><div id="rc-to" class="rc-to"></div><textarea id="rc-say" rows="3">${esc(rcSay[rcKey(c.id)] ?? '')}</textarea><div class="bar"><span class="lp"><button class="mpill kid" data-rc-pick data-tip="${_t('选人发消息，也可以直接打 @@')}">${icon('at-sign')}</button></span><span class="rp"><button class="micbtn" id="rc-mic" data-mic data-tip="${_t('语音输入')}" data-tip-sub="${_t('按住右 ⌘ 说话')}">${icon('mic')}</button><button class="sendbtn" data-rc-send="${c.id}" data-tip="${_t('发送')}" data-tip-sub="${_t('回车')}">${icon('up')}</button></span></div></div></div></div></div>`;
    // 顶上那块一直留着；左边的名单排在它下面
    const head = $('#rc-head'), page = head.parentElement;
    new ResizeObserver(() => page.style.setProperty('--rch', head.offsetHeight + 'px')).observe(head);
    rcAim(c.id); rcJump = true;
    loadSecrets(c.id);
    invoke('reception_warm').catch(() => {});
    invoke('bridge_people', {q: ''}).then(l => { S.people = l; if (here()) renderReception(c); }).catch(() => {});
  }
  // 手上有上次读到的：先照着画，点了马上有反应；再去读新的
  if (rcInfos.has(c.id) && rcFeeds.has(c.id)) rcPaint(c);
  // 不管这次读没读成，过 5 秒都再看一眼
  clearTimeout(receptTimer);
  receptTimer = setTimeout(() => { if (S.sel === c.id) renderReception(c); }, 5000);
  const [info, got] = await Promise.all([invoke('reception_get', {sub: c.id}).catch(() => null), invoke('reception_feed', {sub: c.id}).catch(() => [])]);
  if (!here()) return;
  if (got?.length) rcFeeds.set(c.id, got);
  const feed = rcFeeds.get(c.id) ?? [];
  if (!info && !first && $('#rc-head').children.length) return;
  if (!info) { setHtml($('#rc-head'), `<div class="pop-note bad">${_t('找不到这个接待的设置')}</div>`); return; }
  rcInfos.set(c.id, info);
  // 正在处理的：把处理它的那个会话说了什么、做了哪几步也拿来；处理完的点开才读
  await Promise.all(feed.filter(x => x.handler && (x.state !== 'done' || (rcOpen.has('w' + x.id) && !rcWork.has(x.id)))).map(async x => {
    if (x.state !== 'done') rcAlive.set(x.handler, await invoke('reception_alive', {handler: x.handler}).catch(() => null));
    rcWork.set(x.id, await invoke('reception_steps', {sub: c.id, handler: x.handler, from: x.at, to: x.done_at ?? null}).catch(() => []));
  }));
  if (here()) rcPaint(c);
}
// 回消息用的模型：没单独选过就跟主任务
function rcPill(sub, spec) {
  if (!spec) return '';
  const s = S.rcSpec[sub] ?? spec, {eff, name} = specInfo(s);
  return `<button class="mpill" data-pick="rc:${esc(sub)}" data-tip="${_t('回消息用的模型')}" data-tip-sub="${s.own ? _t('单独选的，点了改') : _t('没单独选，点了换')}">${esc(name)}${eff ? `<em>${esc(effortCN(eff))}</em>` : ''}</button>`;
}
// 照手上的内容画，不等任何东西
const rcInfos = new Map();
const rcRead = new Map();   // 每个会话报过已读的最后一条
function rcPaint(c) {
  const b = $('#body'), info = rcInfos.get(c.id), feed = structuredClone(rcFeeds.get(c.id) ?? []);
  const f = info.conf, on = info.running;
  const st = f.relogin ? `<span class="rc-st bad">${esc(_tb(f.err || '登录失效了，收不到新消息'))}</span>` : on ? `<span class="rc-st on">${_t('接待中')}</span>` : f.on ? `<span class="rc-st warn">${_t('正在接上…')}</span>` : `<span class="rc-st off">${_t('没在接待')}${f.err ? '：' + esc(f.err) : ''}</span>`;
  if (!document.activeElement?.closest?.('#rc-head')) {
    const open = $('#rc-head')?.querySelector?.('details')?.open;
    setHtml($('#rc-head'), `<div class="rc-top"><h2>${esc(f.name)}</h2>${st}${rcPill(c.id, info.spec)}<span style="flex:1"></span>${rcGuide()}
      ${f.relogin ? `<button class="primary sm" data-rc-start="${c.id}">${_t('重新登录')}</button>` : f.on ? `<button class="ghost sm" data-rc-stop="${c.id}">${_t('停止接待')}</button>` : `<button class="primary sm" data-rc-start="${c.id}">${_t('开始接待')}</button>`}</div>
    <details class="rc-ctx" ${open ? 'open' : ''}><summary>${_t('别人找')} ${esc(f.bot)} ${_t('问这方面的事，它查完替你回：')}${esc(f.duty)}</summary>
      <input class="rc-duty" data-rc-duty="${c.id}" value="${esc(f.duty)}" placeholder="${_t('比如：风控规则、拦截记录')}"><div class="rc-what">${_t('它能看到什么')}</div><pre>${esc(info.context)}</pre></details>
    ${f.err && f.on && !f.relogin ? `<div class="pop-note">${esc(f.err)}</div>` : ''}`);
  }
  // 刚点过的先收起，不等渠道那边传回来
  for (const x of feed) { x.approvals = rcGroup(x.approvals).filter(a => !rcGone.has(a.id)); for (const a of x.approvals) rcAps.set(a.id, a); }
  // 停在最底下就跟着最新的走；往上翻着看，就让眼前那条留在原地
  // 刚点过、手上的还是点之前读的：也照点过的画
  const asks = (info.asks ?? []).flatMap(a => { const p = rcPicked.get(a.id); return !p || a.state === 'done' || a.err || Date.now() - p.at > 6000 ? [a] : p.pick ? [{...a, state: 'going', pick: p.pick}] : []; });
  const chats = rcChats(feed, asks, on, c.id);
  rcChatList.set(c.id, chats);
  // 没挑过：先看等你处理的，没有就看最新的
  if (!chats.some(h => h.key === rcChat.get(c.id)) && chats.length) { rcChat.set(c.id, (chats.find(h => h.wait) ?? chats.find(h => h.key !== 'me') ?? chats[0]).key); const ta = $('#rc-say'); if (ta && !ta.value) ta.value = rcSay[rcKey(c.id)] ?? ''; rcAim(c.id); rcJump = true; }
  else rcHint(c.id);
  const now = chats.find(h => h.key === rcChat.get(c.id)) ?? {feed: [], asks: []}, side = $('#rc-side');
  side.hidden = chats.length < 2; setHtml(side, rcSide(chats, now.key));
  // 看过了：消息渠道那边的未读数跟着减
  const last = now.feed.findLast(x => !x.from_owner && x.id.startsWith('om_'));
  if (last && document.hasFocus() && rcRead.get(c.id + now.key) !== last.id) { rcRead.set(c.id + now.key, last.id); invoke('reception_read', {sub: c.id, id: last.id}).catch(() => {}); }
  const jump = rcJump; rcJump = false;
  if (jump) { upAt = 0; stick = true; }
  const at = $('#rc-feed'), end = stick && !climbing(), top = b.getBoundingClientRect().top + $('#rc-head').offsetHeight;
  const eye = end ? null : [...at.querySelectorAll('[data-k]')].find(e => e.getBoundingClientRect().bottom > top), off = eye?.getBoundingClientRect().top;
  setHtml(at, rcTimeline(now.feed, now.asks, c.id, f.bot, on)); rcFit();
  if (end) { b.scrollTop = b.scrollHeight; return; }
  const same = eye && at.querySelector(`[data-k="${CSS.escape(eye.dataset.k)}"]`);
  if (same) b.scrollTop += same.getBoundingClientRect().top - off;
}
// 从旧到新，和普通对话一样最新的在最下面；要你定的、要你批的收在最后，紧挨着输入框
function rcTimeline(feed, asks, sub, bot, on) {
  const names = {}, ids = new Set(feed.map(x => x.id));
  for (const x of feed) if (x.sender) names[x.sender_id] = x.sender;
  for (const a of asks) if (a.who && a.from) { const x = feed.find(y => y.id === a.from); if (x && !names[x.sender_id]) names[x.sender_id] = a.who; }
  const nameOf = x => x.sender || names[x.sender_id] || _t('同事');
  const chose = {}; for (const x of feed) if (x.choice?.from) chose[x.choice.from] = {text: x.choice.answer, at: x.at};
  // 左边是提问的人，右边是回复（机器人回的、你亲自回的）；问你、你定、你批的收成中间一行小字，点开看全文
  const cp = t => `<button class="mcopy" data-msg-copy="${esc(t)}" aria-label="${_t('复制')}" data-tip="${_t('复制这条')}">${icon('copy')}</button>`;
  // 分错了：转给另一个接待
  const mv = x => x.id.startsWith('om_') && !x.passed && !x.to ? `<button class="mcopy" data-rc-move="${esc(x.id)}" data-sub="${esc(sub)}" aria-label="${_t('转交')}" data-tip="${_t('转交给别的接待')}" data-tip-sub="${_t('分错了点这里，这边就不再回了')}">${icon('forward')}</button>` : '';
  const quo = x => (x.quotes ?? []).map((k, i) => `<div class="rc-quo">${k.who ? `<b>${esc(k.who)}</b>` : ''}${pics(k.files)}${words(`${x.id}q${i}`, k.text, k.files)}</div>`).join('');
  // 图片、视频就地显示，点一下看大图；下到了的不再写「[图片]」，还没下到的先留着这几个字
  const pics = l => l?.length ? `<div class="rc-pics">${l.map(p => isVidPath(p) ? `<video class="uvid" src="${fileSrc(p)}" controls preload="metadata"></video>` : `<a class="imgcard" href="#" data-file="${esc(p)}"><img loading="lazy" src="${fileSrc(p)}" alt="${_t('图片')}"></a>`).join('')}</div>` : '';
  const words = (key, t, l) => { let n = l?.length ?? 0; t = t.replace(/\[(?:图片|视频)[^\]]*\]\n?/g, m => n-- > 0 ? '' : m).trim(); return t ? rcText(key, t) : ''; };
  // raw：复制用的原文
  const right = (who, label, t, body, cls = '', raw = '', more = '') => `<div class="rc-r ${cls}"><div class="rc-sh"><b>${who}</b>${label ? `<span>${label}</span>` : ''}${t ? `<time>${when(t)}</time>` : ''}${more}${raw ? cp(raw) : ''}</div><div class="rc-bub">${body}</div></div>`;
  // 你定的、办完的、批过的：跟右边的回复对齐，一件一行，结论在前、问的是什么在下面；点开看全文
  const note = (key, tag, head, sub, full) => `<button class="rc-log${rcOpen.has(key) ? ' open' : ''}" data-rc-more="${esc(key)}">${icon('check')}<span><span class="rc-lh"><i>${tag}</i><b>${esc(rcOpen.has(key) ? head : head.replace(/\s+/g, ' '))}</b></span>${rcOpen.has(key) ? `<small>${esc(full)}</small>` : sub ? `<small>${esc(sub.replace(/\s+/g, ' '))}</small>` : ''}</span></button>`;
  const askNote = a => note('q' + a.id, a.todo ? _t('办完了') : _t('你定了'), a.answer, a.todo ? '' : a.text, a.text + (a.why ? '\n' + a.why : ''));
  const lead = {}; for (const x of feed) if (x.handler && x.state !== 'done' && !(lead[x.handler]?.at > x.at)) lead[x.handler] = x;
  for (const x of feed) x.along = !!x.handler && x.state !== 'done' && lead[x.handler] !== x && !x.approvals.some(a => !a.stale);
  const shown = feed.filter(x => !(x.choice && ids.has(x.choice.from)) && x.texts.join('').trim());
  const list = shown.map(x => {
    if (x.from_owner) return {at: x.at, html: `<div class="rc-m" data-k="${esc(x.id)}">${right(_t('你'), x.to ? `${_t('发给')} ${esc(x.to)}` : x.passed ? `${_t('让它去办')} <button class="rc-more" data-rc-main="${esc(sub)}">${_t('看进展')}</button>` : x.chat_type === 'group' ? _t('群里') : _t('跟接待说'), x.at, quo(x) + pics(x.files) + words(x.id, x.texts.join('\n'), x.files) + rcTr(x), 'me', x.texts.join('\n'), mv(x))}${rcWorkHtml(x)}${x.replies.map((r, i) => right(esc(bot), _t('回复'), r.at, rcText(x.id + ':' + i, r.text) + rcTr(r), '', r.text)).join('')}</div>`};
    const n = nameOf(x), mine = asks.filter(a => a.from === x.id && a.state === 'done' && a.answer);
    const ev = [...x.replies.map((r, i) => ({at: r.at || x.at + i, html: right(r.mine ? _t('你') : esc(bot), r.mine ? _t('亲自回复') : r.pending ? _t('先回了一句') : '', r.at, rcText(x.id + ':' + i, r.text) + rcTr(r), r.mine ? 'me' : r.pending ? 'pend' : '', r.text)})),
      ...mine.map(a => ({at: a.done_at || a.at, html: askNote(a)})),
      ...(!mine.length && chose[x.id] ? [{at: chose[x.id].at, html: note('c' + x.id, _t('你定了'), chose[x.id].text, '', '')}] : []),
      ...(x.decided ?? []).map((d, i) => ({at: d.at, html: note('d' + x.id + i, d.auto ? _t('已经做了') : d.ok ? _t('你同意了') : _t('你没同意'), d.level || d.text, '', d.level ? d.text : '')}))].sort((p, q) => p.at - q.at);
    const job = asks.find(a => a.from === x.id && a.state !== 'done' && a.todo);
    const st = x.approvals.some(a => !a.stale) ? `<span class="rc-bs warn">${_t('等你批')}</span>` : asks.some(a => a.from === x.id && a.state !== 'done' && a.state !== 'fyi' && !a.todo) ? `<span class="rc-bs warn">${_t('等你定')}</span>` : job ? rcTag(rcJob(job, sub)) : x.state === 'done' ? '' : rcDoing(x, on) ? `<span class="rc-bs busy">${_t('处理中')}</span>` : `<span class="rc-bs">${_t('没处理完')}</span>`;
    return {at: x.at, html: `<div class="rc-m" data-k="${esc(x.id)}"><div class="rc-l">${rcAv(n, rcPic(n))}<div class="rc-lb"><div class="rc-sh"><b>${esc(n)}</b><span>${x.chat_type === 'group' ? _t('群里') : _t('私聊')}</span><time>${when(x.at)}</time>${st}<button class="rc-more" data-rc-to-msg="${esc(x.id)}" data-name="${esc(n)}">${_t('回复')}</button>${mv(x)}${cp(x.texts.join('\n'))}</div>
      <div class="rc-bub">${quo(x)}${pics(x.files)}${words(x.id, x.texts.join('\n'), x.files)}${rcTr(x)}</div></div></div>${ev.map(e => e.html).join('')}${rcWorkHtml(x)}</div>`};
  });
  // 找不到对应消息的（主任务发起的事）也按时间排进去
  // 比这里最早那条消息还早的，消息已经不在了，只剩「问了你」一长串：收成一行，点了再看
  const lone = asks.filter(a => a.state === 'done' && a.answer && !ids.has(a.from)), from = Math.min(...shown.map(x => x.at)), early = lone.filter(a => a.at < from);
  const line = a => ({at: a.at, html: `<div class="rc-m" data-k="q${esc(a.id)}">${askNote(a)}</div>`}), folded = early.length > 2 && !rcOpen.has('early' + sub);
  list.push(...lone.filter(a => !folded || a.at >= from).map(line));
  if (early.length > 2) list.push({at: 0, html: `<div class="rc-n"><button data-rc-more="early${esc(sub)}">${folded ? `${_t('更早定过的')} ${early.length} ${_t('件')}` : _t('收起更早的')}</button></div>`});
  list.sort((p, q) => p.at - q.at);
  const todo = [...feed.flatMap(x => x.approvals.map(a => rcApproval(a, x.from_owner ? '' : nameOf(x)))), ...asks.filter(a => a.state !== 'done').map(a => { const x = feed.find(y => y.id === a.from); return rcAsk(a, sub, a.who || (x ? nameOf(x) : '')); })];
  return (list.length ? list.map(x => x.html).join('') : `<div class="empty">${_t('还没有消息。')}</div>`) + todo.join('');
}
// 一次要批的几步是一起批的：合成一张，每一步都写出来
function rcGroup(l) {
  const r = [], g = {};
  for (const a of l) {
    if (a.group && g[a.group]) { const h = g[a.group]; h.n++; h.text += `\n\n${h.n}. ${a.text}`; }
    else { const h = {...a, n: 1}; if (a.group) { g[a.group] = h; if (l.filter(x => x.group === a.group).length > 1) h.text = '1. ' + a.text; } r.push(h); }
  }
  return r;
}
function rcApproval(a, who) {
  const busy = rcBusy.has(a.id), to = a.send_to;
  const head = to ? `${_t('发给')} ${esc(to)}` : who ? esc(who) : '';
  const what = to ? `${_t('消息里可能有不该外发的内容：')}${esc(a.level)}${_t('。同意后马上发出')}` : `${_t('处理这条消息时有一步要你同意才能做')}${a.level ? `${_t('：')}${esc(a.level)}` : ''}`;
  return `<div class="rc-ask"><div class="rc-ah">${_t('要你批')}${head ? ` · ${head}` : ''}</div><div class="rc-aq">${what}</div>${a.why ? `<div class="rc-why">${esc(a.why)}</div>` : ''}${rcText('ap' + a.id, a.text, to ? '' : 'mono')}
    ${a.stale ? `<div class="rc-why">${_t('这条消息已经回完了，不批也不影响。')}</div>` : ''}<div class="rc-ab">${a.decide ? `<button class="primary sm" data-rc-ok="${esc(a.id)}" ${busy ? 'disabled' : ''}>${busy ? _t('正在提交…') : _t('同意')}</button><button class="ghost sm" data-rc-no="${esc(a.id)}" ${busy ? 'disabled' : ''}>${to ? _t('不发') : _t('不同意')}</button>` : `<span>${_t('到消息里那张卡片上点同意或拒绝。')}</span>`}</div></div>`;
}
// 任务页：它的接待里等你同意的几步直接摆在输入框上面，不用先点进接待
async function loadApprovals(id) {
  const rc = (S.overview?.conversations ?? []).find(x => x.parent === id && x.role === RECEPT_ROLE && !x.archived);
  const got = rc?.attention ? await invoke('reception_approvals', {main: id}).catch(() => []) : [], box = $('#apcards');
  if (!box || S.sel !== id) return;
  const list = rcGroup(got ?? []).filter(a => !rcGone.has(a.id));
  for (const a of list) rcAps.set(a.id, a);
  setHtml(box, list.map(a => rcApproval(a, a.who)).join('')); rcFit();
  if (S.detail?.conversation?.id === id) renderAttn(S.detail.conversation);
}
function rcRedraw(id) { const c = convOf(id); if (c && S.sel === id) c.role === RECEPT_ROLE ? renderReception(c) : loadApprovals(id); }
async function rcDecide(id, approve) {
  const a = rcAps.get(id), sel = S.sel;
  if (!a || rcBusy.has(id)) return;
  rcBusy.add(id); rcRedraw(sel);
  try { await invoke('decide_approval', {how: a.decide, approve}); rcGone.add(id); S.apAt = Date.now(); toast(a.send_to ? (approve ? _t('同意了，正在发出') : _t('没同意，这条不发')) : approve ? _t('同意了，接着做') : _t('没同意，这步不做')); }
  catch (e) { toast(String(e)); }
  rcBusy.delete(id); rcRedraw(sel);
}
function rcAsk(a, sub, who) {
  if (a.state === 'fyi') return `<div class="rc-ask fyi"><div class="rc-ah">${_t('告诉你一声')}</div><div class="rc-tx">${esc(a.text)}</div><div class="rc-ab"><button class="ghost sm" data-rc-ans="" data-ask="${a.id}" data-sub="${sub}">${_t('知道了')}</button></div></div>`;
  // 点过了，正在后台发：马上看得出点上了，也不能再点
  if (a.state === 'going') return `<div class="rc-ask fyi"><div class="rc-ah">${_t('你定了')}${who ? ` · ${esc(who)}` : ''}<time>${when(a.at)}</time></div><div class="rc-tx cut">${esc(a.topic || a.text)}</div><div class="rc-now busy"><span class="spin"></span><span>${a.todo ? '' : `${_t('已选')}${_t('「')}${esc(a.pick)}${_t('」')}${_t('，')}`}${a.from ? _t('正在回给对方') : _t('正在提交…')}</span></div></div>`;
  const bad = a.err ? `<div class="rc-now attn">${icon('alert')}<span>${a.pick ? `${_t('「')}${esc(a.pick)}${_t('」')}` : ''}${_t('没发出去，再点一次：')}${esc(a.err)}</span></div>` : '';
  // 你定完要动手的事：主任务在办，办完自动回，不用你点
  if (a.todo) {
    const j = rcJob(a, sub), key = 'job' + a.id, open = rcOpen.has(key), back = a.from && j.main ? `${_t('办完自动回给')} ${esc(who || _t('对方'))}` : '';
    const attn = j.st === 'attn';
    let note = attn ? '' : back;
    if (j.st === 'wait') note = [_t('不用你处理，等到了它会接着办'), back].filter(Boolean).join(_t('，'));
    const b = (attr, name, cls = 'ghost') => `<button class="${cls} sm" ${attr}>${name}</button>`;
    const write = b(`data-rc-to-ask="${a.id}" data-name="${esc((a.topic || a.text).split('\n')[0].slice(0, 24))}"`, _t('我来写结果'));
    const push = j.main && j.st === 'stop' ? b(`data-rc-push="${a.id}" data-sub="${sub}"`, _t('让它接着办'), 'primary') : '';
    const go = j.main ? b(`data-rc-main="${esc(j.main)}"`, attn ? _t('去处理') : _t('看进展'), attn ? 'primary' : 'ghost') : write;
    return `<div class="rc-ask fyi"><div class="rc-ah">${rcTag(j)}${who ? esc(who) : ''}<time>${when(a.at)}</time><button class="mcopy" data-rc-ans="" data-ask="${a.id}" data-sub="${sub}" aria-label="${_t('不用办了')}" data-tip="${_t('不用办了')}" data-tip-sub="${_t('让它停下，也不回对方')}">${icon('x')}</button></div>
      ${a.topic ? `<div class="rc-tx">${esc(a.topic)}</div><div class="rc-why">${esc(a.why)}</div>` : `<div class="rc-tx cut">${esc(a.text)}</div>`}
      <div class="rc-now ${j.st}">${j.st === 'busy' ? '<span class="spin"></span>' : icon(j.st === 'wait' ? 'clock' : 'alert')}<span>${esc(j.text)}</span>${j.st === 'busy' ? `<time data-tick="${a.at}">${dur(Date.now() - a.at)}</time>` : ''}</div>
      ${note ? `<div class="rc-why">${note}</div>` : ''}${bad}
      <div class="rc-ab">${push}${go}<button class="rc-more" data-rc-more="${esc(key)}">${open ? _t('收起') : _t('具体要办什么')}</button></div>
      ${open ? `<div class="rc-why">${esc(a.text)}</div>${j.main ? `<div class="rc-ab">${write}<span>${_t('你自己办完了，写一句直接回给对方')}</span></div>` : ''}` : ''}</div>`;
  }
  const there = a.state === 'sent' && a.options.length;
  const tip = there ? _t('已经转到消息里了，去那边选，选完这里会收起。') : a.from ? _t('点了就把决定回给对方。') + (a.card ? _t('消息里也有这张卡片，在哪边选都行。') : '') : _t('点了会转告主任务。');
  return `<div class="rc-ask"><div class="rc-ah">${_t('要你定')}${who ? ` · ${esc(who)}` : ''}<time>${when(a.at)}</time></div><div class="rc-aq">${esc(a.text)}</div>
    ${a.why ? `<div class="rc-why">${esc(a.why)}</div>` : ''}
    ${a.reply && !there ? `<div class="rc-why">${_t('定完会一起回给对方')}${_t('：')}${esc(a.reply)}</div>` : ''}${bad}
    ${there ? '' : `<div class="rc-opts">${a.options.map((o, i) => `<button class="rc-opt" data-rc-ans="${esc(o)}" data-ask="${a.id}" data-sub="${sub}"><b>${esc(o)}</b>${!i && a.effects?.length ? `<i>${_t('推荐')}</i>` : ''}${a.effects?.[i] ? `<span>${esc(a.effects[i])}</span>` : ''}</button>`).join('')}</div>
    <div class="rc-ab"><button class="ghost sm" data-rc-to-ask="${a.id}" data-name="${esc(a.text.split('\n')[0].slice(0, 24))}">${_t('自己写')}</button><button class="ghost sm" data-rc-ans="" data-ask="${a.id}" data-sub="${sub}">${_t('不用管')}</button><span>${tip}</span></div>`}${there ? `<div class="rc-ab"><button class="ghost sm" data-rc-ans="" data-ask="${a.id}" data-sub="${sub}">${_t('不用管')}</button><span>${tip}</span></div>` : ''}</div>`;
}
// 转交：选一个别的接待。转走后这条从这里消失，到那边去看
async function rcMove(el, sub, id) {
  document.querySelector('.menu')?.remove();
  const r = el.getBoundingClientRect(), list = await invoke('reception_targets', {sub}).catch(() => []);
  if (!list.length) return toast(_t('没有别的接待在开着，转不过去'));
  const m = Object.assign(document.createElement('div'), {className: 'menu ctxmenu'});
  m.innerHTML = `<div class="mhead">${_t('转交给')}</div>` + list.map(t => `<button data-to="${esc(t.id)}"><b>${esc(t.name)}</b></button>`).join('');
  document.body.append(m);
  m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)) + 'px';
  m.style.top = Math.max(8, r.bottom + 6 + m.offsetHeight > innerHeight - 8 ? r.top - m.offsetHeight - 6 : r.bottom + 6) + 'px';
  m.addEventListener('click', async e => {
    const b = e.target.closest('[data-to]'); if (!b || m.dataset.busy) return;
    m.dataset.busy = 1; m.querySelectorAll('button').forEach(x => { x.disabled = true; }); b.insertAdjacentHTML('beforeend', '<span class="spin"></span>');
    try {
      toast(_tb(await invoke('reception_move', {sub, messageId: id, target: b.dataset.to})));
      rcFeeds.set(sub, (rcFeeds.get(sub) ?? []).filter(x => x.id !== id));
    } catch (err) { toast(String(err)); }
    m.remove(); const c = convOf(sub); if (c && S.sel === sub) renderReception(c);
  });
  setTimeout(() => addEventListener('click', ev => { if (!m.contains(ev.target)) m.remove(); }, {once: true}), 0);
}
// 输入框上面那一行：这句话给谁
function rcDrawTo() {
  const el = $('#rc-to'); if (!el) return;
  if (rcUnsure || rcBusySay) {
    el.hidden = false;
    el.innerHTML = rcBusySay ? `<span class="spin"></span><span>${_t('在发…')}</span>` : `<span>${_t('这句是')}</span><button class="rc-pickto" data-rc-force="them">${_t('回给')} ${esc(rcUnsure)}</button><button class="rc-pickto" data-rc-force="agent">${_t('让它去办')}</button>`;
    return;
  }
  el.hidden = !rcTarget && !rcTo.length;
  const x = `<button data-rc-to-x title="${_t('去掉')}">✕</button>`;
  el.innerHTML = rcTarget ? `<span>${rcTarget.kind === 'ask' ? _t('你的决定') : _t('回复')}</span><span class="rc-chip">${rcTarget.group ? `<span class="rc-av grp">${icon('users')}</span>` : rcTarget.kind === 'msg' ? rcAv(rcTarget.name, rcPic(rcTarget.name)) : ''}${esc(rcTarget.name)}${rcTarget.group ? _t('（群）') : ''}${x}</span>`
    : rcTo.length ? `<span>${_t('发给')}</span>${rcTo.map(n => `<span class="rc-chip">${rcAv(n, rcPic(n))}${esc(n)}<button data-rc-to-x="${esc(n)}" title="${_t('去掉')}">✕</button></span>`).join('')}` : '';
}
function rcPick() {
  const ta = $('#rc-say'); if (!ta) return;
  rcTarget = null; rcDrawTo();
  const at = ta.selectionStart, pre = ta.value.slice(0, at), ins = (pre && !/\s$/.test(pre) ? ' ' : '') + '@@';
  if (!/(^|\s)@@$/.test(pre)) { ta.value = pre + ins + ta.value.slice(at); ta.setSelectionRange(at + ins.length, at + ins.length); }
  ta.focus(); ta.dispatchEvent(new Event('input', {bubbles: true}));
}
async function rcSend(sub, force) {
  const ta = $('#rc-say'), text = ta.value.trim(), btn = document.querySelector('[data-rc-send]');
  if (!text || btn.disabled) return;
  btn.disabled = true;
  if (!rcTarget && !rcTo.length) {
    const key = rcKey(sub), chat = rcCtx(sub);
    rcUnsure = null; rcBusySay = true; rcDrawTo();
    let r = null;
    try { r = await invoke('reception_say', {sub, chat, text, force: force ?? null}); } catch (e) { toast(String(e)); }
    rcBusySay = false; btn.disabled = false;
    if (r?.unsure) { if (rcKey(sub) === key) { rcUnsure = chat.name; rcDrawTo(); } return; }
    if (r) {
      toast(r.text);
      // 等它的这一两秒你可能换了会话、又打了字：只收掉发出去的那句
      if (rcSay[key]?.trim() === text) delete rcSay[key];
      if (rcKey(sub) === key && ta.value.trim() === text) { ta.value = ''; autoGrow(ta); }
    }
    rcDrawTo();
    const c = convOf(sub); if (r && c && S.sel === sub) { rcJump = true; renderReception(c); }
    return;
  }
  try {
    if (rcTarget?.kind === 'ask') toast(_tb(await invoke('reception_answer', {sub, id: rcTarget.id, answer: text})));
    else if (rcTarget) { await invoke('reception_reply', {sub, messageId: rcTarget.id, text}); toast(_t('回过去了')); }
    else {
      const bad = [], left = [];
      for (const to of rcTo) { try { await invoke('bridge_send', {task: sub, to, text}); } catch (e) { bad.push(`${to}：${e}`); left.push(to); } }
      // 有人没发到：只留下没发到的，再点一次不会给别人重发
      if (bad.length) { rcTo = left; throw _t('没发出去：') + bad.join('；'); }
      toast(_t('已发给 ') + rcTo.join('、'));
    }
    ta.value = ''; delete rcSay[rcKey(sub)]; rcAim(sub);
  } catch (e) { toast(String(e)); }
  btn.disabled = false; rcDrawTo();
  const c = convOf(sub); if (c && S.sel === sub) { rcJump = true; renderReception(c); }
}
// 点了马上变样；真正发出去在后台，没发成会把按钮放回来并写上原因
const rcPicked = new Map();
async function rcAnswer(sub, id, answer) {
  const again = () => { const c = convOf(sub); if (c && S.sel === sub) renderReception(c); };
  rcPicked.set(id, {pick: answer, at: Date.now()}); const old = rcInfos.get(sub)?.asks?.find(a => a.id === id); if (old) old.err = '';
  again();
  try { await invoke('reception_answer', {sub, id, answer}); }
  catch (e) { rcPicked.delete(id); toast(String(e)); }
  again();
}
document.addEventListener('click', e => {
  const q = s => e.target.closest?.(s); let t;
  if (t = q('[data-rc-ans]')) return rcAnswer(t.dataset.sub, t.dataset.ask, t.dataset.rcAns);
  if (t = q('[data-rc-ok]')) return rcDecide(t.dataset.rcOk, true);
  if (t = q('[data-rc-no]')) return rcDecide(t.dataset.rcNo, false);
  if (t = q('[data-rc-more]')) { const k = t.dataset.rcMore; rcOpen.has(k) ? rcOpen.delete(k) : rcOpen.add(k); rcRedraw(S.sel); return; }
  if (t = q('[data-rc-to-msg],[data-rc-to-ask]')) { rcTarget = {kind: t.dataset.rcToAsk ? 'ask' : 'msg', id: t.dataset.rcToAsk || t.dataset.rcToMsg, name: t.dataset.name}; rcDrawTo(); $('#rc-say')?.focus(); return; }
  if (t = q('[data-rc-to-x]')) { if (rcTarget) rcTarget = null; else rcTo = rcTo.filter(n => n !== t.dataset.rcToX); rcDrawTo(); return; }
  if (t = q('[data-rc-move]')) return rcMove(t, t.dataset.sub, t.dataset.rcMove);
  if (q('[data-rc-pick]')) return rcPick();
  if (t = q('[data-rc-send]')) return rcSend(t.dataset.rcSend);
  if (t = q('[data-rc-force]')) return rcSend(S.sel, t.dataset.rcForce);
  if (t = q('[data-rc-push]')) {
    const {rcPush: id, sub} = t.dataset; t.disabled = true;
    return invoke('reception_push', {sub, id}).then(m => { rcPushed.set(id, Date.now()); toast(_tb(m)); const c = convOf(sub); if (c && S.sel === sub) renderReception(c); }).catch(e => { t.disabled = false; toast(String(e)); });
  }
  if (t = q('[data-rc-main]')) { const m = convOf(t.dataset.rcMain); if (m) open(m.parent || m.id); return; }
});
document.addEventListener('input', e => { if (e.target.id === 'rc-say') { rcSay[rcKey(S.sel)] = e.target.value; autoGrow(e.target); if (rcUnsure) { rcUnsure = null; rcDrawTo(); } } });
document.addEventListener('keydown', e => {
  if (e.target.id !== 'rc-say' || e.key !== 'Enter' || e.shiftKey || e.isComposing || e.defaultPrevented) return;
  e.preventDefault(); rcSend(S.sel);
});
document.addEventListener('change', async e => {
  const t = e.target.closest?.('[data-rc-duty]'); if (!t) return;
  try { await invoke('reception_update', {sub: t.dataset.rcDuty, patch: {duty: t.value}}); toast(_t('改好了')); } catch (err) { toast(String(err)); }
});
document.addEventListener('keydown', e => { if (e.key === 'Enter' && e.target.matches?.('[data-rc-duty]')) e.target.blur(); });
document.addEventListener('click', async e => {
  const t = e.target.closest?.('[data-rc-stop],[data-rc-start],[data-rc-save]'); if (!t) return;
  const sub = t.dataset.rcStop || t.dataset.rcStart || t.dataset.rcSave, c = convOf(sub) ?? S.detail?.conversation;
  try {
    if (t.dataset.rcStop) { const out = await invoke('reception_stop', {sub}); toast(out && /未回|没回|待回复/.test(out) ? out.slice(0, 200) : _t('停了')); }
    else if (t.dataset.rcStart) { toast(_tb(await invoke('reception_start', {sub}))); loadSecrets(sub); }
    else {
      const patch = {}; document.querySelectorAll('[data-rc-f]').forEach(x => { patch[x.dataset.rcF] = x.value; });
      await invoke('reception_update', {sub, patch}); toast(_t('保存了'));
      document.activeElement?.blur();
    }
  } catch (err) { toast(String(err)); }
  if (c) renderReception(c);
});

// ---------- 回收站：删掉的任务放 7 天，到期自动删掉 ----------
function trashDialog() {
  const list = (S.trash ?? []).filter(t => !S.project || t.project === S.project);
  const left = at => Math.max(1, Math.ceil((at + 7 * 86400_000 - Date.now()) / 86400_000));
  modal(`<h3>${_t('回收站')}</h3><div class="meta" style="margin-top:6px">${_t('删掉的任务放 7 天，到期自动删掉。')}</div>
    <div class="trash-list">${list.length ? list.map(t => `<div class="trash-row"><div class="tr-main"><b>${esc(niceTitle(t.title))}</b><span>${esc(t.project_name ?? '')} · ${when(t.deleted_at)}${_t('删的')} · ${_t('还剩')} ${left(t.deleted_at)} ${_t('天')}</span></div>
      <button class="ghost sm" data-trash-purge="${t.id}">${_t('彻底删除')}</button><button class="primary sm" data-trash-restore="${t.id}">${_t('恢复')}</button></div>`).join('') : `<div class="empty">${_t('回收站是空的')}</div>`}</div>
    <div class="foot"><button class="ghost" data-close-modal>${_t('关闭')}</button></div>`);
}
document.addEventListener('click', async e => {
  if (e.target.closest?.('[data-trash]')) return trashDialog();
  const r = e.target.closest?.('[data-trash-restore],[data-trash-purge]'); if (!r) return;
  const back = r.dataset.trashRestore, id = back || r.dataset.trashPurge;
  const saving = change(ov => { ov.trash = (ov.trash ?? []).filter(t => t.id !== id); }, () => invoke(back ? 'trash_restore' : 'trash_purge', {id}));
  if (S.trash?.some(t => !S.project || t.project === S.project)) trashDialog(); else closeModal();
  try { await saving; toast(back ? _t('恢复了') : _t('彻底删掉了')); } catch (err) { toast(String(err)); }
});

// @@「某人」 后面那段话：替你发给这些人（用这个任务接待的机器人，没有就用默认的）。附件暂时发不了
async function sendToPeople(id, ta) {
  const raw = ta.value, people = [...new Set([...raw.matchAll(/@@「([^」\n]{1,60})」/g)].map(m => m[1]))];
  const body = raw.replace(/@@「[^」\n]{1,60}」/g, '').replace(/[ \t]+\n/g, '\n').trim();
  if (!body) return toast(_t('写上要跟他说的话'));
  if (S.atts[mainKey()]?.length) return toast(_t('发给人的话暂时带不了图片和文件，先去掉附件'));
  const done = [], bad = [];
  for (const to of people) {
    try { await invoke('bridge_send', {task: id, to, text: body}); done.push(to); } catch (e) { bad.push(`${to}：${e}`); }
  }
  if (done.length) { ta.value = ''; saveDraft(id, ''); autoGrow(ta); syncSendBtn(); syncQuick(); }
  toast(bad.length ? `${done.length ? _t('已发给 ') + done.join('、') + '；' : ''}${_t('没发出去：')}${bad.join('；')}` : _t('已发给 ') + done.join('、'));
}
// 双击远程机器的标签：编辑名字和地址
document.addEventListener('dblclick', e => { const b = e.target.closest?.('[data-machine]'); if (b?.dataset.machine) { const h = hostOf(b.dataset.machine); if (!h) return; S.addingHost = true; S.hostDraft = {name: h.name, target: h.target, port: String(h.port || 22), edit: h.id}; S.hostError = null; renderPop(); $('#hname')?.focus(); $('#hname')?.select(); } });
