// 要输密码、验证码的命令：agent 不再弹系统终端，在这里出一张卡片。输的东西直接交给那条命令，不进对话、不存。
// 比 app.js 先加载，这里只在函数里用 app.js 的东西。
async function loadSecrets(id) {
  const list = await invoke('secret_cards', {id}).catch(() => []), box = $('#rc-secret') ?? $('#secretcard');
  if (!box || S.sel !== id) return;
  setHtml(box, (list ?? []).map(secretHtml).join(''));
  if (S.detail?.conversation?.id === id) renderAttn(S.detail.conversation);  // 卡片出来了，横条里同一件事就收起
}
function secretHtml(j) {
  const who = convOf(S.sel)?.role === '接待' ? '' : j.from ? `「${esc(j.from)}」` : esc(modelName(convOf(S.sel)?.cli ?? 'claude'));
  const again = j.state === 'again', wait = j.state === 'running';
  return `<div class="scard" data-job="${esc(j.id)}"><div class="shead">${icon('lock')}<b>${who}${convOf(S.sel)?.role === '接待' ? _t('重新登录') : again ? _t('还要你输一下') : wait ? _t('的命令正在跑') : _t('要你输一下密码')}</b>
      <button type="button" class="icon-btn" data-secret-no data-tip="${wait || again ? _t('停掉这条命令') : _t('不输了，告诉它取消')}">${icon('x')}</button></div>
    <div class="swhy">${esc(j.why)}</div><pre>${esc(j.cmd)}</pre>
    ${again ? `<div class="sask">${esc(j.prompt)}</div>` : ''}
    ${wait ? '' : `<form><input ${j.hidden ? 'type="password"' : 'type="text"'} autocomplete="off" spellcheck="false" placeholder="${!j.hidden ? _t('在这里回答') : again ? _t('在这里输，回车交给它') : _t('在这里输，回车就开始')}"><button class="icon-btn go" data-tip="${again ? _t('交给它') : _t('交给它，开始跑')}">${icon('check')}</button></form>
    <small>${_t('只交给这条命令：不保存，不进对话，它也看不到')}</small>`}</div>`;
}
document.addEventListener('submit', e => {
  const card = e.target.closest('.scard'); if (!card) return;
  e.preventDefault();
  const inp = card.querySelector('input'), text = inp.value; if (!text) return inp.focus();
  inp.value = ''; inp.disabled = true; S.secretAt = Date.now();
  invoke('secret_answer', {id: card.dataset.job, text}).catch(err => { inp.disabled = false; S.secretAt = 0; toast(String(err)); }).then(() => loadSecrets(S.sel));
});
document.addEventListener('click', e => {
  const no = e.target.closest('[data-secret-no]'); if (!no) return;
  S.secretAt = Date.now();
  invoke('secret_cancel', {id: no.closest('.scard').dataset.job}).catch(err => toast(String(err))).then(() => loadSecrets(S.sel));
});
window.__TAURI__.event.listen('secret-changed', () => { if (S.sel && S.sel !== 'new') loadSecrets(S.sel); });
