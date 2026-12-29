// 技能自动更新：没改过的 ADE 自己换成新版；你改过的左右对比着看，再决定换不换
const upWait = () => (S.skillUp?.skills ?? []).filter(x => x.update);
const upOf = k => upWait().find(x => [k.dirs.claude, k.dirs.codex].some(d => d && d.split('/').pop() === x.dir));

function gotSkillUp(v, quiet) {
  const old = S.skillUp; S.skillUp = v;
  if (old && v?.updates?.[0]?.at !== old.updates?.[0]?.at) refreshSkills();
  renderSettings?.(); if (S.pop?.kind === 'skills') renderPop();
  // 新出来的才提醒，同一批不重复弹
  const key = upWait().map(x => x.path + x.latest).sort().join('\n');
  let seen = ''; try { seen = localStorage.getItem('skill-up-seen') ?? ''; if (key !== seen) localStorage.setItem('skill-up-seen', key); } catch {}
  if (!quiet && key && upWait().some(x => !seen.split('\n').includes(x.path + x.latest)))
    toastAct(_t('{0} 个技能有新版本，你改过，需要你决定', upWait().length), _t('去看看'), () => { S.skTab = 'skills'; S.skupOpen = true; if (S.pop?.kind !== 'skills') openPop('skills', $('#rail [data-pop="skills"]') ?? $('#rail') ?? document.body); else renderPop(); });
}
async function refreshSkills() {
  try { S.catalog = normCatalog(await invoke('local_catalog')); S.skillText = {}; } catch {}
  S.skillHealth = null; loadSkillHealth();
}
async function loadSkillUp() { try { gotSkillUp(await invoke('skill_updates'), true); } catch { S.skillUp = null; } }
addEventListener('DOMContentLoaded', () => { T.event.listen('skill-updates', e => gotSkillUp(e.payload)); setTimeout(loadSkillUp, 8000); });

async function skillUpDo(op, x, ok) {
  if (S.skupBusy) return;
  S.skupBusy = x?.dir ?? op; if (S.pop?.kind === 'skills') renderPop();
  try {
    const v = await invoke('skill_update_do', {op, name: x?.dir ?? '', version: x?.latest ?? null});
    S.skupBusy = null; gotSkillUp(v, true);
    if (v.error) toast(v.error, true); else if (ok) toast(ok);
    return true;
  } catch (e) { S.skupBusy = null; toast(String(e), true); if (S.pop?.kind === 'skills') renderPop(); }
}

const upIcon = (ic, tip, attrs, cls = '', sub = '') => `<button class="icon-btn ${cls}" ${attrs} aria-label="${tip}" data-tip="${tip}"${sub ? ` data-tip-sub="${sub}"` : ''}${S.skupBusy ? ' disabled' : ''}>${icon(ic)}</button>`;
function skillUpHtml() {
  const u = S.skillUp; if (!u || (!u.on && !u.can)) return '';
  const spin = '<span class="spin"></span>';
  if (!u.on) return `<div class="skh skup"><div class="skh-bar"><b>${u.invalid ? _t('自动更新已失效') : _t('技能不会自动更新')}</b><span class="sub">${u.invalid ? _t('太久没用，重新开启即可') : _t('开启后，从技能库安装的技能会保持最新')}</span><span class="skh-sp"></span>
    ${S.skupBusy === 'enable' ? `${spin}<span class="sub">${_t('正在开启并检查…')}</span>` : `<button class="ghost sm" data-skup="enable" data-tip="${_t('没改过的自动更新，你改过的由你决定')}" data-tip-sub="${_t('会在 Claude Code、Codex 的配置里加一项自动检查，改之前先备份')}">${icon('reset')}${_t('开启自动更新')}</button>`}</div></div>`;
  const wait = upWait(), ups = u.updates ?? [], bad = u.skills.filter(x => x.state === 'failed');
  const ver = x => x.version ? `v${x.version} → v${x.latest}` : `${_t('新版')} v${x.latest}`;
  const row = x => `<div class="skh-row"><b>${esc(x.name)}</b><span class="sub">${ver(x)} · ${x.state === 'changed' ? _t('你改过') : _t('和线上的版本都对不上：改过，或版本太老')}</span><span class="skh-sp"></span>${S.skupBusy === x.dir ? spin : upIcon('scan-search', _t('对比后决定'), `data-skup-diff="${esc(x.dir)}"`)}</div>`;
  return `<div class="skh skup"><div class="skh-bar">${wait.length ? `<b class="skh-n">${wait.length}</b><span>${_t('个有新版本，需要你决定')}</span><button class="ghost sm" data-skup-open>${S.skupOpen ? _t('收起') : _t('查看')}</button>` : `<b>${_t('自动更新已开启')}</b>`}
      ${bad.length ? `<span class="skh-chip" data-tip="${esc(bad.map(x => `${x.name}：${x.error}`).join('\n'))}">${bad.length} ${_t('个没更新成功')}</span>` : ''}
      <span class="sub">${u.checkedAt ? `${_t('上次检查')} ${when(u.checkedAt)}` : ''}</span><span class="skh-sp"></span>
      ${ups.length ? upIcon('history', _t('最近更新'), 'data-skup-hist', S.skupHist ? 'on' : '') : ''}${S.skupBusy === 'check' ? spin : upIcon('reset', _t('现在检查'), 'data-skup="check"')}${upIcon('stop', _t('关闭自动更新'), 'data-skup="off"', '', _t('已安装的技能不受影响'))}</div>
    ${S.skupOpen && wait.length ? `<div class="skh-list">${wait.map(row).join('')}</div>` : ''}
    ${S.skupHist && ups.length ? `<div class="skh-list"><div class="skh-row sub">${_t('最近更新')}</div>${ups.slice(0, 20).map(x => `<div class="skh-row"><b>${esc(x.name)}</b><span class="sub">${x.from ? `v${x.from} → v${x.to}` : `${_t('更新到')} v${x.to}`} · ${when(x.at)}</span></div>`).join('')}</div>` : ''}</div>`;
}

// 两份文字逐行对齐：[左行号, 右行号]，一边没有就是 null。中间差得太多时整段换，不硬算
function alignLines(a, b) {
  let s = 0, e = 0; const out = [];
  while (s < a.length && s < b.length && a[s] === b[s]) s++;
  while (e < a.length - s && e < b.length - s && a[a.length - 1 - e] === b[b.length - 1 - e]) e++;
  for (let i = 0; i < s; i++) out.push([i, i]);
  const n = a.length - s - e, m = b.length - s - e, L = [], R = [];
  const flush = () => { for (let i = 0; i < Math.max(L.length, R.length); i++) out.push([L[i] ?? null, R[i] ?? null, 1]); L.length = R.length = 0; };
  if (n * m > 4e6) { for (let i = 0; i < n; i++) L.push(s + i); for (let j = 0; j < m; j++) R.push(s + j); }
  else {
    const w = m + 1, D = new Uint32Array((n + 1) * w);
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) D[i * w + j] = a[s + i] === b[s + j] ? D[(i + 1) * w + j + 1] + 1 : Math.max(D[(i + 1) * w + j], D[i * w + j + 1]);
    let i = 0, j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && a[s + i] === b[s + j]) { flush(); out.push([s + i++, s + j++]); }
      else if (j >= m || (i < n && D[(i + 1) * w + j] >= D[i * w + j + 1])) L.push(s + i++);
      else R.push(s + j++);
    }
  }
  flush();
  for (let i = 0; i < e; i++) out.push([a.length - e + i, b.length - e + i]);
  return out;
}
const upLines = t => t == null || t === '' ? [] : t.replace(/\n$/, '').split('\n');
function upFile(f, latest) {
  const tag = {changed: _t('有改动'), added: _t('新版新增'), deleted: _t('新版删掉了')}[f.kind];
  const head = `<div class="skup-f"><b>${esc(f.path)}</b><span class="sub">${tag}</span></div>`;
  if (f.skip) return `${head}<div class="sub skup-skip">${f.skip === 'big' ? _t('文件太大，不在这里显示') : _t('不是文本，不在这里显示')}</div>`;
  const a = upLines(f.old), b = upLines(f.new), rows = alignLines(a, b), CTX = 3, near = rows.map(() => false);
  rows.forEach((r, i) => { if (r[2]) for (let k = Math.max(0, i - CTX); k <= Math.min(rows.length - 1, i + CTX); k++) near[k] = true; });
  const line = ([i, j, c]) => rvLine(i == null ? null : a[i], i == null ? 0 : i + 1, j == null ? null : b[j], j == null ? 0 : j + 1, c ? 'chg' : '');
  let html = `<div class="sd sdh"><b>${_t('你现在的')}</b><b>${_t('新版')} v${latest}</b></div>`;
  for (let i = 0; i < rows.length;) {
    if (near[i]) { html += line(rows[i++]); continue; }
    let j = i; while (j < rows.length && !near[j]) j++;
    html += `<button class="rvmore" data-skup-more>${icon('chevron')}${_t('没改的 {0} 行', j - i)}</button><div hidden>${rows.slice(i, j).map(line).join('')}</div>`; i = j;
  }
  return `${head}<div class="sdiff">${html}</div>`;
}
async function openSkillDiff(dir) {
  const x = upWait().find(s => s.dir === dir); if (!x || S.skupBusy) return;
  const show = (html, extra = '') => { openSide(x.name, `${x.version ? `v${x.version} → ` : ''}v${x.latest}`, html, extra); $('#fileview').classList.add('skill', 'wide', 'skupview'); placeSide(); };
  S.skillOpen = null; show(`<div class="empty"><span class="spin"></span>${_t('正在对比…')}</div>`);
  const tag = $('#fileview').dataset.skup = dir + Date.now(), still = () => !$('#fileview')?.hidden && $('#fileview').dataset.skup === tag && $('#fileview').classList.contains('skupview');
  try {
    const d = await invoke('skill_update_do', {op: 'diff', name: dir, version: null}); if (!still()) return;
    const diff = d.files.filter(f => f.kind !== 'mine'), mine = d.files.filter(f => f.kind === 'mine');
    show(`<div class="sub skup-note">${_t('更新前会备份你现在的这份')}${mine.length ? ` · ${_t('你自己加的文件会保留：')}${esc(mine.map(f => f.path).join('、'))}` : ''}</div>${diff.length ? diff.map(f => upFile(f, d.latest)).join('') : `<div class="empty">${_t('内容一样，更新后只是记上版本号')}</div>`}`,
      `<button class="icon-btn" data-skup-keep="${esc(dir)}" aria-label="${_t('保留我的')}" data-tip="${_t('保留我的')}" data-tip-sub="${_t('这个版本不再提醒，出更新的版本再说')}">${icon('pin')}</button><button class="icon-btn go" data-skup-ok="${esc(dir)}" data-v="${d.latest}" aria-label="${_t('更新到新版')}" data-tip="${_t('更新到新版')}" data-tip-sub="${_t('更新前会备份你现在的这份')}">${icon('check')}</button>`);
  } catch (e) { if (still()) show(`<div class="empty">${esc(String(e))}</div>`); }
}
document.addEventListener('click', async e => {
  const b = e.target.closest?.('[data-skup],[data-skup-open],[data-skup-hist],[data-skup-diff],[data-skup-more],[data-skup-keep],[data-skup-ok]'); if (!b) return;
  e.stopImmediatePropagation(); hideTip(); const d = b.dataset;
  if ('skupMore' in d) { b.nextElementSibling.hidden = false; b.remove(); }
  else if ('skupOpen' in d) { S.skupOpen = !S.skupOpen; renderPop(); }
  else if ('skupHist' in d) { S.skupHist = !S.skupHist; renderPop(); }
  else if ('skupDiff' in d) openSkillDiff(d.skupDiff);
  else if ('skup' in d) skillUpDo(d.skup, null, {enable: _t('自动更新已开启'), check: _t('检查完成'), off: _t('自动更新已关闭')}[d.skup]);
  else {
    const dir = d.skupKeep ?? d.skupOk, x = upWait().find(s => s.dir === dir); if (!x) return;
    b.parentElement.querySelectorAll('[data-skup-keep],[data-skup-ok]').forEach(n => n.disabled = true);
    const done = await skillUpDo('skupOk' in d ? 'update' : 'keep', {...x, latest: d.v ? +d.v : x.latest}, 'skupOk' in d ? _t('更新好了，原来的已备份') : _t('保留了你的这份'));
    if (done) closeFile(); else openSkillDiff(dir);
  }
}, true);
