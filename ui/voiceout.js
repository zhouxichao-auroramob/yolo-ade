// 语音模式念出来用哪个声音：设置里选、试听、下载。试听是事先录好的，没下载也能听
ICONS['sound-on'] ??= '<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="M15.5 9a4 4 0 0 1 0 6"/><path d="M18 6.5a7.6 7.6 0 0 1 0 11"/>';
ICONS['sound-off'] ??= '<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="m16 9.5 5 5"/><path d="m21 9.5-5 5"/>';
const VoiceOut = (() => {
  const LIST = [['dylan', 'Dylan', _t('男声，年轻，带一点北京口音')], ['serena', 'Serena', _t('女声，温和')], ['vivian', 'Vivian', _t('女声，明亮')], ['uncle_fu', 'Uncle Fu', _t('男声，低沉')], ['system', _t('系统声音'), _t('不用下载，念得比较生硬')]];
  let st = null, trying = null;
  const tape = new Audio(), at = new URL('voices/', document.currentScript.src); tape.onended = quiet;
  const paint = () => { renderSettings(); if (S.pop?.kind === 'voice') renderPop(); S.pilot?.paint(); };
  const got = v => { const was = st?.state; st = v; if (was === 'getting' && v.state === 'ready') toast(_t('语音下载好了，语音模式下一句就会用它')); paint(); };
  const load = () => invoke('voice_out').then(got).catch(() => {});
  function quiet() { trying = null; tape.pause(); speechSynthesis.cancel(); if (S.pop?.kind === 'voice') renderPop(); }
  function hear(k) {
    const same = trying === k; quiet(); if (same) return;
    trying = k;
    const over = () => { if (trying === k) quiet(); };   // 已经换听别的了，迟到的不算
    if (k !== 'system') { tape.src = at + k + '.m4a'; tape.play().catch(over); }
    else { const u = new SpeechSynthesisUtterance('登录页改完了，测试都过了，要不要现在提交？'); u.lang = 'zh-CN'; u.onend = u.onerror = over; speechSynthesis.speak(u); }
    renderPop();
  }
  const get = () => { st = {...st, state: 'getting', pct: 0, error: null}; paint(); invoke('voice_out_get').catch(e => { toast(String(e)); load(); }); };
  async function choose(k) { const old = st; st = {...st, voice: k}; paint(); try { await invoke('voice_out_choose', {voice: k}); } catch (e) { st = old; paint(); toast(String(e)); } }
  function foot() {
    if (st.state === 'getting') return `<div class="vo-get"><div class="updbar"><i style="width:${st.pct ?? 0}%"></i></div><p class="hint">${_t('正在下载')} ${st.pct ?? 0}%${_t('，可以先做别的；下好之前用系统声音')}</p></div>`;
    if (st.state === 'unfit') return `<p class="pop-note">${_t('这台电脑只能用系统声音：其他声音需要 Apple 芯片和 macOS 15 或更高版本。')}</p>`;
    if (st.state === 'ready' || st.voice === 'system') return `<p class="pop-note">${_t('声音在这台电脑上生成，不联网。语音模式打开时约占 2 GB 内存，10 分钟没用到会自动释放。')}</p>`;
    return `<div class="vo-get">${st.error ? `<p class="pop-note bad">${esc(_tb(st.error))}</p>` : ''}<p class="pop-note">${_t('除系统声音外，其他声音要先下载，约 2 GB，四个一起下载；下好之前用系统声音。')}</p><button class="primary" data-vo-get>${icon('download')}${st.error ? _t('继续下载') : _t('下载')}</button></div>`;
  }
  const off = k => k !== 'system' && st.state === 'unfit', using = () => off(st.voice) ? 'system' : st.voice;
  const html = () => `<div class="pop-title">${_t('朗读声音')}</div><p class="pop-note">${_t('语音模式把结果念给你听时用的声音')}</p><div class="pop-body">${!st ? '' : `<div class="vo-list" role="radiogroup">${LIST.map(([k, n, d]) => { const on = using() === k; return `<div class="vo-row${on ? ' on' : ''}">
      <button class="vo-pick" role="radio" aria-checked="${on}" data-vo="${k}" ${off(k) ? 'disabled' : ''}><i></i><span><b>${n}</b><em>${d}</em></span></button>
      <button class="icon-btn" data-vo-try="${k}" data-tip="${trying === k ? _t('停止') : _t('试听')}">${icon(trying === k ? 'stop' : 'play')}</button></div>`; }).join('')}</div>${foot()}`}</div>`;
  addEventListener('DOMContentLoaded', () => { T.event.listen('voice-out', e => got(e.payload)); load(); });
  document.addEventListener('click', e => {
    const b = e.target.closest?.('[data-vo],[data-vo-try],[data-vo-get]'); if (!b) return;
    if (b.dataset.vo) choose(b.dataset.vo); else if (b.dataset.voTry) hear(b.dataset.voTry); else get();
  });
  return {html, get, quiet, sum: () => !st ? '' : st.state === 'getting' ? st.pct + '%' : LIST.find(l => l[0] === using())?.[1] ?? '', missing: () => st?.state === 'none' && st.voice !== 'system' && S.pop?.kind !== 'voice'};
})();
