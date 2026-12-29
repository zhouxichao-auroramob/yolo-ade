// 回复里的组件（```ade 代码块）：后端解析好，这里只管画、收集你的选择、发出去。
// 每一块是一个活的节点，刷新对话时原样留着：正在拖的滑块、没上屏的拼音都不会被打断。
// 顺带把普通的表格、diff、JSON、文件树做得好用一点（能排序、筛选、折叠），agent 不用学新写法。
const ADE = (() => {
  const nodes = new Map();   // 任务|块 → 画好的节点
  const known = new Map();   // 任务|块 → 数据
  let now = null;            // 正在画哪条消息：{id, by: 原文的记号 → 块}
  if (typeof ICONS !== 'undefined') (ICONS.table ??= '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 10h18M3 15h18M9 10v10"/>');
  const hash = t => { let h = 0x811c9dc5; t = t.trim(); for (let i = 0; i < t.length; i++) h = Math.imul(h ^ t.charCodeAt(i), 0x01000193); return (h >>> 0).toString(16); };
  const cjk = t => /[\u3400-\u9fff]/.test(t ?? '');
  const num = v => +(+v).toFixed(6);
  const show = v => Number.isFinite(v) ? v.toLocaleString('en-US', {maximumFractionDigits: Math.abs(v) < 10 ? 2 : 1}) : '—';

  // ---------- 没发的选择：存在本机，切走、重开都还在 ----------
  let store = null;
  const load = () => { if (!store) { try { store = JSON.parse(localStorage.getItem('ade-drafts') ?? '{}'); } catch { store = {}; } } return store; };
  let saving = 0;
  const save = (k, st) => {
    const s = load(); s[k] = {...st, at: Date.now()};
    const all = Object.keys(s); if (all.length > 80) all.sort((a, b) => s[a].at - s[b].at).slice(0, all.length - 80).forEach(x => delete s[x]);
    clearTimeout(saving); saving = setTimeout(() => { try { localStorage.setItem('ade-drafts', JSON.stringify(s)); } catch {} }, 300);
  };

  // ---------- 值：两端（手机 AdeBlocks.kt）一个算法，样例在 crates/yade-core/tests/blocks_cases.json ----------
  const ops = parts => parts.flatMap(p => p.panes ? p.panes.flatMap(x => ops(x.parts)) : ['form', 'pick', 'compare', 'review', 'rank'].includes(p.t) ? [p] : []);
  const fresh = b => {
    const st = {form: {}, pick: {}, review: {}, rank: {}, ui: {}};
    for (const p of ops(b.parts)) {
      if (p.t === 'form') for (const f of p.fields) st.form[f.name] = f.val;
      else if (p.t === 'pick' || p.t === 'compare') st.pick[p.id] = p.items.flatMap((x, i) => x.on ? [i] : []);
      else if (p.t === 'review') st.review[p.id] = p.items.map(() => ({v: '', note: ''}));
      else st.rank[p.id] = p.items.map((_, i) => i);
    }
    return st;
  };
  // 「500 毫秒」「70%」「$3」
  const unitOf = (v, u) => !u ? v : u === '%' ? v + u : `${v} ${u}`;
  // 引用的值写成一句话；还没选好给 null
  function value(b, st, name) {
    for (const p of ops(b.parts)) {
      if (p.t === 'form') {
        const f = p.fields.find(f => f.name === name); if (!f) continue;
        const v = st.form[name] ?? '', zh = cjk(name) || cjk(p.title);
        if (f.kind === 'toggle') return v === 'on' ? zh ? '开' : 'on' : zh ? '关' : 'off';
        if (f.kind === 'range' || f.kind === 'num') return String(v).trim() === '' ? null : unitOf(String(v), f.unit);
        return String(v).trim() || (zh ? '不填' : 'blank');
      }
      if (p.id !== name) continue;
      const zh = cjk(p.title) || p.items.some(x => cjk(x.label)), sep = zh ? '、' : ', ';
      if (p.t === 'pick') { const l = st.pick[name] ?? []; return l.length ? l.map(i => p.items[i]?.label).join(sep) : p.one ? null : zh ? '都不选' : 'none'; }
      if (p.t === 'compare') return p.items[st.pick[name]?.[0]]?.label ?? null;
      if (p.t === 'rank') return (st.rank[name] ?? []).map((i, n) => `${n + 1}. ${p.items[i]?.label}`).join(zh ? '，' : ', ');
      const l = st.review[name] ?? [];
      if (l.length < p.items.length || l.some(x => !x.v)) return null;
      return l.map((x, i) => `${p.items[i].label}${zh ? '：' : ': '}${x.v === 'y' ? zh ? '同意' : 'agree' : zh ? '不同意' : 'disagree'}${x.note.trim() ? zh ? `（${x.note.trim()}）` : ` (${x.note.trim()})` : ''}`).join(zh ? '；' : '; ');
    }
    return null;
  }
  const fill = (b, st, segs) => { let out = ''; for (const s of segs ?? []) { const v = typeof s === 'string' ? s : value(b, st, s.r); if (v == null) return null; out += v; } return out; };
  // 算式：后缀式，数、引用、+ - * /
  function calc(b, st, expr) {
    const k = [];
    for (const t of expr) {
      if (typeof t === 'number') k.push(t);
      else if (typeof t === 'object') { const v = parseFloat(st.form[t.r]); k.push(Number.isFinite(v) ? v : NaN); }
      else { const y = k.pop(), x = k.pop(); k.push(t === '+' ? x + y : t === '-' ? x - y : t === '*' ? x * y : y === 0 ? NaN : x / y); }
    }
    return k[0];
  }

  // ---------- 画 ----------
  const T = (b, t) => b.tr?.[t] ?? t ?? '';
  const rich = (b, t) => String(t ?? '').split('\n').map(l => T(b, l)).join('\n');
  const mdOf = t => { const n = now; now = null; try { return md(t); } finally { now = n; } };
  const ib = (act, ic, tip, more = '') => `<button class="icon-btn" data-a="${act}" aria-label="${tip}" data-tip="${tip}" ${more}>${icon(ic)}</button>`;
  const line = (b, t) => inline(T(b, t));
  const head = (b, p, right = '') => p.title || right ? `<div class="ab-h"><b>${line(b, p.title)}</b>${right}</div>` : '';
  const extra = (b, p) => p.text ? `<div class="ab-x">${mdOf(rich(b, p.text))}</div>` : '';
  const COLORS = 6, cv = i => `var(--c${i % COLORS + 1})`;

  function field(b, st, f, k) {
    const v = st.form[f.name] ?? '', id = `f-${b.key}-${k}`, attr = `data-f="${esc(f.name)}" id="${id}"`, u = f.unit ? `<span class="ab-u">${esc(T(b, f.unit))}</span>` : '';
    const nm = `<label for="${id}" id="${id}-l">${line(b, f.name)}</label>`;
    if (f.kind === 'range') return `${nm}<div class="ab-c"><input type="range" ${attr} min="${f.min}" max="${f.max}" step="${f.step}" value="${esc(v)}"><input type="number" class="ab-n" data-f="${esc(f.name)}" min="${f.min}" max="${f.max}" step="${f.step}" value="${esc(v)}" aria-labelledby="${id}-l">${u}</div>`;
    if (f.kind === 'num') return `${nm}<div class="ab-c"><input type="number" class="ab-n" step="any" ${attr} value="${esc(v)}">${u}</div>`;
    if (f.kind === 'toggle') return `<span id="${id}-l">${line(b, f.name)}</span><div class="ab-c"><button class="ab-sw" role="switch" aria-checked="${v === 'on'}" aria-labelledby="${id}-l" data-a="toggle" data-f="${esc(f.name)}"><i></i></button></div>`;
    if (f.kind === 'choice') return f.opts.length > 6 || f.opts.join('').length > 48
      ? `${nm}<div class="ab-c"><select ${attr}>${f.opts.map(o => `<option value="${esc(o)}" ${o === v ? 'selected' : ''}>${esc(T(b, o))}</option>`).join('')}</select></div>`
      : `<span id="${id}-l">${line(b, f.name)}</span><div class="ab-c"><div class="ab-seg" role="radiogroup" aria-labelledby="${id}-l">${f.opts.map(o => `<button role="radio" aria-checked="${o === v}" data-a="seg" data-f="${esc(f.name)}" data-v="${esc(o)}">${esc(T(b, o))}</button>`).join('')}</div></div>`;
    if (f.kind === 'long') return `${nm}<div class="ab-c"><textarea rows="3" ${attr}>${esc(v)}</textarea></div>`;
    return `${nm}<div class="ab-c"><input type="${f.kind === 'date' ? 'date' : 'text'}" ${attr} value="${esc(v)}"></div>`;
  }

  const DRAW = {
    md: (b, st, p) => (p.title ? `<div class="ab-h"><b>${line(b, p.title)}</b></div>` : '') + mdOf(rich(b, p.text)),
    raw: (b, st, p) => mdOf('```\n' + p.text + '\n```'),
    form: (b, st, p, k) => head(b, p, p.fields.some(f => f.kind !== 'text' && f.kind !== 'long') ? ib('reset', 'reset', _t('恢复默认值')) : '') + `<div class="ab-form">${p.fields.map((f, i) => field(b, st, f, `${k}-${i}`)).join('')}</div>` + extra(b, p),
    pick: (b, st, p) => head(b, p, p.one || p.items.length < 4 ? '' : `<button class="link" data-a="all" data-id="${esc(p.id)}">${_t('全选')}</button>`)
      + `<div class="ab-list" role="${p.one ? 'radiogroup' : 'group'}" aria-label="${esc(T(b, p.title))}">${p.items.map((x, i) => { const on = !!st.pick[p.id]?.includes(i); return `<button class="ab-row" role="${p.one ? 'radio' : 'checkbox'}" aria-checked="${on}" data-a="${p.one ? 'one' : 'tick'}" data-id="${esc(p.id)}" data-i="${i}"><em></em><span>${line(b, x.label)}</span>${x.note ? `<small>${line(b, x.note)}</small>` : ''}</button>`; }).join('')}</div>` + extra(b, p),
    compare: (b, st, p) => {
      const keys = [...new Set(p.items.flatMap(x => (x.cells ?? []).map(c => c[0])))], cell = (x, k) => x.cells?.find(c => c[0] === k)?.[1], col = p.items.length;
      return head(b, p) + `<div class="ab-scroll"><div class="ab-cmp" role="radiogroup" aria-label="${esc(T(b, p.title))}" style="--n:${col}">${p.items.map((x, i) => `<button class="ab-opt" role="radio" aria-checked="${!!st.pick[p.id]?.includes(i)}" data-a="one" data-id="${esc(p.id)}" data-i="${i}"><span class="ab-on"><em></em><b>${line(b, x.label)}</b>${x.on ? `<i class="ab-rec">${_t('推荐')}</i>` : ''}</span>${keys.map(k => `<span class="ab-kv"><small>${line(b, k)}</small><span>${cell(x, k) ? line(b, cell(x, k)) : '—'}</span></span>`).join('')}${x.note ? `<span class="ab-note">${line(b, x.note)}</span>` : ''}</button>`).join('')}</div></div>` + extra(b, p);
    },
    review: (b, st, p) => head(b, p, `<button class="link" data-a="yes" data-id="${esc(p.id)}">${_t('全部同意')}</button>`) + `<div class="ab-list">${p.items.map((x, i) => {
      const s = st.review[p.id]?.[i] ?? {v: '', note: ''};
      return `<div class="ab-rv" data-v="${s.v}"><div class="ab-rt"><span>${line(b, x.label)}</span>${x.note ? `<small>${line(b, x.note)}</small>` : ''}<input type="text" data-r="${esc(p.id)}" data-i="${i}" value="${esc(s.note)}" placeholder="${_t('写一句意见（可不写）')}" aria-label="${_t('意见')}"></div>
        <div class="ab-yn" role="radiogroup" aria-label="${esc(T(b, x.label))}"><button class="icon-btn" role="radio" aria-checked="${s.v === 'y'}" data-a="rv" data-id="${esc(p.id)}" data-i="${i}" data-v="y" aria-label="${_t('同意')}" data-tip="${_t('同意')}">${icon('check')}</button><button class="icon-btn" role="radio" aria-checked="${s.v === 'n'}" data-a="rv" data-id="${esc(p.id)}" data-i="${i}" data-v="n" aria-label="${_t('不同意')}" data-tip="${_t('不同意')}">${icon('x')}</button></div></div>`;
    }).join('')}</div>` + extra(b, p),
    rank: (b, st, p) => head(b, p) + `<ol class="ab-rank" data-id="${esc(p.id)}">${(st.rank[p.id] ?? []).map(i => { const x = p.items[i]; return !x ? '' : `<li data-i="${i}"><i class="ab-grip" aria-hidden="true"></i><span>${line(b, x.label)}</span>${x.note ? `<small>${line(b, x.note)}</small>` : ''}${ib('rup', 'up', _t('上移'))}${ib('rdown', 'down', _t('下移'))}</li>`; }).join('')}</ol>` + extra(b, p),
    buttons: (b, st, p) => head(b, p) + `<div class="ab-btns">${p.items.map((x, i) => `<button class="ghost sm" data-a="say" data-p="${esc(p._k)}" data-i="${i}">${line(b, x.label)}</button>`).join('')}</div>` + extra(b, p),
    run: (b, st, p) => head(b, p) + `<div class="ab-list">${p.items.map((x, i) => `<div class="ab-run"><div>${x.note ? `<small>${line(b, x.note)}</small>` : ''}<code>${esc(x.label)}</code></div>${ib('copy', 'copy', _t('复制'), `data-c="${esc(x.label)}"`)}${ib('run', 'play', x.risky ? _t('在这个任务的终端里运行（会再确认一次）') : _t('在这个任务的终端里运行'), `data-c="${esc(x.label)}" ${x.risky ? 'data-risky="1"' : ''}`)}</div>`).join('')}</div>`,
    stats: (b, st, p) => head(b, p) + `<div class="ab-stats">${p.items.map((x, i) => `<div><small>${line(b, x.label)}</small><b ${x.val?.expr ? `data-x="${esc(p._k)}:${i}"` : ''}>${x.val?.expr ? '' : line(b, x.val)}</b>${x.note ? `<span>${line(b, x.note)}</span>` : ''}</div>`).join('')}</div>` + extra(b, p),
    kv: (b, st, p) => head(b, p) + `<dl class="ab-kvs">${p.items.map((x, i) => `<dt>${line(b, x.label)}</dt><dd><span ${x.val?.expr ? `data-x="${esc(p._k)}:${i}"` : ''}>${x.val?.expr ? '' : line(b, x.val)}</span>${x.pct != null ? `<i class="ab-bar"><i style="width:${x.pct}%"></i></i>` : ''}${x.note ? `<small>${line(b, x.note)}</small>` : ''}</dd>`).join('')}</dl>` + extra(b, p),
    steps: (b, st, p) => head(b, p) + `<ol class="ab-steps">${p.items.map(x => `<li class="${x.s}"><i>${{done: icon('check'), bad: icon('x')}[x.s] ?? ''}</i><span>${line(b, x.label)}</span>${x.note ? `<small>${line(b, x.note)}</small>` : ''}</li>`).join('')}</ol>` + extra(b, p),
    note: (b, st, p) => `<div class="ab-tip ${p.kind}">${icon({ok: 'check', warn: 'alert', bad: 'alert'}[p.kind] ?? 'help')}<div>${p.title ? `<b>${line(b, p.title)}</b>` : ''}${p.text ? mdOf(rich(b, p.text)) : ''}</div></div>`,
    images: (b, st, p) => head(b, p) + `<div class="ab-imgs">${p.items.map(x => { const f = absOf(x.label); return `<figure><a class="imgcard" href="#" data-file="${esc(x.label)}" data-tip="${esc(f)}"><img loading="lazy" src="${esc(fileSrc(f))}" alt="${esc(T(b, x.note))}"></a><figcaption>${x.note ? line(b, x.note) : esc(f.split('/').pop())}</figcaption></figure>`; }).join('')}</div>` + extra(b, p),
    html: (b, st, p) => `<div class="ab-html" data-p="${esc(p._k)}" style="--h:${p.height ?? 320}px"><button class="ghost sm" data-a="html" data-p="${esc(p._k)}">${icon('play')}${p.title ? line(b, p.title) : _t('打开这个小页面')}</button><small>${_t('不能联网，也不能替你发送内容')}</small></div>`,
    flow: (b, st, p) => head(b, p) + `<div class="ab-scroll">${flow(b, p)}</div>` + extra(b, p),
    chart: (b, st, p) => head(b, p, (p.unit ? `<small>${esc(T(b, p.unit))}</small>` : '') + ib('tbl', 'table', _t('看数据表'), `data-p="${esc(p._k)}" aria-pressed="${!!st.ui['t' + p._k]}"`)) + `<div class="ab-chart" data-p="${esc(p._k)}"></div>` + extra(b, p),
    group: (b, st, p) => {
      const kids = x => x.parts.map((q, j) => part(b, st, q, j)).join('');
      if (p.kind === 'cols') return `<div class="ab-cols">${p.panes.map(x => `<div>${x.title ? `<div class="ab-h"><b>${line(b, x.title)}</b></div>` : ''}${kids(x)}</div>`).join('')}</div>`;
      if (p.kind === 'fold') return p.panes.map((x, i) => `<details class="ab-fold" data-u="d${p._k}-${i}" ${st.ui[`d${p._k}-${i}`] ? 'open' : ''}><summary>${icon('right')}<span>${line(b, x.title || _t('详情'))}</span></summary><div>${kids(x)}</div></details>`).join('');
      const on = Math.min(st.ui['t' + p._k] ?? 0, p.panes.length - 1);
      return `<div class="ab-tabs"><div role="tablist">${p.panes.map((x, i) => `<button role="tab" aria-selected="${i === on}" tabindex="${i === on ? 0 : -1}" data-a="tab" data-p="${esc(p._k)}" data-i="${i}">${line(b, x.title || String(i + 1))}</button>`).join('')}</div>${p.panes.map((x, i) => `<div role="tabpanel" ${i === on ? '' : 'hidden'}>${kids(x)}</div>`).join('')}</div>`;
    },
  };
  const part = (b, st, p) => `<div class="ab-p pt-${p.t}" data-k="${p._k}">${(DRAW[p.t] ?? DRAW.raw)(b, st, p, p._k)}</div>`;
  // 给每一处一个编号，按编号找回数据
  const number = (parts, pre, all) => parts.forEach((p, i) => { p._k = pre + i; all.set(p._k, p); p.panes?.forEach((x, j) => number(x.parts, `${p._k}_${j}_`, all)); });

  // ---------- 流程图：后端已经排好第几列第几行 ----------
  let pen = null;
  const wide = (t, font = '13px -apple-system,"PingFang SC",sans-serif') => { pen ??= document.createElement('canvas').getContext('2d'); pen.font = font; return pen.measureText(t).width; };
  function flow(b, p) {
    const cols = Math.max(...p.nodes.map(n => n.col)) + 1, rows = Math.max(...p.nodes.map(n => n.row)) + 1;
    const w = Array.from({length: cols}, (_, c) => Math.max(...p.nodes.filter(n => n.col === c).map(n => Math.min(180, Math.max(64, wide(T(b, n.label)) + 28))), 0));
    // 箭头上的字放得下：这两列之间按最长的那句留宽
    const gap = Array.from({length: cols}, (_, c) => Math.max(44, ...p.edges.filter(e => p.nodes[e.a].col === c && p.nodes[e.b].col === c + 1 && e.label).map(e => Math.min(170, wide(T(b, e.label), '12px -apple-system,"PingFang SC",sans-serif') + 28))));
    const x = []; let at = p.edges.some(e => p.nodes[e.b].col === 0) ? 16 : 1; for (let c = 0; c < cols; c++) { x[c] = at; at += w[c] + (c < cols - 1 ? gap[c] : 0); }
    const H = 40, G = 22, tall = Array.from({length: cols}, (_, c) => p.nodes.filter(n => n.col === c).length), full = rows * (H + G) - G;
    const y = n => 8 + (full - (tall[n.col] * (H + G) - G)) / 2 + n.row * (H + G);
    const back = p.edges.filter(e => p.nodes[e.b].col <= p.nodes[e.a].col), h = 8 + full + (back.length ? 14 + back.length * 18 : 8);
    let k = 0; const labels = [];
    const paths = p.edges.map(e => {
      const a = p.nodes[e.a], z = p.nodes[e.b], x1 = x[a.col] + w[a.col], y1 = y(a) + H / 2, x2 = x[z.col], y2 = y(z) + H / 2, t = T(b, e.label);
      if (z.col > a.col) {
        const m = (x2 - x1) / 2;
        if (t) labels.push(`<span class="ab-el" style="left:${x1 + m}px;top:${(y1 + y2) / 2}px;max-width:${Math.max(40, x2 - x1 - 18)}px" title="${esc(t)}">${esc(t)}</span>`);
        return `<path d="M${x1} ${y1}C${x1 + m} ${y1} ${x2 - m} ${y2} ${x2 - 5} ${y2}"/><path class="hd" d="M${x2 - 7} ${y2 - 4}L${x2 - 1} ${y2}L${x2 - 7} ${y2 + 4}"/>`;
      }
      // 往回走的：从下面绕过去
      // 下面还有别的框挡着的，从侧面出去、从侧面进来
      const under = n => n.row < tall[n.col] - 1, sa = under(a), sz = under(z);
      const d = 8 + full + 14 + k++ * 18, xa = sa ? x[a.col] + w[a.col] + 12 : x[a.col] + w[a.col] / 2 + 6, xz = sz ? x[z.col] - 14 : x[z.col] + w[z.col] / 2 - 6, yz = y(z) + H;
      if (t) labels.push(`<span class="ab-el" style="left:${(xa + xz) / 2}px;top:${d}px;max-width:200px" title="${esc(t)}">${esc(t)}</span>`);
      const from = sa ? `M${xa - 12} ${y(a) + H / 2}H${xa}` : `M${xa} ${y(a) + H}`;
      if (sz) return `<path d="${from}V${d - 6}Q${xa} ${d} ${xa - 6} ${d}H${xz + 6}Q${xz} ${d} ${xz} ${d - 6}V${y(z) + H / 2}H${x[z.col] - 5}"/><path class="hd" d="M${x[z.col] - 7} ${y(z) + H / 2 - 4}L${x[z.col] - 1} ${y(z) + H / 2}L${x[z.col] - 7} ${y(z) + H / 2 + 4}"/>`;
      return `<path d="${from}V${d - 6}Q${xa} ${d} ${xa + (xz < xa ? -6 : 6)} ${d}H${xz + (xz < xa ? 6 : -6)}Q${xz} ${d} ${xz} ${d - 6}V${yz + 5}"/><path class="hd" d="M${xz - 4} ${yz + 7}L${xz} ${yz + 1}L${xz + 4} ${yz + 7}"/>`;
    }).join('');
    const say = p.edges.map(e => `${T(b, p.nodes[e.a].label)} → ${T(b, p.nodes[e.b].label)}${e.label ? `（${T(b, e.label)}）` : ''}`).join('；');
    at += 14; return `<div class="ab-flowbox" role="img" aria-label="${esc(say)}" style="width:${at + 1}px;height:${h}px"><svg width="${at + 1}" height="${h}" aria-hidden="true">${paths}</svg>${p.nodes.map(n => `<span class="ab-nd" style="left:${x[n.col]}px;top:${y(n)}px;width:${w[n.col]}px;height:${H}px" title="${esc(T(b, n.label))}"><span>${esc(T(b, n.label))}</span></span>`).join('')}${labels.join('')}</div>`;
  }

  // ---------- 图表 ----------
  const short = v => { const a = Math.abs(v), f = (x, u) => `${+(v / x).toFixed(1)}${u}`; return a >= 1e8 && LANG !== 'en' ? f(1e8, '亿') : a >= 1e4 && LANG !== 'en' ? f(1e4, '万') : a >= 1e6 ? f(1e6, 'M') : a >= 1e4 ? f(1e3, 'K') : show(v); };
  const nice = m => { const p = 10 ** Math.floor(Math.log10(m || 1)), x = m / p; return (x <= 1 ? 1 : x <= 2 ? 2 : x <= 2.5 ? 2.5 : x <= 5 ? 5 : 10) * p; };
  function chartTable(b, p) {
    const u = T(b, p.unit), sum = p.kind === 'share' ? p.series[0].v.reduce((a, v) => a + (v ?? 0), 0) : 0;
    return `<div class="tbl"><table><thead><tr><th></th>${p.series.map((s, i) => `<th>${esc(T(b, s.name) || u || _t('数值'))}</th>`).join('')}${sum ? `<th>${_t('占比')}</th>` : ''}</tr></thead><tbody>${p.x.map((x, i) => `<tr><td>${esc(T(b, x))}</td>${p.series.map(s => `<td>${s.v[i] == null ? '—' : show(s.v[i])}</td>`).join('')}${sum ? `<td>${Math.round((p.series[0].v[i] ?? 0) / sum * 100)}%</td>` : ''}</tr>`).join('')}</tbody></table></div>`;
  }
  const legend = (b, p) => p.series.length < 2 ? '' : `<div class="ab-lg">${p.series.map((s, i) => `<span><i style="background:${cv(i)}"></i>${esc(T(b, s.name) || `${i + 1}`)}</span>`).join('')}</div>`;
  function share(b, p) {
    let l = p.x.map((x, i) => ({n: T(b, x), v: p.series[0].v[i] ?? 0})).sort((a, z) => z.v - a.v);
    if (l.length > COLORS) l = [...l.slice(0, COLORS - 1), {n: _t('其他'), v: l.slice(COLORS - 1).reduce((a, x) => a + x.v, 0)}];
    const sum = l.reduce((a, x) => a + x.v, 0) || 1;
    return `<div class="ab-share">${l.filter(x => x.v > 0).map(x => `<i style="flex:${x.v} 1 0;background:${cv(l.indexOf(x))}" data-tip="${esc(x.n)}" data-tip-sub="${show(x.v)} ${esc(T(b, p.unit))} · ${Math.round(x.v / sum * 100)}%"></i>`).join('')}</div>
      <div class="ab-sl">${l.map((x, i) => `<span><i style="background:${cv(i)}"></i><span>${esc(x.n)}</span><b>${Math.round(x.v / sum * 100)}%</b><small>${show(x.v)} ${esc(T(b, p.unit))}</small></span>`).join('')}</div>`;
  }
  function plot(b, p, W) {
    const n = p.x.length, stack = p.kind === 'stack', bars = p.kind !== 'line', H = 208, B = 24, TP = 14;
    const tops = p.x.map((_, i) => stack ? p.series.reduce((a, s) => a + (s.v[i] ?? 0), 0) : Math.max(...p.series.map(s => s.v[i] ?? -Infinity)));
    const lows = p.series.flatMap(s => s.v.filter(v => v != null));
    let hi = Math.max(...tops.filter(Number.isFinite)), lo = Math.min(...lows);
    if (bars || lo >= 0 && lo < hi * .6) lo = Math.min(0, lo);
    if (bars) hi = Math.max(0, hi);
    if (hi === lo) hi = lo + 1;
    const st = nice((hi - lo) / 4); lo = Math.floor(lo / st) * st; hi = Math.ceil(hi / st - 1e-9) * st;
    const ticks = []; for (let v = lo; v <= hi + st / 2; v += st) ticks.push(num(v));
    const L = Math.ceil(Math.max(...ticks.map(t => wide(short(t), '11px -apple-system,sans-serif')))) + 10, R = bars ? 4 : 12, iw = Math.max(40, W - L - R), ih = H - B - TP;
    const Y = v => TP + ih - (v - lo) / (hi - lo) * ih, X = i => bars ? L + (i + .5) * iw / n : L + (n === 1 ? iw / 2 : i * iw / (n - 1));
    const labW = Math.max(...p.x.map(x => wide(T(b, x), '11px -apple-system,"PingFang SC",sans-serif'))) + 12, every = Math.max(1, Math.ceil(Math.min(labW, 96) / (iw / Math.max(1, bars ? n : n - 1))));
    let g = ticks.map(t => `<line class="${t === 0 ? 'z' : 'g'}" x1="${L}" x2="${W - R}" y1="${Y(t)}" y2="${Y(t)}"/><text x="${L - 8}" y="${Y(t) + 4}" text-anchor="end">${short(t)}</text>`).join('');
    g += p.x.map((x, i) => i % every || (i > n - 1 - every && i !== n - 1 && !bars && n - 1 - i < every * .7) ? '' : `<text x="${X(i)}" y="${H - 6}" text-anchor="${!bars && i === 0 ? 'start' : !bars && i === n - 1 ? 'end' : 'middle'}">${esc(clip(T(b, x), Math.max(36, iw / n * every - 8)))}</text>`).join('');
    if (bars) {
      const slot = iw / n, m = stack ? 1 : p.series.length, bw = Math.max(2, Math.min(24, (slot * .72 - (m - 1) * 2) / m));
      const cap = (x, y0, y1, c, round) => { const up = y1 <= y0, h = Math.abs(y0 - y1), r = round ? Math.min(4, bw / 2, h) : 0, d = up ? 1 : -1; return h < .5 ? '' : `<path style="fill:${c}" d="M${x} ${y0}V${y1 + d * r}Q${x} ${y1} ${x + r} ${y1}H${x + bw - r}Q${x + bw} ${y1} ${x + bw} ${y1 + d * r}V${y0}Z"/>`; };
      p.x.forEach((_, i) => {
        if (stack) {
          let acc = 0; const last = p.series.findLastIndex(s => (s.v[i] ?? 0) > 0);
          p.series.forEach((s, j) => { const v = s.v[i] ?? 0; if (v <= 0) return; const y0 = Y(acc) - (acc ? 2 : 0); acc += v; g += cap(X(i) - bw / 2, y0, Math.min(y0, Y(acc)), cv(j), j === last); });
        } else p.series.forEach((s, j) => { const v = s.v[i]; if (v == null) return; const x = X(i) - (m * bw + (m - 1) * 2) / 2 + j * (bw + 2); g += cap(x, Y(0), Y(v), cv(j), true); if (m === 1 && n <= 12 && wide(short(v), '11px sans-serif') < slot - 4) g += `<text class="v" x="${x + bw / 2}" y="${Y(v) + (v < 0 ? 13 : -5)}" text-anchor="middle">${short(v)}</text>`; });
      });
    } else p.series.forEach((s, j) => {
      let d = '', on = false; s.v.forEach((v, i) => { if (v == null) { on = false; return; } d += `${on ? 'L' : 'M'}${X(i).toFixed(1)} ${Y(v).toFixed(1)}`; on = true; });
      const e = s.v.findLastIndex(v => v != null);
      g += `<path class="ln" style="stroke:${cv(j)}" d="${d}"/>` + (n <= 2 || s.v.some((v, i) => v != null && i < e && s.v[i - 1] == null && s.v[i + 1] == null) || s.v.filter(v => v != null).length < 3 ? s.v.map((v, i) => v == null || n > 2 && i !== e && (s.v[i - 1] != null || s.v[i + 1] != null) ? '' : `<circle class="pt" style="fill:${cv(j)}" cx="${X(i)}" cy="${Y(v)}" r="4"/>`).join('') : `<circle class="pt" style="fill:${cv(j)}" cx="${X(e)}" cy="${Y(s.v[e])}" r="4"/>`);
    });
    const rows = i => p.series.map((s, j) => `<span><i style="background:${cv(j)}"></i>${esc(T(b, s.name))}<b>${s.v[i] == null ? '—' : show(s.v[i])} ${esc(T(b, p.unit))}</b></span>`).join('');
    const hits = p.x.map((x, i) => { const a = i ? (X(i - 1) + X(i)) / 2 : L, z = i < n - 1 ? (X(i) + X(i + 1)) / 2 : W - R; return `<rect class="hit" data-h="${i}" data-hx="${X(i)}" x="${a}" y="${TP}" width="${Math.max(1, z - a)}" height="${ih}"/>`; }).join('');
    return {html: `${legend(b, p)}<div class="ab-plot"><svg width="${W}" height="${H}" role="img" aria-label="${esc(T(b, p.title) || _t('图表'))}">${g}<line class="ch" y1="${TP}" y2="${TP + ih}" hidden/>${hits}</svg><div class="ab-tt" hidden></div></div>`, rows};
  }
  const clip = (t, w) => { const f = '11px -apple-system,"PingFang SC",sans-serif'; if (wide(t, f) <= w) return t; while (t.length > 1 && wide(t + '…', f) > w) t = t.slice(0, -1); return t + '…'; };
  function charts(el, W) {
    const {b, st, all} = el._ade;
    el.querySelectorAll('.ab-chart').forEach(c => {
      const p = all.get(c.dataset.p), w = Math.floor(c.clientWidth); if (!p || !w) return;
      if (c._w === w && W !== true) return; c._w = w;
      if (st.ui['t' + p._k]) { c.innerHTML = chartTable(b, p); return; }
      if (p.kind === 'share') { c.innerHTML = share(b, p); return; }
      const {html, rows} = plot(b, p, w); c.innerHTML = html;
      const svg = c.querySelector('svg'), tt = c.querySelector('.ab-tt'), ch = c.querySelector('.ch');
      svg.onpointermove = e => {
        const h = e.target.closest?.('.hit'); if (!h) return svg.onpointerleave();
        const i = +h.dataset.h, x = +h.dataset.hx;
        if (tt._i !== i) { tt._i = i; tt.innerHTML = `<em>${esc(T(b, p.x[i]))}</em>${rows(i)}`; }
        tt.hidden = false; ch.removeAttribute('hidden'); ch.setAttribute('x1', x); ch.setAttribute('x2', x);
        const t = tt.offsetWidth; tt.style.left = `${Math.max(0, Math.min(w - t, x + (x > w / 2 ? -t - 10 : 10)))}px`;
      };
      svg.onpointerleave = () => { tt.hidden = true; ch.setAttribute('hidden', ''); };
    });
  }
  const seen = new ResizeObserver(l => l.forEach(x => charts(x.target)));

  // ---------- 一整块 ----------
  const sendable = b => b.send?.length > 0;
  // 这一块里有没有要用户操作的（和后端 blocks::asks 一样）
  const hasButtons = ps => ps.some(p => p.t === 'buttons' || p.panes?.some(x => hasButtons(x.parts)));
  const asks = b => sendable(b) || hasButtons(b.parts);
  // 快捷按钮里已经带上了表单的值：不用再另给一个「发送」
  const selfSent = all => [...all.values()].some(p => p.t === 'buttons' && p.items.some(x => x.say?.some(s => typeof s === 'object')));
  // 它问完以后你已经说了别的：这一块过去了，不能再点（要改主意点「重新选择」）
  // 或者后面又问了一遍同样的事：以那边为准
  const past = el => { const {b} = el._ade; return !!(b.done || b.newer) && !b.sent && !el._again && asks(b); };
  const LOCKS = /\bpt-(form|pick|compare|review|rank|buttons)\b/;
  function foot(el) {
    const {b, st, all} = el._ade, f = el.querySelector('.ab-f'); if (!f) return;
    const text = fill(b, st, b.send), sent = b.sent && !el._again, busy = el._busy, over = past(el);
    const sig = [text, sent, busy, b.done, b.newer, over].join('\u0001'); if (f._sig === sig) return; f._sig = sig;
    const acted = f.contains(document.activeElement) ? document.activeElement.dataset.a : null;
    f.innerHTML = sent ? `<span class="ab-ok">${icon('check')}${_t('已发送')}</span><span class="ab-pv"></span>${sendable(b) ? ib('again', 'pencil', _t('改一下再发')) : ''}`
      : over ? `<span class="ab-pv">${b.newer ? _t('下面有更新的一份，在那边选') : _t('已经接着往下聊了，这里不用再选')}</span>${ib('again', 'pencil', _t('重新选择'))}`
      : selfSent(all) || !sendable(b) ? '' : `<span class="ab-pv" title="${esc(text ?? '')}">${text == null ? _t('还没选完') : esc(text)}</span>${ib('put', 'pencil', _t('放进输入框'), text == null ? 'disabled' : '')}<button class="${b.done ? 'ghost' : 'primary'} sm" data-a="send" ${text == null || busy ? 'disabled' : ''}>${busy ? `<i class="spin"></i>` : ''}${_t('发送')}</button>`;
    f.hidden = !f.innerHTML;
    if (acted) f.querySelector(`[data-a="${acted}"]`)?.focus();
  }
  // 只改算出来的数和按钮，不重画：正在打字、正在拖都不受影响
  function sync(el) {
    const {b, st, all} = el._ade;
    el.querySelectorAll('[data-x]').forEach(x => { const [k, i] = x.dataset.x.split(':'), v = all.get(k).items[i].val, t = unitOf(show(calc(b, st, v.expr)), T(b, v.unit)); if (x.textContent !== t) x.textContent = t; });
    el.querySelectorAll('[data-a="say"]').forEach(x => { const s = fill(b, st, all.get(x.dataset.p).items[x.dataset.i].say); x.disabled = s == null || !!el._busy || past(el); x.title = s ?? ''; x.classList.toggle('on', !!b.sent && b.sent.text === s && !el._again); });
    const over = past(el), sent = !!b.sent && !el._again;
    el.classList.toggle('sent', sent); el.classList.toggle('over', over); el.classList.toggle('still', sent || over);
    el.querySelectorAll('.ab-p').forEach(x => { if (LOCKS.test(x.className)) x.inert = over || sent && !x.classList.contains('pt-buttons'); });
    el.querySelectorAll('.ab-sw').forEach(x => { x.dataset.say = x.getAttribute('aria-checked') === 'true' ? _t('开') : _t('关'); });
    foot(el);
  }
  function draw(el) {
    const {b, st, all} = el._ade; all.clear(); number(b.parts, '', all);
    el.innerHTML = b.parts.map(p => part(b, st, p)).join('') + '<div class="ab-f" hidden></div>';
    el._drawn = JSON.stringify(b.tr ?? 0);
    sync(el); charts(el, true);
  }
  const touch = el => { el._ade.st.edited = true; save(el._k, el._ade.st); sync(el); };
  function live(k) {
    const b = known.get(k); let el = nodes.get(k);
    if (!el) {
      el = Object.assign(document.createElement('div'), {className: 'ade-b', _k: k});
      el.dataset.b = k;
      const kept = load()[k], st = fresh(b);
      if (kept) for (const x of ['form', 'pick', 'review', 'rank', 'ui']) Object.assign(st[x], kept[x]);
      el._ade = {b, st, all: new Map()}; nodes.set(k, el); draw(el); seen.observe(el);
      if (nodes.size > 60) for (const [q, n] of nodes) if (q !== k && !n.isConnected && nodes.size > 60) { seen.unobserve(n); nodes.delete(q); }
    } else if (el._ade.b !== b) {
      el._ade.b = b;
      if (b.sent?.at !== el._sentAt) el._again = false;
      // 译文到了才整块重画
      if (el._drawn !== JSON.stringify(b.tr ?? 0) && !el.contains(document.activeElement)) draw(el); else { el._ade.all.clear(); number(b.parts, '', el._ade.all); sync(el); }
    }
    el._sentAt = b.sent?.at;
    return el;
  }

  // ---------- 接到对话里 ----------
  // 画一条消息之前：告诉 md() 这条里有哪些组件
  const begin = (id, m) => { now = m?.ade?.length ? {id, by: new Map(m.ade.map(b => [b.key.split('-').at(-1), b]))} : null; };
  const end = () => { now = null; };
  const place = src => {
    const b = now?.by.get(hash(src)); if (!b?.parts.length) return null;
    const k = `${now.id}|${b.key}`, old = known.get(k);
    if (old?.sent && !b.sent && Date.now() - old.sent.at < 15_000) b.sent = old.sent;   // 刚发出去，后端那份还没跟上
    if (!old || JSON.stringify([old.sent, old.done, old.newer, old.tr]) !== JSON.stringify([b.sent, b.done, b.newer, b.tr])) known.set(k, b);
    return `<div class="ade-b" data-b="${esc(k)}"></div>`;
  };
  // 占位换成活的节点；原来就在的不动
  const mount = box => box.querySelectorAll('.ade-b[data-b]').forEach(x => { if (!known.has(x.dataset.b)) return; const el = live(x.dataset.b); if (el !== x) x.replaceWith(el); if (!el._w) charts(el); });
  // 原地换内容，组件节点不离开页面（一离开，正在打的字就断了）
  function morph(cur, next) {
    if (!cur.querySelector('.ade-b')) { if (cur.innerHTML !== next.innerHTML) cur.innerHTML = next.innerHTML; return; }
    const want = [...next.childNodes]; let c = cur.firstChild;
    const key = n => n.nodeType === 1 && n.classList.contains('ade-b') ? n.dataset.b : null;
    for (const w of want) {
      const k = key(w);
      if (k) { let f = c; while (f && key(f) !== k) f = f.nextSibling; if (f) { while (c !== f) { const n = c.nextSibling; c.remove(); c = n; } c = f.nextSibling; continue; } cur.insertBefore(w, c); continue; }
      if (c && !key(c) && c.nodeType === w.nodeType) {
        const n = c.nextSibling;
        if (!c.isEqualNode(w)) { if (c.nodeType === 1 && c.nodeName === w.nodeName && c.querySelector('.ade-b')) { for (const a of [...w.attributes]) c.setAttribute(a.name, a.value); morph(c, w); } else c.replaceWith(w); }
        c = n; continue;
      }
      cur.insertBefore(w, c);
    }
    while (c) { const n = c.nextSibling; c.remove(); c = n; }
  }
  // 整段重画时组件会先被拿下来再放回去：正在用的那个控件把光标还给它
  function keep() {
    const a = document.activeElement, el = a?.closest?.('.ade-b'); if (!el) return () => {};
    let s = null; try { s = [a.selectionStart, a.selectionEnd]; } catch {}
    return () => { if (el.isConnected && document.activeElement !== a && el.contains(a)) { a.focus({preventScroll: true}); if (s?.[0] != null) try { a.setSelectionRange(...s); } catch {} } };
  }

  // ---------- 操作 ----------
  async function deliver(el, text) {
    const id = el._k.split('|')[0], key = el._ade.b.key;
    if (!text || el._busy) return;
    // 它正用选项卡片问你：这时发过去会被当成那个问题的回答
    if (asking?.id === id || shownMenu?.id === id) return toast(_t('先回答下面卡片里的问题，再发这个'));
    el._busy = true; sync(el);
    const ok = await sendReply(id, text).catch(() => false);
    el._busy = false;
    if (ok) {
      const sent = {text, at: Date.now()};
      el._ade.b = {...el._ade.b, sent}; known.set(el._k, el._ade.b); el._again = false; el._sentAt = sent.at;
      invoke('ade_sent', {id, key, text}).catch(() => {});
    }
    sync(el);
  }
  const ACT = {
    toggle: (el, a, st) => { const on = a.getAttribute('aria-checked') !== 'true'; a.setAttribute('aria-checked', on); st.form[a.dataset.f] = on ? 'on' : 'off'; touch(el); },
    seg: (el, a, st) => { radio(a); st.form[a.dataset.f] = a.dataset.v; touch(el); },
    tick: (el, a, st) => { const on = a.getAttribute('aria-checked') !== 'true', i = +a.dataset.i; a.setAttribute('aria-checked', on); const l = new Set(st.pick[a.dataset.id]); on ? l.add(i) : l.delete(i); st.pick[a.dataset.id] = [...l].sort((x, y) => x - y); touch(el); },
    one: (el, a, st) => { radio(a); st.pick[a.dataset.id] = [+a.dataset.i]; touch(el); },
    all: (el, a, st) => { const l = [...a.closest('.ab-p').querySelectorAll('.ab-row')], on = l.some(x => x.getAttribute('aria-checked') !== 'true'); l.forEach(x => x.setAttribute('aria-checked', on)); st.pick[a.dataset.id] = on ? l.map((_, i) => i) : []; a.textContent = on ? _t('全不选') : _t('全选'); touch(el); },
    rv: (el, a, st) => { const x = st.review[a.dataset.id][a.dataset.i], v = x.v === a.dataset.v ? '' : a.dataset.v; x.v = v; a.parentElement.querySelectorAll('button').forEach(b => b.setAttribute('aria-checked', b.dataset.v === v)); const r = a.closest('.ab-rv'); r.dataset.v = v; if (v === 'n') r.querySelector('input').focus(); touch(el); },
    yes: (el, a, st) => { st.review[a.dataset.id].forEach(x => x.v ||= 'y'); draw(el); touch(el); },
    rup: (el, a) => move(el, a, -1), rdown: (el, a) => move(el, a, 1),
    reset: (el, a, st) => { for (const f of el._ade.all.get(a.closest('.ab-p').dataset.k).fields) st.form[f.name] = f.val; draw(el); touch(el); },
    tab: (el, a, st) => { const t = a.closest('.ab-tabs'); st.ui['t' + a.dataset.p] = +a.dataset.i; [...a.parentElement.children].forEach((x, i) => { x.setAttribute('aria-selected', x === a); x.tabIndex = x === a ? 0 : -1; t.children[i + 1].hidden = x !== a; }); a.focus(); save(el._k, st); charts(el); },
    tbl: (el, a, st) => { const k = 't' + a.dataset.p; st.ui[k] = !st.ui[k]; a.setAttribute('aria-pressed', st.ui[k]); save(el._k, st); charts(el, true); },
    copy: (el, a) => copy(a.dataset.c),
    run: (el, a) => {
      // 会删东西、改系统的：先变成「确认运行」，再点一次才跑
      if (a.dataset.risky && !a.dataset.sure) { a.dataset.sure = '1'; a.className = 'ab-sure'; a.innerHTML = _t('确认运行'); a.dataset.tip = _t('这条命令会删除或改动系统里的东西'); setTimeout(() => { if (a.isConnected && a.dataset.sure) { delete a.dataset.sure; a.className = 'icon-btn'; a.innerHTML = icon('play'); } }, 5000); return; }
      delete a.dataset.sure; a.className = 'icon-btn'; a.innerHTML = icon('play');
      const id = el._k.split('|')[0]; if (asking?.id === id || shownMenu?.id === id) return toast(_t('先回答下面卡片里的问题，再发这个'));
      sendReply(id, '!' + a.dataset.c);
    },
    say: (el, a, st) => deliver(el, fill(el._ade.b, st, el._ade.all.get(a.dataset.p).items[a.dataset.i].say)),
    send: (el, a, st) => deliver(el, fill(el._ade.b, st, el._ade.b.send)),
    again: el => { el._again = true; sync(el); },
    put: (el, a, st) => { const ta = $('#reply'), t = fill(el._ade.b, st, el._ade.b.send); if (!ta || !t) return; ta.value = ta.value.trim() ? `${ta.value.trimEnd()}\n${t}` : t; ta.dispatchEvent(new Event('input', {bubbles: true})); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); },
    html: async (el, a) => {
      const p = el._ade.all.get(a.dataset.p), box = a.closest('.ab-html'), cs = getComputedStyle(document.documentElement), v = n => cs.getPropertyValue(n).trim();
      const css = `:root{color-scheme:${v('color-scheme') || (document.documentElement.dataset.theme ?? 'dark')};--bg:${v('--bg')};--ink:${v('--ink')};--muted:${v('--muted')};--line:${v('--line')};--blue:${v('--blue')};--surface:${v('--surface')}}body{margin:12px;font:14px/1.6 -apple-system,"PingFang SC",sans-serif;color:var(--ink);background:var(--bg)}`;
      try {
        const f = await invoke('ade_page', {key: `${hash(el._k)}-${a.dataset.p.replace(/_/g, '-')}`, html: p.text, css});
        const fr = Object.assign(document.createElement('iframe'), {src: fileSrc(f), title: p.title || _t('小页面')}); fr.setAttribute('sandbox', 'allow-scripts'); fr.setAttribute('referrerpolicy', 'no-referrer');
        box.classList.add('on'); box.replaceChildren(fr);
      } catch (e) { toast(String(e), true); }
    },
  };
  const radio = a => a.parentElement.querySelectorAll('[role=radio]').forEach(x => x.setAttribute('aria-checked', x === a));
  const ranked = (el, ol) => { el._ade.st.rank[ol.dataset.id] = [...ol.children].map(x => +x.dataset.i); touch(el); };
  function move(el, a, d) { const li = a.closest('li'), to = d < 0 ? li.previousElementSibling : li.nextElementSibling; if (!to) return; d < 0 ? to.before(li) : to.after(li); a.focus(); ranked(el, li.parentElement); }

  document.addEventListener('click', e => {
    const a = e.target.closest?.('.ade-b [data-a]'), el = a?.closest('.ade-b'); if (!el?._ade || a.disabled) return;
    e.preventDefault(); ACT[a.dataset.a]?.(el, a, el._ade.st);
  });
  document.addEventListener('input', e => {
    const x = e.target, el = x.closest?.('.ade-b'); if (!el?._ade) return;
    const st = el._ade.st;
    if (x.dataset.r) st.review[x.dataset.r][x.dataset.i].note = x.value;
    else if (x.dataset.f) {
      st.form[x.dataset.f] = x.value;
      // 滑块和旁边的数字是同一个值
      if (x.type === 'range' || x.classList.contains('ab-n')) x.parentElement.querySelectorAll('input').forEach(y => { if (y !== x && x.value !== '') y.value = x.value; });
    } else return;
    touch(el);
  });
  // 数字框里打超出范围的：离开时收回来
  document.addEventListener('change', e => {
    const x = e.target, el = x.closest?.('.ade-b'); if (!el?._ade || !x.matches('.ab-n[min]')) return;
    const v = x.value === '' ? +x.min : Math.min(+x.max, Math.max(+x.min, +x.value));
    if (String(v) !== x.value) { x.value = v; x.dispatchEvent(new Event('input', {bubbles: true})); }
  });
  document.addEventListener('toggle', e => { const el = e.target.closest?.('.ade-b'); if (el?._ade && e.target.dataset?.u) { el._ade.st.ui[e.target.dataset.u] = e.target.open; save(el._k, el._ade.st); if (e.target.open) charts(el); } }, true);
  document.addEventListener('keydown', e => {
    const a = e.target.closest?.('.ade-b [role=radio],.ade-b [role=tab]'); if (!a || !/^Arrow/.test(e.key)) return;
    const l = [...a.closest('[role=radiogroup],[role=tablist]').querySelectorAll('[role=radio],[role=tab]')], to = l[(l.indexOf(a) + (/Right|Down/.test(e.key) ? 1 : l.length - 1)) % l.length];
    e.preventDefault(); to.focus(); to.click();
  });
  // 拖动排序：按住左边的点阵（或整行）上下拖
  document.addEventListener('pointerdown', e => {
    const li = e.target.closest?.('.ade-b .ab-rank li'); if (!li || e.button || e.target.closest('button')) return;
    e.preventDefault(); const ol = li.parentElement, el = li.closest('.ade-b'); li.classList.add('drag'); li.setPointerCapture(e.pointerId);
    const go = ev => { const over = [...ol.children].find(x => { const r = x.getBoundingClientRect(); return x !== li && ev.clientY > r.top && ev.clientY < r.bottom; }); if (!over) return; const r = over.getBoundingClientRect(), down = [...ol.children].indexOf(over) > [...ol.children].indexOf(li); if (down ? ev.clientY > r.top + r.height / 2 : ev.clientY < r.top + r.height / 2) { down ? over.after(li) : over.before(li); li.setPointerCapture(ev.pointerId); } };
    const done = () => { li.classList.remove('drag'); li.removeEventListener('pointermove', go); li.removeEventListener('pointerup', done); li.removeEventListener('pointercancel', done); ranked(el, ol); };
    li.addEventListener('pointermove', go); li.addEventListener('pointerup', done); li.addEventListener('pointercancel', done);
  });

  // ---------- 普通代码块：diff 上色、JSON 能折叠、文件树能收起 ----------
  function code(text, lang) {
    lang = lang.trim().toLowerCase();
    const lines = text.split('\n');
    if (lang === 'diff' || lang === 'patch' || !lang && lines.some(l => /^@@ .*@@/.test(l))) return `<code class="cd-diff">${lines.map(l => `<span class="${/^(\+\+\+|---|diff |index )/.test(l) ? 'h' : l[0] === '+' ? 'a' : l[0] === '-' ? 'd' : l.startsWith('@@') ? 'h' : ''}">${esc(l) || ' '}\n</span>`).join('')}</code>`;
    if ((lang === 'json' || !lang && /^\s*[[{]/.test(text)) && text.length < 200_000) {
      try { const v = JSON.parse(text); if (v && typeof v === 'object') return lines.length < 9 && lines.length > 1 ? null : `<code hidden>${esc(text)}</code><div class="cd-json">${json(v, null, 0, true)}</div>`; } catch {}
      return null;
    }
    if (lines.filter(l => /[├└]/.test(l)).length >= 3) return tree(lines);
    return null;
  }
  const leaf = v => v === null ? '<i class="n">null</i>' : typeof v === 'string' ? `<i class="s">${esc(JSON.stringify(v))}</i>` : `<i class="n">${esc(String(v))}</i>`;
  function json(v, k, d, last) {
    const name = k == null ? '' : `<b>${esc(JSON.stringify(k))}</b>: `, tail = last ? '' : ',';
    if (!v || typeof v !== 'object') return `<div>${name}${leaf(v)}${tail}</div>`;
    const arr = Array.isArray(v), l = arr ? v.map(x => [null, x]) : Object.entries(v), [o, c] = arr ? '[]' : '{}';
    if (!l.length) return `<div>${name}${o}${c}${tail}</div>`;
    return `<details ${d < 2 && l.length <= 60 ? 'open' : ''}><summary>${name}${o}<em>${l.length} ${_t('项')} ${c}${tail}</em></summary><div class="in">${l.slice(0, 500).map(([a, x], i) => json(x, a, d + 1, i === l.length - 1)).join('')}${l.length > 500 ? `<div>…</div>` : ''}</div><div>${c}${tail}</div></details>`;
  }
  function tree(lines) {
    const deep = l => { const m = l.match(/^[\s│├└─┬|]*/)[0]; return Math.round(m.replace(/─/g, '').length ? m.length / 4 : 0); }, d = lines.map(deep);
    return `<code class="cd-tree">${lines.map((l, i) => { const dir = l.trim() && d[i + 1] > d[i]; return `<span data-d="${d[i]}" ${dir ? `class="dir" role="button" tabindex="0" aria-expanded="true"` : ''}>${dir ? l.replace(/^([\s│├└─┬|]*)(.*)$/, (m, a, n) => `${esc(a)}<b>${esc(n)}</b>`) : esc(l)}\n</span>`; }).join('')}</code>`;
  }
  const flip = s => { const open = s.getAttribute('aria-expanded') !== 'true', d = +s.dataset.d; s.setAttribute('aria-expanded', open); let shut = 99; for (let x = s.nextElementSibling; x && +x.dataset.d > d; x = x.nextElementSibling) { if (+x.dataset.d <= shut) shut = 99; x.hidden = !open || shut < +x.dataset.d; if (open && !x.hidden && x.getAttribute('aria-expanded') === 'false') shut = +x.dataset.d; } };
  document.addEventListener('click', e => { const s = e.target.closest?.('.cd-tree .dir'); if (s && !getSelection().toString()) flip(s); });
  document.addEventListener('keydown', e => { if ((e.key === 'Enter' || e.key === ' ') && e.target.matches?.('.cd-tree .dir')) { e.preventDefault(); flip(e.target); } });

  // ---------- 普通表格：点表头排序（合计行留在最下面）、行多了能筛选、能整张复制 ----------
  const TOTAL = /^(合计|总计|总共|小计|共计|平均|total|sum|overall|average|avg)/i, EMPTY = /^(|-|–|—|n\/a|无|null)$/i;
  // 一格里的数：「1,204」「$3.2」「70%」「3 分 20 秒」「1.2 万」；不是数给 NaN
  function amount(t) {
    t = t.trim().replace(/[,，]/g, '').replace(/^[~≈约$¥￥€]\s*/, '');
    const time = [...t.matchAll(/(\d+(?:\.\d+)?)\s*(天|d|小时|时|h|分钟|分|min|m|秒|s|毫秒|ms)(?![a-z])/gi)];
    if (time.length && !t.replace(/(\d+(?:\.\d+)?)\s*(天|d|小时|时|h|分钟|分|min|m|秒|s|毫秒|ms)(?![a-z])/gi, '').trim()) return time.reduce((a, m) => a + m[1] * ({天: 864e5, d: 864e5, 小时: 36e5, 时: 36e5, h: 36e5, 分钟: 6e4, 分: 6e4, min: 6e4, m: 6e4, 秒: 1e3, s: 1e3})[m[2].toLowerCase()] || a + +m[1], 0);
    const m = t.match(/^([+-]?\d+(?:\.\d+)?)\s*(%|[^\d\s:./-][^\d]{0,7})?$/); if (!m) return NaN;
    const u = (m[2] ?? '').trim();
    return m[1] * ({k: 1e3, K: 1e3, KB: 1e3, M: 1e6, MB: 1e6, G: 1e9, GB: 1e9, T: 1e12, TB: 1e12, 万: 1e4, 亿: 1e8}[u] ?? 1);
  }
  const sorts = new Map(), tkey = t => hash(t.querySelector('thead').textContent + t.tBodies[0].rows.length);
  function sortBy(t, col, dir) {
    const body = t.tBodies[0], rows = [...body.rows]; rows.forEach((r, i) => r._n ??= i);
    const at = r => r.cells[col]?.textContent.trim() ?? '', fix = rows.filter(r => TOTAL.test(r.cells[0]?.textContent.trim() ?? '')), l = rows.filter(r => !fix.includes(r));
    const full = l.filter(r => !EMPTY.test(at(r))), nums = full.length && full.filter(r => !Number.isNaN(amount(at(r)))).length >= full.length * .8;
    l.sort((a, b) => {
      if (!dir) return a._n - b._n;
      const x = at(a), y = at(b), ex = EMPTY.test(x), ey = EMPTY.test(y); if (ex || ey) return ex - ey;
      if (nums) { const p = amount(x), q = amount(y); if (Number.isNaN(p) || Number.isNaN(q)) return Number.isNaN(p) - Number.isNaN(q); return (p - q) * dir; }
      return x.localeCompare(y, 'zh', {numeric: true}) * dir;
    });
    body.append(...l, ...fix.sort((a, b) => a._n - b._n));
    [...t.tHead.rows[0].cells].forEach((h, i) => i === col && dir ? h.setAttribute('aria-sort', dir > 0 ? 'ascending' : 'descending') : h.removeAttribute('aria-sort'));
  }
  const tables = box => { if (sorts.size) box.querySelectorAll('.tbl table').forEach(t => { const s = t.tHead && sorts.get(tkey(t)); if (s && !t._s) { t._s = 1; sortBy(t, ...s); } }); };
  function onHead(h) {
    const t = h.closest('table'), was = h.getAttribute('aria-sort'), dir = was === 'ascending' ? -1 : was ? 0 : 1, col = h.cellIndex;
    sortBy(t, col, dir); t._s = 1; dir ? sorts.set(tkey(t), [col, dir]) : sorts.delete(tkey(t));
  }
  document.addEventListener('click', e => {
    const h = e.target.closest?.('.tbl th[data-s]'); if (h && !e.target.closest('a,button')) return onHead(h);
    const b = e.target.closest?.('[data-tbl]'); if (!b) return;
    const w = b.closest('.tblw'), t = w.querySelector('table');
    if (b.dataset.tbl === 'copy') return copy([...t.rows].filter(r => !r.hidden).map(r => [...r.cells].map(c => c.innerText.trim().replace(/\s*\n\s*/g, ' ')).join('\t')).join('\n'));
    const f = w.querySelector('.tblq'); f.hidden = !f.hidden; if (f.hidden) { f.value = ''; [...t.tBodies[0].rows].forEach(r => r.hidden = false); } else f.focus();
  });
  document.addEventListener('keydown', e => { if ((e.key === 'Enter' || e.key === ' ') && e.target.matches?.('.tbl th[data-s]')) { e.preventDefault(); onHead(e.target); } });
  document.addEventListener('input', e => { if (!e.target.matches?.('.tblq')) return; const q = e.target.value.trim().toLowerCase(); [...e.target.closest('.tblw').querySelector('tbody').rows].forEach(r => r.hidden = !!q && !r.textContent.toLowerCase().includes(q)); });
  function table(head, rows) {
    const many = rows.length >= 3;
    const t = `<div class="tbl"><table><thead><tr>${head.map(c => `<th ${many ? `data-s tabindex="0" title="${_t('点一下排序')}"` : ''}>${c}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.map(c => `<td>${c}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
    return !many ? t : `<div class="tblw"><div class="tblbar">${rows.length >= 8 ? `<input class="tblq" type="text" placeholder="${_t('筛选')}" aria-label="${_t('筛选')}" hidden><button class="icon-btn" data-tbl="find" aria-label="${_t('筛选')}" data-tip="${_t('筛选')}">${icon('scan-search')}</button>` : ''}<button class="icon-btn" data-tbl="copy" aria-label="${_t('复制表格')}" data-tip="${_t('复制表格')}" data-tip-sub="${_t('能直接粘贴到电子表格')}">${icon('copy')}</button></div>${t}</div>`;
  }

  return {asks, begin, end, place, mount, morph, keep, code, table, tables, fresh, fill, value, calc, hash, amount, sortBy, nodes};
})();
