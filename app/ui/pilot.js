// ---------- 语音模式：双击右 ⌘（或点右上角的声波图标）打开，之后一直听着，切到别的 App 也不停、下次开 ADE 自动接着。
// 说一句，它看着屏幕一步步做完，做完接着听；要紧的念出来（问你的、你问的、你交代的活做完了）。也能在小条里打字 ----------
// 想下一步在 pilot.rs（小模型）；看画面、动手在 hands.js；这里管：什么时候算说完、做之前留不留反悔的时间、一步步做到完
ICONS['audio-lines'] ??= ICONS.mic;
ICONS['sound-on'] ??= '<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="M15.5 9a4 4 0 0 1 0 6"/><path d="M18 6.5a7.6 7.6 0 0 1 0 11"/>';
ICONS['sound-off'] ??= '<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="m16 9.5 5 5"/><path d="m21 9.5-5 5"/>';
(() => {
  const norm = VoiceCore.norm;
  // 这几句不问模型，马上算数
  const STOP = /^(停|停下|算了|算了吧|别|别发|先别发|不要了|取消|等等|等一下)$/;
  const YES = /^(发|发了|发吧|发送|发出去|确认|确定)$/;
  const GRACE = 1500;                                            // 会发话、会改东西的：留 1.5 秒，接着说就并进去
  const OPEN = 8000;                                             // 它刚跟你说完话：这么久里接着说，不用再叫名字
  const CONFIRM = 20_000;                                        // 等你说「确定」最多这么久，过了只能点
  const keep = (k, v) => { try { return v === undefined ? localStorage.getItem(k) : localStorage.setItem(k, v); } catch { return null; } };
  const STEPS = 14;                                              // 一句话最多来回这么多次，免得原地打转
  // 只看不改的终端命令：留 1.5 秒就跑；别的先问
  const PEEK = /^(ls|pwd|git (status|log|diff|branch|show)|head|tail|wc|df|du|ps|date|which|echo)\b[^;&|><`$\n]*$/;

  // 只借它数字和停顿的本事，什么时候读、什么时候做自己定
  class Ear extends VoiceCore { tick() {} finish() {} }

  let on = false, ear = null, state = 'off', plan = null, fresh = true, lastHeard = 0, resume = false, seq = 0, note = '', did = [], refs = new Map(), job = 0;
  let loud = keep('pilot-quiet') !== '1', talking = '', openTill = 0, talkEnd = 0, held = '', tries = 0, barge = '', plain = false;
  const away = () => !document.hasFocus();
  const bar = () => $('#pilot');
  const listening = () => state !== 'off' && state !== 'muted';
  const cur = () => { const id = S.sel && S.sel !== 'new' ? S.sel : null; return id ? convOf(id) : null; };
  const name = c => niceTitle(c.title);

  // ---- 给模型看的：眼前是什么、有哪些任务、能点什么 ----
  function screen() {
    const c = cur(), all = (S.overview?.conversations ?? []).filter(x => !x.parent && !x.archived)
      .sort((a, b) => (b.id === c?.id) - (a.id === c?.id) || working(b) - working(a) || b.last_at - a.last_at).slice(0, 20);
    refs = new Map(all.map((x, i) => ['T' + (i + 1), x.id]));
    const st = x => working(x) ? '在干活' : x.attention ? '停着，等用户处理' : '停着';
    const now = c?.parent ? convOf(c.parent) : c, kid = c?.parent ? c.role || name(c) : '', no = [...refs].find(([, id]) => id === now?.id)?.[0];
    return [
      `页面：${now ? `任务 ${no ?? ''}「${name(now)}」${kid ? `的「${kid}」页，不是任务本身（说「回任务」「去任务里」就是 open ${no}）` : ''}，${st(now)}` : `没打开任务${projectOf(S.project) ? `，在项目「${projectOf(S.project).name}」` : ''}`}${S.pop ? `；开着面板 ${S.pop.kind}` : ''}`,
      `任务：\n${[...refs].map(([k, id]) => { const x = convOf(id); return `${k} ${name(x)}（${projectOf(x.project)?.name ?? ''}，${st(x)}）${x.doing ? '：' + x.doing : ''}`; }).join('\n') || '无'}`,
      `项目：${(S.overview?.projects ?? []).map(p => p.name).join('、')}`,
      `终端：${$('#drawer').hidden ? '没开' : '开着'}`,
      `能给同事发消息：${S.bridge ? '是' : '否'}`,
      away() ? '用户没在看屏幕，只听得到：结果用 tell 说一句' : '用户在看屏幕',
      `刚才的来回：\n${did.slice(-6).join('\n') || '无'}`,
      barge ? `用户打断了你正在念的「${barge}」。这句开头可能混进了你自己的声音，那几个字不算` : '',
      plan?.stage === 'confirm' && plan.v.do === 'person' ? `正等用户确认：发给「${plan.v.name}」：${plan.v.text}。这句如果是在改这条消息，用 person 写出改好的整条${plan.v.options?.length ? `。还没定是哪一位：${plan.v.options.join('、')}` : ''}` : '',
      Hands.look(),
    ].filter(Boolean).join('\n');
  }

  // ---- 小条 ----
  function mount() {
    if (bar()) return;
    const el = Object.assign(document.createElement('div'), {id: 'pilot'});
    el.innerHTML = `<div class="prow"><span class="pwave">${'<i></i>'.repeat(5)}</span><input id="pilot-in" autocomplete="off" spellcheck="false">
      <button class="icon-btn" data-pilot="loud"></button><button class="icon-btn" data-pilot="mute"></button><button class="icon-btn" data-pilot="close" data-tip="${_t('关掉语音模式')}" data-tip-sub="${_t('双击右 ⌘')}">${icon('x')}</button></div><div class="pout" hidden></div>`;
    document.body.append(el);
  }
  function paint() {
    const el = bar(); if (!el) return;
    el.className = state;
    const m = el.querySelector('[data-pilot="mute"]');
    m.innerHTML = icon('mic'); m.classList.toggle('off', state === 'muted');
    m.dataset.tip = state === 'muted' ? _t('接着听') : _t('先不听');
    const l = el.querySelector('[data-pilot="loud"]');
    l.innerHTML = icon(loud ? 'sound-on' : 'sound-off'); l.classList.toggle('off', !loud); l.dataset.tip = loud ? _t('不用念出来') : _t('结果念给我听');
    $('#pilot-in').placeholder = held && listening() ? (held === 'lock' ? _t('锁屏了，先不听') : _t('别的 App 在用麦克风，用完我接着听')) : talking ? _t('在说，说「停」就停') : {muted: _t('没在听，点麦克风接着说，也可以打字'), starting: _t('正在打开麦克风…'), think: _t('在想…'), work: _t('在做…')}[state] ?? _t('在听，直接说；也可以打字');
    const out = el.querySelector('.pout'), said = ear?.raw?.trim() ?? '';
    let h = '';
    if (plan?.stage) {
      const v = plan.v;
      h = `<div class="pplan"><span class="pk">${esc(verb(v))}</span><span class="pt">${esc(what(v))}</span>${v.options?.length ? v.options.map((n, i) => `<button class="pwho" data-pilot-who="${i}">${esc(n)}</button>`).join('') : `<button class="icon-btn go" data-pilot="yes" data-tip="${_t('现在就做')}" data-tip-sub="Enter">${plan.stage === 'grace' ? `<svg class="vring" style="--ring:${GRACE}ms" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" class="bg"/><circle cx="12" cy="12" r="10" class="fg"/></svg>` : icon('check')}</button>`}<button class="icon-btn" data-pilot="no" data-tip="${_t('不要了')}" data-tip-sub="Esc">${icon('x')}</button></div>`;
    }
    if (said && !(plan?.stage && plan.key === ear.key)) h += `<div class="psaid">${esc(said)}</div>`;
    if (!h && note) h = `<div class="pnote">${esc(note)}</div>`;
    if (!h && plain && loud) h = `<div class="pplan"><span class="pt">${_t('现在用的是系统基础嗓音，比较生硬。打开设置后点「系统声音」旁的 ⓘ，在中文里下载一个「高音质」的，下次打开语音模式就会用它')}</span><button class="icon-btn go" data-pilot="tone" data-tip="${_t('打开系统设置')}">${icon('gear')}</button><button class="icon-btn" data-pilot="plain" data-tip="${_t('不再提示')}">${icon('x')}</button></div>`;
    out.hidden = !h; setHtml(out, h);
  }
  const wave = v => bar()?.querySelectorAll('.pwave i').forEach((b, i) => { b.style.height = Math.round(4 + v * 16 * [.5, .8, 1, .8, .5][i] * (.6 + Math.random() * .4)) + 'px'; });
  const nameOf = id => { const c = convOf(refs.get(id)); return c ? name(c) : ''; };
  const target = v => nameOf(v.id) || (cur() ? name(cur()) : '');
  const verb = v => ({
    say: `${_t('发给')}「${target(v)}」`, new: `${_t('新任务')}${v.id ? `「${v.id}」` : ''}`, click: _t('点'), point: _t('点'), type: _t('填'), terminal: _t('在终端里跑'),
    stop: `${_t('打断')}「${target(v)}」`, person: v.options?.length ? _t('发给哪一位？') : `${_t('发给')} ${v.name}`,
  })[v.do] ?? '';
  const what = v => v.el ? (v.do === 'type' ? v.text : `「${Hands.brief(v.el)}」`) : v.text || '';
  // 要你点头的，念短的：字就在屏幕上，不用念；你没看屏幕才把要发的话念出来
  const asks = v => v.options?.length ? `${_t('发给哪一位？')}${v.options.join('、')}` : `${v.el && v.do !== 'type' ? Hands.brief(v.el) : verb(v)}${away() && v.text ? '：' + v.text.slice(0, 60) : ''}，${_t('确定吗？')}`;

  // ---- 听 ----
  const newEar = () => { ear = new Ear({show() {}, ring() {}, status() {}}); };
  async function listen() {
    if (!on || S.vox?.busy()) return;
    newEar(); fresh = true; lastHeard = Date.now(); state = 'starting'; paint();
    try { await invoke('pilot_start', {id: cur()?.id ?? ''}); if (!on) invoke('asr_cancel').catch(() => {}); }
    catch (e) { state = 'muted'; note = String(e); paint(); }
  }
  // 说出来。说的时候只认「停」和你插的话（见 heard）：麦克风也听得到它自己的声音
  function speak(t) {
    t = String(t ?? '').replace(/```[\s\S]*?```/g, '').replace(/https?:\/\/\S+/g, _t('链接')).replace(/[*_`#>|]+/g, '').replace(/\s+/g, ' ').trim().slice(0, 120);
    if (!on || !loud || !t || held || !listening() || S.vox?.busy()) return;
    talking = (talking ? talking + ' ' : '') + t; talkEnd = Date.now() + 4000 + talking.length * 350; invoke('pilot_say', {text: t}).catch(() => { talking = ''; }); paint();
  }
  const hush = () => { talking = ''; invoke('pilot_hush').catch(() => {}); };
  // 听到了、做完了：响一声就够
  let ac = null;
  function chime(up = true) {
    if (!loud) return;
    try {
      ac ??= new AudioContext(); ac.resume(); const t = ac.currentTime;
      [up ? 660 : 880, up ? 880 : 660].forEach((f, i) => { const o = ac.createOscillator(), g = ac.createGain(); o.frequency.value = f; g.gain.setValueAtTime(0, t + i * .09); g.gain.linearRampToValueAtTime(.06, t + i * .09 + .015); g.gain.exponentialRampToValueAtTime(.0008, t + i * .09 + .16); o.connect(g).connect(ac.destination); o.start(t + i * .09); o.stop(t + i * .09 + .18); });
    } catch { }
  }
  // 停掉麦克风。听写正用着的时候不能停它的
  function mute(why = '') {
    resume = false;
    if (listening() && !S.vox?.busy()) invoke('asr_cancel').catch(() => {});
    if (plan?.stage !== 'confirm') drop();
    seq++; newEar(); state = 'muted'; note = why; wave(0); paint();
  }
  // 这句处理完了：从头听下一句
  function again(say, keep) {
    if (say != null) note = say;
    if (listening()) state = 'listen';
    next(keep); paint();
  }
  // keep：想和做的这一会儿你可能已经在说下一句了，从你开口那里算，开头几个字不丢
  function next(keep = false) {
    const speaking = ear?.on; seq++; newEar(); barge = ''; if (speaking) { ear.voice(true); ear.human = true; }   // 麦克风那边一直是「在说」，不会再报一次
    if (listening()) { fresh = false; invoke('pilot_next', {keep}).catch(() => {}); }
  }
  T.event.listen('asr', ({payload: p}) => {
    if (!on || !listening() || S.vox?.busy()) return;
    if (p.error) { mute(p.error); return; }
    // 自己断了：接上；连着三次起不来才停
    if (p.end) { talking = ''; if (++tries <= 3) setTimeout(() => { if (on && listening()) listen(); }, 800); else mute(_t('麦克风停了，点一下接着听')); return; }
    if (p.paused != null) { held = p.paused; talking = ''; if (held) { if (plan?.stage !== 'confirm') drop(); newEar(); wave(0); } else next(); paint(); return; }
    if (p.saying === false) { if (barge) return; talking = ''; openTill = Date.now() + OPEN; lastHeard = Date.now(); next(); paint(); return; }
    if (p.fresh) { fresh = true; return; }
    if (p.plain) { plain = keep('pilot-plain') !== '1'; paint(); return; }
    if (p.ready && state === 'starting') { state = 'listen'; paint(); }
    if (p.level != null) { wave(p.level); tick(); }              // 窗口被挡住时网页的定时器会变慢，跟着麦克风走
    if (p.voice != null) { ear.voice(p.voice); if (p.voice) ear.human = true; }
    if (p.partial != null && fresh) { tries = 0; heard(p.partial); }
  });
  // 听到的里面有几个字不是它自己在念的（麦克风也收得到它的声音）
  function mineIn(k, own) {
    let n = 0;
    for (let i = 0; i < k.length; i++) if (!own.includes(k.slice(i, i + 2)) && !(i && own.includes(k.slice(i - 1, i + 1)))) n++;
    return n;
  }
  function heard(t) {
    // 一直没听到人声，却认出了几个字：是杂音，不算
    if (!ear.human && norm(t).length < 8) return;
    const was = ear.key; ear.text(t);
    if (ear.key === was) return;
    if (talking) {
      if (/(停|停下|别说了|好了好了)$/.test(ear.key) && !/停/.test(talking)) return hush();
      // 它念着的时候你开口了：马上闭嘴听你说
      if (mineIn(ear.key, norm(talking)) < 3) return;
      barge = talking; hush(); openTill = Date.now() + OPEN;
    }
    lastHeard = Date.now(); note = '';
    // 还没做就又开口了：并进去重新听懂（等确认的那条留着，看这句是不是「发」）
    if (plan?.stage === 'grace') drop();
    paint();
  }

  setInterval(() => {
    if (talking && Date.now() > talkEnd) { talking = ''; next(); paint(); }   // 没等到「念完了」：不能一直不听
    tick(); watch();
  }, 100);
  let ticked = 0;
  function tick() {
    if (!on || !listening() || talking || held || performance.now() - ticked < 60) return;
    ticked = performance.now();
    // 正做着：说「停」就停；说别的，做完这件再听
    if (state === 'work') { if (ear.key && STOP.test(ear.key)) no(); return; }
    if (state === 'starting') return;
    const quiet = ear.silence(), t = performance.now();
    if (plan?.stage === 'grace' && t >= plan.until && !ear.maybe()) return yes();
    if (plan?.stage === 'confirm' && t > plan.until && !plan.stale) { plan.stale = true; paint(); }
    if (!ear.key || quiet < 350) return;
    // ADE 不在最前面：没叫名字的话不理，也不交给模型
    const mineNow = !away() || Date.now() < openTill || plan || ear.half, after = VoiceCore.called(ear.raw);
    if (!mineNow && after == null) { if (quiet > 900 || ear.key.length > 60) next(); return; }
    if (after != null && !norm(after)) { if (quiet > 700) { openTill = Date.now() + OPEN; chime(); again(_t('在，说吧')); } return; }
    const words = after ?? ear.raw;
    if (away()) openTill = Date.now() + OPEN;
    // 停一下又说「算了」：前面那句也不要了，不能并进去发出去
    if (STOP.test(ear.key.slice(ear.lines.at(-1)?.at ?? 0))) return no();
    if (plan?.stage === 'confirm' && !plan.stale) {
      if (YES.test(norm(words)) && !plan.v.options?.length) return yes();
      const who = pickWho(norm(words)); if (who) { plan.v.name = who; delete plan.v.options; return yes(); }
    }
    // 一停就先想着，不耽误；想的时候你又接着说，这次就不算（见 think）
    if (ear.key !== ear.readKey && ear.fails < 2 && quiet >= 450 && t - ear.textAt >= 250) return think(words, ear.key);
    // 它说你没说完，你却停下来了：不干等，让它按画面和前几句猜着做，猜不出就问一句短的
    if (state !== 'think' && ear.half === ear.key && ear.pushed !== ear.key && quiet >= 1600) { ear.pushed = ear.key; return think(words, ear.key, false, true); }
    if (ear.fails >= 2 && quiet > 1500) { $('#pilot-in').value = ear.raw; return again(_t('没听懂，字放进框里了，改一下按回车')); }
    // 只说了半句就停了：字放进框里，不丢
    if (ear.half === ear.key && ear.pushed === ear.key && state !== 'think' && quiet > 6000) { if (!$('#pilot-in').value) $('#pilot-in').value = ear.raw; again(_t('这句没说完，字放进框里了')); }
  }
  // 几个同名的里选：说名字，或者「第二个」
  function pickWho(k) {
    const l = plan.v.options ?? [], n = k.match(/第([一二两三四五六1-6])个/)?.[1];
    return n ? l[{一: 0, 二: 1, 两: 1, 三: 2, 四: 3, 五: 4, 六: 5}[n] ?? n - 1] : l.find(x => k.includes(norm(x)));
  }

  // ---- 听懂 ----
  const ask = (raw, typed, log = [], look = false, end = false) => invoke('pilot_read', {id: cur()?.id ?? '', screen: screen(), said: raw, typed: !!typed, did: log.join('\n').slice(-6000), look, end});
  async function think(raw, key, typed = false, end = false) {
    const me = ++seq, e = ear;
    state = typed && !listening() ? state : 'think'; if (!typed) e.readKey = key;
    paint();
    let v = null, bad = '';
    try { v = await ask(raw, typed, [], false, end); } catch (x) { bad = String(x); }
    // 刚又出声了：等等看是不是接着说
    while (!typed && me === seq && e.maybe()) await new Promise(r => setTimeout(r, 100));
    if (me !== seq || !on) return;
    if (state === 'think') state = 'listen';
    if (!v) { if (typed) { $('#pilot-in').value = raw; note = bad; } else { e.fails++; e.readKey = null; } return paint(); }
    if (typed) return v.acts.length ? go(v, raw, key, true) : again(_t('没看懂要做什么'));
    if (!e.key.startsWith(key)) { e.readKey = null; return paint(); }
    if (e.key !== key) return paint();          // 想的时候又接着说了：停下来再想一次
    e.fails = 0;
    if (!v.done && !end) { e.half = key; return paint(); }
    if (v.mine === false) return again('', true);
    if (!v.acts.length) return again(end ? _t('没听清要做什么，再说一次') : '', true);
    go(v, raw, key, false);
  }

  // ---- 做：动一下、看一眼结果，直到这句办完 ----
  // 做之前要不要等：now 马上做；grace 留 1.5 秒；confirm 等你说「确定」或点一下。看的是要动的那样东西，不听模型的
  function level(a) {
    switch (a.do) {
      case 'person': return 'confirm';
      case 'say': case 'new': case 'stop': return 'grace';
      case 'terminal': return !a.text ? 'now' : PEEK.test(a.text.trim()) ? 'grace' : 'confirm';
      case 'click': case 'point': { const l = Hands.level(a.el); return l !== 'pick' ? l : away() ? 'confirm' : 'grace'; }
      // 填好直接回车：弹窗里跟着红按钮的、发给同事的，先问
      case 'type': return a.name !== 'enter' ? 'now' : a.el.closest('#modal')?.querySelector('.danger') || a.el.id === 'rc-say' ? 'confirm' : 'grace';
    }
    return 'now';
  }
  // 从你说完那会儿算起，听懂花掉的时间不再另加；但至少留 0.9 秒看得清、来得及喊停
  const grace = () => Math.max(900, GRACE + 600 - (ear.key ? Math.min(ear.silence(), 60_000) : 0));
  const drop = () => { const p = plan; plan = null; job++; p?.answer(false); };
  const yes = () => { const p = plan; plan = null; p?.answer(true); };
  function no() { const had = plan || ear.key || state === 'work'; drop(); if (state === 'work') state = 'listen'; if (ear.key) did.push(`用户：${ear.raw.slice(0, 80)}\n你：（没做）`); again(had ? _t('没做') : ''); }
  function wait(a, stage, key) {
    if (state === 'work') state = 'listen';
    return new Promise(answer => { plan = {v: a, key, stage, until: performance.now() + (stage === 'grace' ? grace() : CONFIRM), answer};
      if (stage !== 'confirm') return paint();
      again('', true); did.push(`你：${verb(a)}${what(a).slice(0, 80)}，确定吗？`);
      speak(asks(a));
    });
  }
  async function go(v, raw, key, typed) {
    drop();
    const me = job, log = [], alive = () => me === job && on;
    let first = true, sure = null, said = '', looks = 0;
    const opened = () => [$('#modal'), document.querySelector('.menu')].map(x => x && !x.hidden ? x.innerText : '').join('\n').trim();
    const begin = () => {
      // 先换一段再做：做的这几秒里你说的，算下一句，不会丢
      if (first) { first = false; next(true); }
      if (listening()) state = 'work';
      paint();
    };
    for (let step = 0; ; step++) {
      let bad = false, look = false, peek = false; const was = opened();
      for (const a of v.acts) {
        a.voice = !typed;
        if (a.do === 'look') { look = true; continue; }
        try {
          if (a.do === 'click' || a.do === 'type') a.el = need(Hands.get(a.id), `${_t('画面变了，没找到')} ${a.id}`);
          if (a.do === 'point') a.el = need(Hands.point(a.text), _t('那里没有东西'));
          let lv = level(a);
          // 刚确认过的那一下弹出来的窗：窗里那个红按钮就是同一件事，不再问第二遍
          if (lv === 'confirm' && sure && a.el?.closest('#modal') && !sure.modal) { lv = 'now'; sure = null; }
          if (lv === 'grace' && typed) lv = 'now';
          if (lv !== 'now') {
            const modal = !$('#modal').hidden;
            if (!await wait(a, lv, first ? key : '')) return;
            if (!alive()) return;
            if (lv === 'confirm') { first = false; sure = {modal}; }
            if (a.el && !a.el.isConnected) a.el = need(Hands.get(a.id), _t('画面变了，再说一次'));
          }
          begin();
          const r = await act(a);
          if ((a.do === 'say' || a.do === 'new') && !typed) follow(a.do === 'new' ? S.sel : refs.get(a.id) ?? cur()?.id);
          if (a.do === 'tell') said = r; else { log.push(`${step + 1}. ${r}`); note = r.split('\n')[0]; }
          if (a.do === 'read' || (a.do === 'terminal' && a.text)) peek = true;
        } catch (e) { bad = true; said = String(e?.message ?? e); log.push(`${step + 1}. 没做成 ${a.do} ${a.id ?? ''}：${said}`); }
        if (!alive()) return;
        paint();
        if (bad) break;
        if (v.acts.length > 1) await Hands.settle();
      }
      // 它说办完了，可又弹出一个窗或菜单：多半还差一步（比如删除还要再点一下），再看一眼
      if (!v.more && !bad && !look && !peek) { await Hands.settle(); if (!alive()) return; const now = opened(); if (now && now !== was) peek = true; }
      if (!v.more && !bad && !look && !peek) break;
      if (step >= STEPS) { said = _t('试了很多步还没办完，停在这里了'); break; }
      begin(); await Hands.settle(); if (!alive()) return;
      if (look && ++looks > 4) { look = false; log.push('截图看过 4 次了，别再看'); }
      if (look) log.push(`${step + 1}. 看了截图（就是这张）`);
      try { v = await ask(raw, typed, log, look); } catch (e) { said = String(e); break; }
      if (!alive()) return;
      if (!v.acts.length) break;
    }
    const last = log.at(-1)?.replace(/^\d+\. /, '').split('\n')[0] ?? '';
    if (log.length || said) did.push(`用户：${raw.slice(0, 80)}\n你：${[last && `（${last.slice(0, 80)}）`, said.slice(0, 120)].filter(Boolean).join('')}`);
    if (state === 'work') state = 'listen';
    if (first) next(true);
    if (!ear.key) note = said || last;
    lastHeard = Date.now(); paint();
    if (typed) return;
    if (said) speak(said); else if (last) away() ? speak(last.split('：')[0]) : chime();
  }

  // ---- 你交代的活：做完了、要你拿主意了，主动说一声 ----
  const mind = new Map();                                        // 任务 → {busy, stopAt, was, told}
  const follow = id => { if (id && id !== 'new') mind.set(id, {busy: false, sentAt: Date.now(), was: convOf(id)?.doing ?? ''}); };
  let watched = 0;
  function watch() {
    if (!on || !loud || Date.now() - watched < 1000) return;
    watched = Date.now();
    if (talking || held || plan || !listening() || state === 'think' || state === 'work' || ear.key) return;   // 你在说、它在做：等一等再报
    const out = [];
    for (const [id, m] of mind) {
      const c = convOf(id); if (!c || c.archived) { mind.delete(id); continue; }
      const who = name(c).slice(0, 14), need = c.attention ?? attnOf(c)[0]?.attention;
      if (need) { if (m.told !== attnKind(need)) { m.told = attnKind(need); out.push(`${who}${need}`); } continue; }
      m.told = '';
      if (working(c)) { m.busy = true; m.stopAt = 0; m.was = c.doing ?? ''; continue; }
      if (!m.busy) { if (Date.now() - m.sentAt > 30 * 60_000) mind.delete(id); continue; }
      m.stopAt ||= Date.now();
      const gone = Date.now() - m.stopAt;
      // 停稳了再说；列表里那行结果是停下后重写的，等它换好
      if (gone < 5000 || ((c.doing ?? '') === m.was && gone < 20_000)) continue;
      mind.delete(id); out.push(`${who}${_t('做完了')}${away() && c.doing ? '，' + c.doing.split(/[。；;，,]/)[0].slice(0, 24) : ''}`);
    }
    if (out.length) { did.push(`你：${out.join('；')}`); note = out.join('\n'); speak(out.slice(0, 3).join('。') + (out.length > 3 ? `。${_t('还有')} ${out.length - 3} ${_t('个')}` : '')); }
  }
  const need = (x, msg) => { if (!x) throw new Error(msg); return x; };
  async function act(v) {
    const id = refs.get(v.id), text = (v.text ?? '').trim();
    switch (v.do) {
      case 'tell': return text;
      case 'close': { const m = document.querySelector('.menu'); if (!$('#modal').hidden) closeModal(); else if (m) m.remove(); else if (pk) closePick(); else if (S.pop) closePop(); else closeFile?.(); return _t('收起来了'); }
      case 'open': need(id && convOf(id), _t('没找到这个任务')); visit(id); return `${_t('打开了')}「${name(convOf(id))}」`;
      case 'project': { const p = need(proj(v.id), `${_t('没找到项目')}「${v.id}」`); $(`#rail [data-project="${CSS.escape(p.id)}"]`)?.click(); return `${_t('切到了')}「${p.name}」`; }
      case 'panel': { const b = need($(`#rail [data-pop="${CSS.escape(v.id)}"]`) ?? $(`[data-pop="${CSS.escape(v.id)}"]`), _t('没找到这个面板')); if (S.pop?.kind !== v.id) b.click(); return `${_t('打开了')}${b.dataset.tipMin ?? b.dataset.tip ?? ''}`; }
      case 'terminal': return terminal(v.id, text);
      case 'click': case 'point': { const n = Hands.name(v.el); Hands.click(v.el); return `${_t('点了')}「${n}」`; }
      case 'type': { const n = Hands.name(v.el); Hands.fill(v.el, text, v.name === 'enter'); return `「${n}」${_t('填了')}：${text.slice(0, 40)}${v.name === 'enter' ? _t('，按了回车') : ''}`; }
      case 'menu': {
        const el = Hands.get(v.id); if (el) { Hands.menu(el); return `${_t('打开了菜单')}「${Hands.name(el)}」`; }
        // 归档的、不在 T 编号里的任务：写名字也行
        const old = id || proj(v.id) ? null : (S.overview?.conversations ?? []).find(c => name(c) === v.id);
        const p = id || old ? null : need(proj(v.id), `${_t('没找到')}「${v.id}」`), x = innerWidth / 2 - 90, y = 120;
        if (old) { taskMenu(old.id, x, y); return `${_t('打开了菜单')}「${name(old)}」`; }
        if (id) taskMenu(id, x, y); else projectMenu(p.id, x, y);
        return `${_t('打开了菜单')}「${id ? name(convOf(id)) : p.name}」`;
      }
      case 'key': need({esc: () => escBack({preventDefault() {}}), 'cmd+b': () => toggleRail(), 'cmd+\\': () => toggleFocus(), 'cmd+n': () => newTask()}[v.id], _t('不会按这个键'))(); return `${_t('按了')} ${v.id}`;
      case 'scroll': return Hands.scroll(v.id || 'body', text);
      case 'read': return `${v.id} 的内容：\n${Hands.read(v.id)}`;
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
  // 终端：默认就是项目的 shell；命令写进去并回车，再把输出带回来
  async function terminal(id, cmd) {
    if (id === 'off') { await toggleDrawer(false); return _t('终端收起来了'); }
    const p = need(projectOf(S.project), _t('先选一个项目')), was = $('#drawer').hidden;
    if (was || id !== 'shell' || !cmd) await toggleDrawer(true, false, id === 'cli');
    need(!$('#drawer').hidden, _t('远程项目暂时开不了终端'));
    if (!cmd) return id === 'cli' ? _t('打开了它自己的窗口') : _t('打开了终端');
    need(!p.host, _t('远程项目暂时开不了终端'));
    await new Promise(r => setTimeout(r, was ? 1200 : 0));
    await invoke('pty_write', {id: shellId(p.path, shellPick(p)), data: cmd.replace(/[\r\n]+/g, ' ') + '\r'});
    await new Promise(r => setTimeout(r, 1200));
    return `${_t('在终端里跑了')}：${cmd}\n${Hands.read('terminal').slice(-1500)}`;
  }
  const proj = n => { const l = S.overview?.projects ?? []; return n ? l.find(p => p.name === n) ?? l.find(p => p.name.includes(n) || n.includes(p.name)) : null; };
  // 别的项目的任务：先切过去再打开
  function visit(id) { const p = convOf(id)?.project; if (p && p !== S.project) $(`#rail [data-project="${CSS.escape(p)}"]`)?.click(); open(id); }

  // ---- 开关 ----
  function toggle() {
    if (on) { mute(); drop(); on = false; state = 'off'; note = ''; talking = held = ''; mind.clear(); keep('pilot-on', ''); bar()?.remove(); return mark(); }
    on = true; note = ''; did = []; tries = 0; keep('pilot-on', '1'); mount(); mark(); listen();
  }
  const mark = () => $('[data-pilot="open"]')?.classList.toggle('on', on);
  const mic = () => { tries = 0; listening() ? mute() : listen(); };
  S.pilot = {toggle, on: () => on, get state() { return state; }};

  // 点小条不能把开着的菜单、面板带关了（正等着确认的就是里面的东西）：在最前面接住，不往下传
  addEventListener('click', e => {
    const b = e.target.closest?.('[data-pilot],[data-pilot-who]');
    if (!b && !e.target.closest?.('#pilot')) return;
    e.stopImmediatePropagation();
    if (!b) return;
    if (b.dataset.pilotWho && plan) { plan.v.name = plan.v.options[+b.dataset.pilotWho]; delete plan.v.options; return yes(); }   // 名字是你点的，话也看见了：直接发
    const dismiss = () => { plain = false; keep('pilot-plain', '1'); paint(); };
    ({open: toggle, close: toggle, mute: mic, yes, no, plain: dismiss, tone: () => { invoke('pilot_tone').catch(() => {}); dismiss(); }, loud: () => { loud = !loud; keep('pilot-quiet', loud ? '' : '1'); if (!loud && talking) { hush(); next(); } paint(); }})[b.dataset.pilot]?.();
  }, true);
  document.addEventListener('keydown', e => {
    if (!on) return;
    const mine = e.target.id === 'pilot-in';
    if (e.key === 'Escape' && (plan || mine || state === 'work')) { e.preventDefault(); e.stopImmediatePropagation(); if (plan || state === 'work') return no(); if (e.target.value) e.target.value = ''; else e.target.blur(); return; }
    if (mine && e.key === 'Enter' && !composing(e)) {
      e.preventDefault(); e.stopPropagation(); const t = e.target.value.trim();
      if (t) { e.target.value = ''; if (plan?.stage === 'grace') drop(); think(t, norm(t), true); } else if (plan && !plan.v.options?.length) yes();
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
  // 听写（按住右 ⌘ / 输入框的麦克风）用麦克风时让给它，用完接着听；切到别的 App 不停
  const pause = () => { if (on && listening()) { talking = held = ''; mute(); resume = true; } };
  const back = () => { if (on && resume) { resume = false; listen(); } };
  addEventListener('dictate', e => { if (e.detail) pause(); else setTimeout(back, 300); });
  // 上次没关：开 ADE 就接着听
  if (keep('pilot-on') === '1') { const go = () => S.overview ? on || toggle() : setTimeout(go, 500); setTimeout(go, 1500); }
})();
