// ---------- 语音模式：双击右 ⌘（或点右上角的声波图标）打开，之后一直听着。说一句做一件，做完接着听；也能在小条里打字 ----------
// 听懂这句要做什么在 pilot.rs（小模型）；这里管：什么时候算说完、做之前留不留反悔的时间、照着做
ICONS['audio-lines'] ??= ICONS.mic;
{
  const norm = VoiceCore.norm;
  // 这几句不问模型，马上算数
  const STOP = /^(停|停下|算了|算了吧|别|别发|先别发|不要了|取消|等等|等一下)$/;
  const YES = /^(发|发了|发吧|发送|发出去|确认|确定)$/;
  const LOOK = ['open', 'project', 'panel', 'close', 'tell'];   // 只是看：说完就做
  const GRACE = 1500;                                            // 会发话、会改东西的：留 1.5 秒，接着说就并进去
  const IDLE = 5 * 60_000;

  // 只借它数字和停顿的本事，什么时候读、什么时候做自己定
  class Ear extends VoiceCore { tick() {} finish() {} }

  let on = false, ear = null, state = 'off', plan = null, fresh = true, lastHeard = 0, resume = false, seq = 0, note = '', did = [], refs = new Map();
  const bar = () => $('#pilot');
  const listening = () => state !== 'off' && state !== 'muted';
  const cur = () => { const id = S.sel && S.sel !== 'new' ? S.sel : null; return id ? convOf(id) : null; };
  const name = c => niceTitle(c.title);

  // ---- 给模型看的：眼前是什么、有哪些任务、能点什么 ----
  const options = () => [...document.querySelectorAll('#menucard [data-ask], #todocard .aopt')].filter(b => b.offsetParent);
  const labelOf = b => (b.querySelector('b') ?? b).textContent.replace(/\s+/g, ' ').trim();
  function screen() {
    const c = cur(), all = (S.overview?.conversations ?? []).filter(x => !x.parent && !x.archived)
      .sort((a, b) => (b.id === c?.id) - (a.id === c?.id) || working(b) - working(a) || b.last_at - a.last_at).slice(0, 30);
    refs = new Map(all.map((x, i) => ['T' + (i + 1), x.id]));
    const st = x => working(x) ? '在干活' : x.attention ? '停着，等用户处理' : '停着';
    const now = c?.parent ? convOf(c.parent) : c, no = [...refs].find(([, id]) => id === now?.id)?.[0];
    return [
      `页面：${now ? `任务 ${no ?? ''}「${name(now)}」，${st(now)}` : `没打开任务${projectOf(S.project) ? `，在项目「${projectOf(S.project).name}」` : ''}`}${S.pop ? `；开着面板 ${S.pop.kind}` : ''}`,
      `任务：\n${[...refs].map(([k, id]) => { const x = convOf(id); return `${k} ${name(x)}（${projectOf(x.project)?.name ?? ''}，${st(x)}）${x.doing ? '：' + x.doing : ''}`; }).join('\n') || '无'}`,
      `项目：${(S.overview?.projects ?? []).map(p => p.name).join('、')}`,
      `它在问的选项：${options().map(labelOf).join('｜') || '无'}`,
      `按钮：${[...new Set((S.vox?.doable() ?? []).map(b => b.dataset.tip))].slice(0, 40).join('、')}`,
      `能给同事发消息：${S.bridge ? '是' : '否'}`,
      `刚做过的：${did.slice(-3).join('；') || '无'}`,
      plan?.stage === 'confirm' ? `正等用户确认：发给「${plan.v.name}」：${plan.v.text}。这句如果是在改这条消息，用 person 写出改好的整条${plan.v.options?.length ? `。还没定是哪一位：${plan.v.options.join('、')}` : ''}` : '',
    ].filter(Boolean).join('\n');
  }

  // ---- 小条 ----
  function mount() {
    if (bar()) return;
    const el = Object.assign(document.createElement('div'), {id: 'pilot'});
    el.innerHTML = `<div class="prow"><span class="pwave">${'<i></i>'.repeat(5)}</span><input id="pilot-in" autocomplete="off" spellcheck="false">
      <button class="icon-btn" data-pilot="mute"></button><button class="icon-btn" data-pilot="close" data-tip="${_t('关掉语音模式')}" data-tip-sub="${_t('双击右 ⌘')}">${icon('x')}</button></div><div class="pout" hidden></div>`;
    document.body.append(el);
  }
  function paint() {
    const el = bar(); if (!el) return;
    el.className = state;
    const m = el.querySelector('[data-pilot="mute"]');
    m.innerHTML = icon('mic'); m.classList.toggle('off', state === 'muted');
    m.dataset.tip = state === 'muted' ? _t('接着听') : _t('先不听');
    $('#pilot-in').placeholder = {muted: _t('没在听，点麦克风接着说，也可以打字'), starting: _t('正在打开麦克风…'), think: _t('在想…'), work: _t('在做…')}[state] ?? _t('在听，直接说；也可以打字');
    const out = el.querySelector('.pout'), said = ear?.raw?.trim() ?? '';
    let h = '';
    if (plan?.stage) {
      const v = plan.v;
      h = `<div class="pplan"><span class="pk">${esc(verb(v))}</span><span class="pt">${esc(v.text || v.id || '')}</span>${v.options?.length ? v.options.map((n, i) => `<button class="pwho" data-pilot-who="${i}">${esc(n)}</button>`).join('') : `<button class="icon-btn go" data-pilot="yes" data-tip="${_t('现在就做')}" data-tip-sub="Enter">${plan.stage === 'grace' ? `<svg class="vring" style="--ring:${GRACE}ms" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" class="bg"/><circle cx="12" cy="12" r="10" class="fg"/></svg>` : icon('check')}</button>`}<button class="icon-btn" data-pilot="no" data-tip="${_t('不要了')}" data-tip-sub="Esc">${icon('x')}</button></div>`;
    }
    if (said && !(plan?.stage && plan.key === ear.key)) h += `<div class="psaid">${esc(said)}</div>`;
    if (!h && note) h = `<div class="pnote">${esc(note)}</div>`;
    out.hidden = !h; setHtml(out, h);
  }
  const wave = v => bar()?.querySelectorAll('.pwave i').forEach((b, i) => { b.style.height = Math.round(4 + v * 16 * [.5, .8, 1, .8, .5][i] * (.6 + Math.random() * .4)) + 'px'; });
  const nameOf = id => { const c = convOf(refs.get(id)); return c ? name(c) : ''; };
  const verb = v => ({
    say: `${_t('发给')}「${nameOf(v.id) || (cur() ? name(cur()) : '')}」`, new: `${_t('新任务')}${v.id ? `「${v.id}」` : ''}`, pick: _t('选'), press: _t('点'),
    stop: `${_t('打断')}「${nameOf(v.id) || (cur() ? name(cur()) : '')}」`, person: v.options?.length ? _t('发给哪一位？') : `${_t('发给')} ${v.name}`,
  })[v.do] ?? '';

  // ---- 听 ----
  const newEar = () => { ear = new Ear({show() {}, ring() {}, status() {}}); };
  async function listen() {
    if (!on || S.vox?.busy()) return;
    newEar(); fresh = true; lastHeard = Date.now(); state = 'starting'; paint();
    try { await invoke('pilot_start', {id: cur()?.id ?? ''}); if (!on) invoke('asr_cancel').catch(() => {}); }
    catch (e) { state = 'muted'; note = String(e); paint(); }
  }
  // 停掉麦克风。听写正用着的时候不能停它的
  function mute(why = '') {
    resume = false;
    if (listening() && !S.vox?.busy()) invoke('asr_cancel').catch(() => {});
    if (plan?.stage !== 'confirm') plan = null;
    seq++; newEar(); state = 'muted'; note = why; wave(0); paint();
  }
  // 这句处理完了：从头听下一句
  function again(say) {
    if (say != null) note = say;
    if (listening()) state = 'listen';
    next(); paint();
  }
  function next() { seq++; newEar(); if (listening()) { fresh = false; invoke('pilot_next').catch(() => {}); } }
  T.event.listen('asr', ({payload: p}) => {
    if (!on || !listening() || S.vox?.busy()) return;
    if (p.error) { mute(p.error); return; }
    if (p.end) { mute(_t('麦克风停了，点一下接着听')); return; }
    if (p.fresh) { fresh = true; return; }
    if (p.ready && state === 'starting') { state = 'listen'; paint(); }
    if (p.level != null) wave(p.level);
    if (p.voice != null) ear.voice(p.voice);
    if (p.partial != null && fresh) heard(p.partial);
  });
  function heard(t) {
    const was = ear.key; ear.text(t);
    if (ear.key === was) return;
    lastHeard = Date.now(); note = '';
    // 还没做就又开口了：并进去重新听懂（等确认的那条留着，看这句是不是「发」）
    if (plan?.stage === 'grace') plan = null;
    paint();
  }

  setInterval(() => {
    if (!on || !listening()) return;
    if (Date.now() - lastHeard > IDLE && !plan && state === 'listen') return mute(_t('五分钟没说话，先不听了'));
    if (state === 'work' || state === 'starting') return;
    const quiet = ear.silence(), t = performance.now();
    if (plan?.stage === 'grace' && t >= plan.until && !ear.maybe()) return run(plan.v);
    if (!ear.key || quiet < 350) return;
    // 停一下又说「算了」：前面那句也不要了，不能并进去发出去
    if (STOP.test(ear.key.slice(ear.lines.at(-1)?.at ?? 0))) return no();
    if (plan?.stage === 'confirm' && YES.test(ear.key) && !plan.v.options?.length) return run(plan.v);
    if (state !== 'think' && ear.key !== ear.readKey && ear.fails < 2 && quiet >= 600 && t - ear.textAt >= 300) return think(ear.raw, ear.key);
    if (ear.fails >= 2 && quiet > 1500) { $('#pilot-in').value = ear.raw; return again(_t('没听懂，字放进框里了，改一下按回车')); }
    // 只说了半句就停了：字放进框里，不丢
    if (ear.half === ear.key && quiet > 6000) { if (!$('#pilot-in').value) $('#pilot-in').value = ear.raw; again(_t('这句没说完，字放进框里了')); }
  }, 100);

  // ---- 听懂 ----
  async function think(raw, key, typed) {
    const me = ++seq, e = ear;
    state = typed && !listening() ? state : 'think'; if (!typed) e.readKey = key;
    paint();
    let v = null, bad = '';
    try { v = await invoke('pilot_read', {id: cur()?.id ?? '', screen: screen(), said: raw, typed: !!typed}); } catch (x) { bad = String(x); }
    if (me !== seq || !on) return;
    if (state === 'think') state = 'listen';
    if (!v) { if (typed) { $('#pilot-in').value = raw; note = bad; } else { e.fails++; e.readKey = null; } return paint(); }
    v.voice = !typed;
    if (typed) return v.do === 'none' ? again(_t('没看懂要做什么')) : v.do === 'person' ? ask(v, '') : run(v);
    if (!e.key.startsWith(key)) { e.readKey = null; return paint(); }
    if (e.key !== key) return paint();          // 想的时候又接着说了：停下来再想一次
    e.fails = 0;
    if (!v.done) { e.half = key; return paint(); }
    if (v.mine === false || v.do === 'none') return again('');
    if (LOOK.includes(v.do)) return run(v);
    if (v.do === 'person') return ask(v, key);
    plan = {v, key, stage: 'grace', until: performance.now() + GRACE}; paint();
  }
  // 发给同事的：一定等你说「发」或点一下
  function ask(v, key) { plan = {v, key, stage: 'confirm'}; again(''); }
  function no() { const had = plan || ear.key; plan = null; again(had ? _t('没做') : ''); }

  // ---- 做 ----
  async function run(v) {
    // 先换一段再做：做的这几秒里你说的，算下一句，不会丢
    plan = null; next(); if (listening()) state = 'work'; paint();
    let said = '';
    try { said = await act(v); if (said && v.do !== 'tell') did.push(said); }
    catch (e) { said = String(e?.message ?? e); }
    if (!on) return;
    if (state === 'work') state = 'listen';
    if (!ear.key) note = said ?? '';
    lastHeard = Date.now(); paint();
  }
  const need = (x, msg) => { if (!x) throw new Error(msg); return x; };
  async function act(v) {
    const id = refs.get(v.id), text = (v.text ?? '').trim();
    switch (v.do) {
      case 'tell': return v.say;
      case 'close': closePop(); closeFile?.(); return _t('收起来了');
      case 'open': need(id && convOf(id), _t('没找到这个任务')); go(id); return `${_t('打开了')}「${name(convOf(id))}」`;
      case 'project': { const p = need(proj(v.id), `${_t('没找到项目')}「${v.id}」`); $(`#rail [data-project="${CSS.escape(p.id)}"]`)?.click(); return `${_t('切到了')}「${p.name}」`; }
      case 'panel': { const b = need($(`#rail [data-pop="${CSS.escape(v.id)}"]`) ?? $(`[data-pop="${CSS.escape(v.id)}"]`), _t('没找到这个面板')); if (S.pop?.kind !== v.id) b.click(); return `${_t('打开了')}${b.dataset.tipMin ?? b.dataset.tip ?? ''}`; }
      case 'pick': { const b = need(options().find(x => labelOf(x) === v.id), `${_t('屏幕上没找到')}「${v.id}」`); b.click(); return `${_t('选了')}「${v.id}」`; }
      case 'press': { const b = need(S.vox?.doable().find(x => x.dataset.tip === v.id), `${_t('屏幕上没找到')}「${v.id}」`); b.click(); return `${_t('点了')}「${v.id}」`; }
      case 'stop': { const c = need(id ? convOf(id) : cur(), _t('没打开任务')); if (!working(c)) return `「${name(c)}」${_t('现在没在干活')}`; await taskAct('interrupt', c.id); return `${_t('打断了')}「${name(c)}」`; }
      case 'person': await invoke('bridge_send', {task: cur()?.id ?? '', to: v.name, text}); return `${_t('已发给 ')}${v.name}`;
      case 'new': {
        const p = proj(v.id) ?? projectOf(S.project); need(p, _t('先选一个项目'));
        if (S.project !== p.id) $(`#rail [data-project="${CSS.escape(p.id)}"]`)?.click();
        if (S.sel !== 'new') open('new');
        // 新任务页里写了一半的话不能丢
        const key = 'new:' + p.id, half = drafts()[key], before = S.sel;
        await start(text);
        if (half) saveDraft(key, half);
        if (S.sel === before) throw new Error(_t('没开成，再说一次'));
        if (v.voice && S.sel) invoke('voiced', {id: S.sel, text}).catch(() => {});
        return `${_t('开了新任务')}：${text.slice(0, 40)}`;
      }
      case 'say': {
        const c = need(id ? convOf(id) : cur(), _t('没打开任务'));
        if (c.id !== cur()?.id && v.voice) invoke('voiced', {id: c.id, text}).catch(() => {});
        if (c.id === cur()?.id) { if (await sendReply(c.id, text, false, v.voice) === false) throw new Error(_t('没发出去')); }
        else if (c.terminal) await invoke('send_to_task', {id: c.id, text: await trSend(c.id, text)});
        else { const n = await invoke('resume_conversation', {id: c.id, cwd: c.cwd, prompt: await trSend(c.id, text)}); ensureTerm(c.id); if (n) toast(n); }
        return `${_t('已发给「')}${name(c)}」：${text.slice(0, 40)}`;
      }
    }
    throw new Error(_t('没看懂要做什么'));
  }
  const proj = n => { const l = S.overview?.projects ?? []; return n ? l.find(p => p.name === n) ?? l.find(p => p.name.includes(n) || n.includes(p.name)) : null; };
  // 别的项目的任务：先切过去再打开
  function go(id) { const p = convOf(id)?.project; if (p && p !== S.project) $(`#rail [data-project="${CSS.escape(p)}"]`)?.click(); open(id); }

  // ---- 开关 ----
  function toggle() {
    if (on) { mute(); on = false; state = 'off'; plan = null; note = ''; bar()?.remove(); return mark(); }
    on = true; note = ''; did = []; mount(); mark(); listen();
  }
  const mark = () => $('[data-pilot="open"]')?.classList.toggle('on', on);
  const mic = () => listening() ? mute() : listen();
  S.pilot = {toggle, on: () => on, get state() { return state; }};

  document.addEventListener('click', e => {
    const w = e.target.closest?.('[data-pilot-who]');
    if (w && plan) { plan.v.name = plan.v.options[+w.dataset.pilotWho]; delete plan.v.options; return run(plan.v); }   // 名字是你点的，话也看见了：直接发
    const b = e.target.closest?.('[data-pilot]'); if (!b) return;
    ({open: toggle, close: toggle, mute: mic, yes: () => plan && run(plan.v), no})[b.dataset.pilot]?.();
  });
  document.addEventListener('keydown', e => {
    if (!on) return;
    const mine = e.target.id === 'pilot-in';
    if (e.key === 'Escape' && (plan || mine)) { e.preventDefault(); e.stopImmediatePropagation(); if (plan) return no(); if (e.target.value) e.target.value = ''; else e.target.blur(); return; }
    if (mine && e.key === 'Enter' && !composing(e)) {
      e.preventDefault(); e.stopPropagation(); const t = e.target.value.trim();
      if (t) { e.target.value = ''; plan = plan?.stage === 'confirm' ? plan : null; think(t, norm(t), true); } else if (plan && !plan.v.options?.length) run(plan.v);
    }
  }, true);
  // 双击右 ⌘：两下都是点一下就松、中间没按别的键
  let downAt = 0, tapAt = 0;
  document.addEventListener('keydown', e => { if (e.code === 'MetaRight') { if (!e.repeat) downAt = e.timeStamp; } else downAt = tapAt = 0; }, true);
  document.addEventListener('keyup', e => {
    if (e.code !== 'MetaRight') return;
    if (!downAt || e.timeStamp - downAt > 280) { tapAt = 0; return; }
    if (tapAt && e.timeStamp - tapAt < 450) { tapAt = 0; toggle(); } else tapAt = e.timeStamp;
  }, true);
  // 切到别的 App 就不听了，回来接着听；听写（按住右 ⌘ / 输入框的麦克风）用麦克风时让给它
  const pause = () => { if (on && listening()) { mute(); resume = true; } };
  const back = () => { if (on && resume && document.hasFocus()) { resume = false; listen(); } };
  addEventListener('blur', () => setTimeout(() => { if (!document.hasFocus()) pause(); }, 200));
  addEventListener('focus', back);
  addEventListener('dictate', e => { if (e.detail) pause(); else setTimeout(back, 300); });
}
