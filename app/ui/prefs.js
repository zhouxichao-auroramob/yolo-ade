// 任务设置的同步（型号、档位、Ultracode、权限、子任务、评审、转翻译）：后台说哪个任务变了，就拿整份回来重画。
// 比 app.js 先加载（那边一启动就要用 PREF_CMD），所以这里只在函数里用 app.js 的东西。
// 不管是这里改的、手机改的、另一台 Mac 改的，都走这一条，别的地方不用各自记着刷新。
const PREF_CMD = /^(set_task_model|set_task_ultra|set_task_perm|set_kid_spec|set_review_spec|set_review_off|translate_set)$/;
const prefsHot = new Map();   // 正在这里改的任务：[最后一次动的时间, 还没存完的个数]
const prefsWait = new Map();
function touchPrefs(id, p) {
  const h = prefsHot.get(id) ?? {at: 0, n: 0}; prefsHot.set(id, h);
  h.at = Date.now(); h.n++;
  const end = () => { h.n--; h.at = Date.now(); };
  p.then(end, end);
}
// 手还在拖滑杆时先不重画（不然会跳回上一格），停手半秒再对
async function loadPrefs(id) {
  if (!id) return void invoke('get_compact_at').then(v => { S.compactAt = v ?? null; if (S.detail) setHtml($('#ctxhud'), ctxHtml(S.detail.context)); }).catch(() => {});
  clearTimeout(prefsWait.get(id)); prefsWait.delete(id);
  const h = prefsHot.get(id), left = h ? h.at + 500 - Date.now() : 0;
  if (h?.n > 0 || left > 0) return void prefsWait.set(id, setTimeout(() => loadPrefs(id), Math.max(left, 200)));
  const at = h?.at, p = await invoke('task_prefs', {id}).catch(() => null);
  if (!p) return;
  if (prefsHot.get(id)?.at !== at) return loadPrefs(id);   // 读的这会儿又动了
  applyPrefs(id, p);
}
function applyPrefs(id, p) {
  const c = convOf(id), root = trRoot(id), spec = s => s && {...s, forced: true};
  const put = (box, k, v) => { if (v) box[k] = v; else delete box[k]; };
  S.taskSpec[id] = {cli: p.cli || c?.cli || 'claude', model: p.model ?? null, effort: p.effort ?? null, host: p.host ?? c?.host ?? null};
  (S.ultra ??= {})[id] = !!p.ultra;
  S.perm[id] = p.perm;
  put(S.kidSpec, id, spec(p.kidSpec));
  put(S.revSpec, id, spec(p.reviewSpec));
  (S.revOff ??= {})[id] = !!p.reviewOff;
  if (p.translate) S.tr[root] = p.translate;
  // 列表里也写着型号
  if (c) { c.model = p.model ?? null; c.effort = p.effort ?? null; }
  document.querySelectorAll(`[data-pick="task:${id}"]`).forEach(b => { b.outerHTML = pill(S.taskSpec[id], 'task:' + id); });
  document.querySelectorAll(`[data-perm="${id}"]`).forEach(b => { b.outerHTML = permPill(id, b.dataset.cli); });
  if (S.sel === id) for (const [at, html] of [['#kpick', kidPill], ['#rvpick', revPill]]) if ($(at)) setHtml($(at), html(id));
  if (S.sel && trRoot(S.sel) === root && $('#trpill')) setHtml($('#trpill'), trPill(S.sel));   // 子任务跟主任务用同一份
  if (S.sel === id && rcInfos.has(id)) renderReception(c);   // 接待单独选了型号
  // 选型号的小卡片正开着：跟着变
  if (pk && ['task:', 'kid:', 'rev:', 'trn:'].some(k => pk.key === k + (k === 'trn:' ? root : id))) renderPick();
}
window.__TAURI__.event.listen('prefs-changed', ({payload: id}) => loadPrefs(id));
