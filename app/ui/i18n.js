// 界面语言：中文 / English，默认跟随系统。代码里的中文就是原文，英文在 EN 字典里按原文查。
// 用法：_t('在等你说话')、_t('还有 {0} 个早做完的', n)。字典里没有的原样显示中文。
// 系统语言由 ADE 后端读 macOS 设置（网页里的 navigator.language 在 App 里总是英文，不准），存在 localStorage 里，下次启动直接用。
const LANG = (() => {
  const pick = localStorage.getItem('lang') || 'auto';
  if (pick === 'zh' || pick === 'en') return pick;
  return localStorage.getItem('lang-system') || 'zh';
})();
document.documentElement.lang = LANG === 'en' ? 'en' : 'zh-CN';
const EN = {};
function _t(zh, ...args) {
  let s = LANG === 'en' ? (EN[zh] ?? zh) : zh;
  args.forEach((a, i) => { s = s.split(`{${i}}`).join(a); });
  return s;
}
// 后端告诉系统语言；跟缓存的不一样（第一次启动、或者改了系统语言）且选的是「跟随系统」就刷新一次
window.__TAURI__?.core.invoke('system_lang').then(sys => {
  const prev = localStorage.getItem('lang-system');
  localStorage.setItem('lang-system', sys);
  window.__TAURI__.core.invoke('set_ui_lang', {lang: LANG}).catch(() => {});
  if ((localStorage.getItem('lang') || 'auto') === 'auto' && prev !== sys && sys !== LANG) location.reload();
}).catch(() => {});
