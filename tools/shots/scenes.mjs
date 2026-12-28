// 每个场景：窗口多大、打开哪个任务、做什么动作、截哪一块
const open = id => `S.project = DEMO.tasks.find(t => t.id === '${id}').project; Object.values(DEMO.live).forEach(v => DEMO_EMIT('task-live', v)); S.tabs = ['${id}']; S.sel = '${id}'; lastOverview = ''; lastDetail = ''; await refreshOverview(); await refreshDetail();`;
export const scenes = {
  window: {size: [1240, 800], run: open('t-pay')},
  list: {size: [1240, 600], run: open('t-pay'), clip: '#items'},
  choose: {size: [1160, 800], run: open('t-pay'), clip: ['#feedbox', '.composer'], pad: 22},
  blocks: {size: [1160, 1250], run: open('t-slow'), settle: 1200, clip: '#msgs', pad: 22},
  terminal: {size: [1240, 760], run: open('t-img') + `await toggleDrawer(true);`, settle: 1200, after: `document.querySelector('#dcli:not([hidden])')?.click(); await new Promise(r => setTimeout(r, 900)); document.activeElement?.blur();`},
  voice: {size: [1160, 860], run: open('t-img'), clip: ['#feedbox', '.composer'], pad: 22, after: `document.head.insertAdjacentHTML('beforeend', '<style>#voicecap{display:none!important}</style>'); document.querySelector('[data-mic]').click(); await new Promise(r => setTimeout(r, 200)); DEMO_EMIT('asr', {partial: '列表页也一起改，然后跑一遍 npm test'}); for (let i = 0; i < 24; i++) { DEMO_EMIT('asr', {level: .25 + .7 * Math.abs(Math.sin(i * 1.7))}); await new Promise(r => setTimeout(r, 25)); }`},
  usage: {size: [1240, 700], run: open('t-img'), clip: '#pop', after: `document.querySelector('[data-set="usage"],[data-pop="usage"]')?.click(); await new Promise(r => setTimeout(r, 400));`},
};
