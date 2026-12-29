// 首页里的真界面：自动演一遍；你一伸手（点、滚）就停下来，换你自己玩
(() => {
  const {tasks, messages, live} = DEMO, scene = new URLSearchParams(location.search).get('scene') || 'desk';
  const $q = q => document.querySelector(q), wait = ms => new Promise(r => setTimeout(r, ms)), copy = x => JSON.parse(JSON.stringify(x));
  const first = copy({tasks, messages, live}), hand = $q('#hand');
  let turn = 0, mine = false;
  const T = id => tasks.find(t => t.id === id);
  async function draw() { lastOverview = ''; lastDetail = ''; await refreshOverview(); await refreshDetail(); }
  function set(id, more) { Object.assign(T(id), more, {last_at: Date.now()}); }
  function step(id, status, steps, began) { live[id] = {id, status, started: began, count: steps.length + 6, steps}; DEMO_EMIT('task-live', live[id]); }
  function reset() {
    tasks.splice(0, tasks.length, ...copy(first.tasks));
    for (const [o, f] of [[messages, first.messages], [live, first.live]]) { Object.keys(o).forEach(k => delete o[k]); Object.assign(o, copy(f)); }
    for (const k in pending) delete pending[k];
    Object.values(live).forEach(v => DEMO_EMIT('task-live', v));
  }
  // 你选了、说了什么：它就接着干，几秒后做完
  const REPLY = {'t-pay': t => /选 ?B|不存/.test(t) ? '好，不存。每次进来都从第一步重新填，16 个测试都过了。' : /选 ?A|草稿/.test(t) ? '草稿加好了：回来接着填，退出登录时清掉。补了 2 个测试，18 个全过。' : null};
  async function work(id, text) {
    const t0 = turn, began = Date.now(), steps = [];
    (messages[id] ??= []).push({role: 'user', text, at: began});
    set(id, {status: 'busy', live: true, attention: null});
    step(id, '看相关代码', steps, began); await draw();
    for (const s of id === 't-pay' ? ['改 src/checkout/useDraft.ts', '写 useDraft.spec.ts', '运行 npm test -- checkout'] : ['看相关代码', '改好了，在跑测试']) {
      await wait(1100); if (t0 !== turn) return;
      steps.push({text: s, at: Date.now()}); step(id, s, steps, began); await draw();
    }
    await wait(1500); if (t0 !== turn) return;
    messages[id].push({role: 'assistant', at: Date.now(), text: REPLY[id]?.(text) ?? '这里是演示，话我收到了。装好 ADE，它就能真的动手干。'});
    set(id, {status: 'idle'}); live[id] = {id, status: null, started: began, ended: Date.now(), count: steps.length + 6, steps}; DEMO_EMIT('task-live', live[id]); await draw();
  }
  Object.assign(DEMO_ANSWERS, {
    send_to_task: ({id, text}) => { work(id, text); return null; }, resume_conversation: ({id, prompt}) => { work(id, prompt); return null; },
    pilot_start: () => null, pilot_next: () => null, pilot_say: () => null, asr_stop: () => null, asr_cancel: () => null,
    pilot_read: () => ({mine: true, done: true, more: false, acts: [{do: 'panel', id: 'usage'}]}),
    asr_read: () => ({odd: '买点→埋点', why: '', clean: '看下这周的埋点报表，哪天掉得最多', act: null, send: 'wait', sendSrc: null}),
  });
  async function point(q, click = true) {
    const el = typeof q === 'string' ? $q(q) : q; if (!el) return;
    const r = el.getBoundingClientRect(); hand.classList.add('on'); hand.style.transform = `translate(${r.left + Math.min(r.width / 2, 90)}px,${r.top + r.height / 2}px)`;
    await wait(950); if (!click || mine) return;
    hand.classList.add('tap'); await wait(140); hand.classList.remove('tap'); el.click();
  }
  const go = async id => { S.project = T(id).project; S.tabs = [id]; S.sel = id; await draw(); };

  // 你自己动手了
  const OK = '[data-open],[data-project],[data-pk],.aopt,[data-pick],[data-choice],#menucard button,#todocard button,#feedbox button,#sendbtn,textarea,[data-pop],#pop *,.theme,[data-theme]';
  addEventListener('pointerdown', () => { if (!mine) { mine = true; hand.classList.remove('on'); parent.postMessage('ade-demo-mine', '*'); } }, true);
  addEventListener('click', e => { if (e.isTrusted && (!e.target.closest(OK) || e.target.closest('[data-open="new"],[data-new]'))) { e.stopImmediatePropagation(); e.preventDefault(); } }, true);

  const focusOnly = () => document.body.classList.contains('focus');
  const heard = (k, t, more) => parent.postMessage({ade: 'heard', k, t, ...more}, '*');
  const PLAY = {
    async desk() {
      reset(); set('t-pay', {status: 'busy'}); const ask = messages['t-pay'].pop(); step('t-pay', '运行 npm test -- checkout', copy(first.live['t-pay'].steps), Date.now() - 9 * 60e3);
      await go(focusOnly() ? 't-pay' : 't-img'); await wait(1700);
      messages['t-pay'].push(ask); set('t-pay', {status: 'idle'}); live['t-pay'] = copy(first.live['t-pay']); DEMO_EMIT('task-live', live['t-pay']); await draw(); await wait(1100);
      if (mine) return; if (!focusOnly()) { await point('#list [data-open="t-pay"]'); await wait(1500); }
      if (mine) return; const a = [...document.querySelectorAll('#todocard button,#feedbox button')].find(b => /存成草稿/.test(b.textContent)); await point(a); hand.classList.remove('on');
      await wait(8200);
    },
    async voice() {
      reset(); heard(); await go('t-img'); await wait(500); $q('[data-mic]')?.click(); await wait(500);
      const say = '看下这周的买点报表，哪天掉得最多', beat = setInterval(() => DEMO_EMIT('asr', {level: .25 + .7 * Math.random()}), 90);
      DEMO_EMIT('asr', {voice: true});
      for (let i = 1; i <= say.length; i++) { DEMO_EMIT('asr', {partial: say.slice(0, i)}); await wait(120); }
      heard('听到', '看下这周的买点报表');
      clearInterval(beat); DEMO_EMIT('asr', {voice: false, level: 0}); await wait(1300); heard('写成', '看下这周的埋点报表', {b: '埋点', good: 1}); await wait(2600);
      document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true})); const r = $q('#reply'); if (r) r.value = ''; await wait(600);
      heard(); if (mine) return; if (!S.pilot.on()) S.pilot.toggle(); await wait(400); DEMO_EMIT('asr', {ready: true}); DEMO_EMIT('asr', {fresh: true});
      const cmd = '小优小优，看下用量'; for (let i = 1; i <= cmd.length; i++) { DEMO_EMIT('asr', {partial: cmd.slice(0, i), level: .3 + .6 * Math.random()}); await wait(130); }
      heard('听到', cmd); setTimeout(() => heard('已打开', '用量面板', {good: 1}), 1500);
      for (let i = 0; i < 45; i++) { DEMO_EMIT('asr', {level: 0}); await wait(100); }
      if (S.pop) closePop(); if (S.pilot.on()) S.pilot.toggle(); await wait(500);
    },
  };
  // 窄的地方只留对话那一栏
  document.body.classList.add('rail-min'); if (new URLSearchParams(location.search).has('focus')) document.body.classList.add('focus');
  let on = true; addEventListener('message', e => { if (e.data === 'pause') on = false; if (e.data === 'play') on = true; });
  (async () => {
    await wait(300); parent.postMessage('ade-demo-ready', '*');
    while (!mine) { if (!on) { await wait(400); continue; } turn++; try { await PLAY[scene](); } catch (e) { console.error(e); await wait(3000); } }
  })();
})();
