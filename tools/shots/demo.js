// 官网配图用的演示数据：代替 Rust 后台回答界面的 invoke。全是编的项目，不读本机任何任务。
(() => {
  const now = Date.now(), min = 60e3, hour = 60 * min;
  const project = (id, name) => ({id, host: null, dirs: ['~/' + name], name, path: '/Users/me/' + name, path_display: '~/' + name, status: 'run', live: 1, conversations: 3, feishu: 0, added_at: 0});
  const task = (id, project, cli, title, status, ago, more = {}) => ({id, project, cwd: '/Users/me/' + project, title, name: null, status, live: status !== 'ended', last_at: now - ago, created_at: now - ago - hour,
    lead: false, attention: null, note: null, jobs: [], subs: [], tags: [], feishu: null, background_runs: 0, terminal: true, cli, host: null, parent: null, role: null, model: null, effort: null, archived: false, report: null, ...more});
  const M = {claude: {model: 'claude-opus-5-5', effort: 'high'}, codex: {model: 'gpt-5.5', effort: 'high'}, gemini: {model: 'gemini-3.5-pro', effort: 'high'}};
  const D = window.DEMO = {
    projects: [project('web-shop', 'web-shop'), project('api-server', 'api-server'), project('handbook', 'handbook')],
    tasks: [
      task('t-pay', 'web-shop', 'claude', '结算页拆成两步', 'idle', 20e3, M.claude),
      task('t-img', 'web-shop', 'codex', '首页图片懒加载', 'busy', 5e3, {...M.codex, subs: [{id: 's1', name: '查首页用到的图片组件', kind: 'explorer', running: true, started: now - 80e3, last: now}]}),
      task('t-i18n', 'web-shop', 'gemini', '补齐英文文案', 'idle', 12 * min, {...M.gemini, attention: '在等你确认：运行 npm run build'}),
      task('t-dep', 'web-shop', 'claude', '升级到 Vite 7', 'ended', 26 * hour, M.claude),
      task('t-test', 'api-server', 'codex', '补订单接口的测试', 'busy', 8e3, M.codex),
      task('t-slow', 'api-server', 'claude', '查慢查询', 'idle', 40 * min, M.claude),
      task('t-doc', 'handbook', 'gemini', '整理新人上手文档', 'idle', 3 * hour, M.gemini),
    ],
    messages: {
      't-pay': [
        {role: 'user', text: '结算页太长了，拆成「填地址」和「付款」两步，手机上也要好用', at: now - 9 * min},
        {role: 'assistant', at: now - 20e3, text: '拆好了，两步各一个组件，旧的单页结算已经删掉。\n\n- `StepAddress.tsx`：地址、联系人、配送时间\n- `StepPay.tsx`：支付方式、优惠券、提交订单\n\n手机上第二步的付款按钮固定在底部。16 个测试都过了。\n\n用户填到一半离开，填过的地址：\n\nA. 存成草稿（推荐）：回来接着填，退出登录时清掉\nB. 不存：每次重新填\n\n### 要你做的\n\n选一种处理方式'},
      ],
      't-img': [
        {role: 'user', text: '首页首屏太慢，图片改成懒加载，首屏那几张不要动', at: now - 3 * min},
        {role: 'assistant', at: now - 90e3, text: '首屏有 4 张图直接加载，其余 23 张改成滚到附近再加载。先改 `ProductImage`，它一处改完，三个列表都生效。'},
      ],
      't-test': [
        {role: 'user', text: '订单接口缺测试，把下单、改地址、取消都补上', at: now - 6 * min},
        {role: 'assistant', at: now - 70e3, text: '补了 14 个用例，11 个通过。没过的 3 个都在「跨天取消」，看起来是时区的问题，正在确认。'},
      ],
    },
    live: {
      't-pay': {id: 't-pay', status: null, started: now - 9 * min, ended: now - 20e3, count: 18, steps: [{text: '改 src/checkout/StepPay.tsx', at: now - 95e3}, {text: '运行 npm test -- checkout', at: now - 52e3}]},
      't-img': {id: 't-img', status: '改 ProductImage.tsx', started: now - 3 * min, count: 9, steps: [{text: '读 src/home/ 下 6 个文件', at: now - 66e3}, {text: '改 src/components/ProductImage.tsx', at: now - 21e3}]},
      't-test': {id: 't-test', status: '在跑测试', started: now - 6 * min, count: 12, steps: [{text: '写 tests/orders_cancel.rs', at: now - 84e3}, {text: '运行 cargo test orders', at: now - 37e3}]},
    },
    context: {'t-pay': {used: 84000, window: 200000}, 't-img': {used: 61000, window: 272000}, 't-test': {used: 96000, window: 272000}},
    screens: {
      'shell:demo': '\x1b[32m~/web-shop\x1b[0m $ npm test -- checkout\r\n\r\n \x1b[32m✓\x1b[0m StepAddress.spec.ts \x1b[2m(9 tests)\x1b[0m\r\n \x1b[32m✓\x1b[0m StepPay.spec.ts \x1b[2m(7 tests)\x1b[0m\r\n\r\n \x1b[2mTests\x1b[0m  \x1b[32m16 passed\x1b[0m\r\n\r\n\x1b[32m~/web-shop\x1b[0m $ git diff --stat\r\n StepAddress.tsx | 84 \x1b[32m+++++++\x1b[0m\r\n StepPay.tsx     | 61 \x1b[32m+++++\x1b[0m\r\n OnePage.tsx     | 97 \x1b[31m--------\x1b[0m\r\n\x1b[32m~/web-shop\x1b[0m $ ',
      't-img': '\x1b[34m●\x1b[0m \x1b[1mWrite\x1b[0m(src/home/ImageRow.tsx)\r\n  \x1b[2m⎿  Wrote 38 lines\x1b[0m\r\n\r\n\x1b[34m●\x1b[0m \x1b[1mUpdate\x1b[0m(src/components/ProductImage.tsx)\r\n  \x1b[2m⎿  Updated with 12 additions\x1b[0m\r\n\r\n\x1b[34m●\x1b[0m \x1b[1mBash\x1b[0m(npm test -- home)\r\n  \x1b[2m⎿  Running…\x1b[0m\r\n\r\n\x1b[2m──────────────────────────────────\x1b[0m\r\n> ',
    },
    usage: [
      {cli: 'claude', plan: 'Max', at: now - 2 * min, note: null, windows: [{label: '5 小时', used: 38, resets_at: now + 2.4 * hour}, {label: '每周', used: 61, resets_at: now + 70 * hour}]},
      {cli: 'codex', plan: 'Pro', at: now - 1 * min, note: null, windows: [{label: '5 小时', used: 72, resets_at: now + 1.1 * hour}, {label: '每周', used: 44, resets_at: now + 96 * hour}]},
      {cli: 'gemini', plan: null, at: now - 9 * min, note: null, windows: [{label: '5 小时', used: 12, resets_at: now + 4 * hour}]},
    ],
  };
  const specs = Object.fromEntries(Object.entries(M).map(([k, v]) => [k, {cli: k, ...v}]));
  const cli = (id, name) => ({id, name, path: '/usr/local/bin/' + id, installed: true});
  const answers = {
    overview: () => ({projects: D.projects, conversations: D.tasks.map(t => ({...t})), generated_at: Date.now()}),
    conversation: ({id}) => ({conversation: {...D.tasks.find(t => t.id === id)}, messages: D.messages[id] ?? [], activity: {doing: null, said: null, recent: []}, model: D.tasks.find(t => t.id === id)?.model ?? null, background: [], context: D.context[id] ?? null, more: false}),
    local_catalog: () => ({clis: [cli('claude', 'Claude Code'), cli('codex', 'Codex'), cli('gemini', 'Antigravity')], skills: ['release', 'code-review', 'api-design', 'figma-to-code'].map(name => ({name, description: '', source: 'claude', dir: ''})), roles: []}),
    local_models: () => [['claude', 'Claude Code'], ['codex', 'Codex'], ['gemini', 'Antigravity']].map(([id, name]) => ({id, name, cli: id, host: null, kind: 'cli', works: true, variants: [], launch: id, version: ''})), hosts: () => [], trash_list: () => [], moved_tasks: () => ({}), team_threads: () => [], slash_commands: () => [], cli_updates: () => [], top_prompts: () => [],
    pins: () => ({tasks: {}, projects: {}}), get_rail: () => [], get_theme: () => new URLSearchParams(location.search).get('theme') || 'light', get_coordinator: () => specs.claude, usage: () => D.usage,
    earlier_parts: () => [], system_lang: () => 'zh', git_info: () => ({repo: true, remote: true, handoff: false}), home_dir: () => '/Users/me', workspace_root: () => '~/.yolo/ade', get_compact_at: () => null,
    pty_snapshot: ({id}) => D.screens[id] ? [D.screens[id], 1] : ['', 1], open_shell: () => 'shell:demo', get_review_off: () => false, bridge_info: () => null, asr_start: () => null,
    codex_resets: () => ({credits: []}), ade_stats: () => null, sync_status: () => null, asr_read: () => new Promise(() => {}),
  };
  const handlers = window.DEMO_ON = {};
  window.DEMO_EMIT = (name, payload) => (handlers[name] ?? []).forEach(f => f({payload}));
  window.DEMO_MISS = new Set();
  window.__TAURI__ = {
    core: {invoke: async (name, args = {}) => { if (name in answers) return answers[name](args); DEMO_MISS.add(name); return null; }, convertFileSrc: p => p},
    event: {listen: async (name, f) => { (handlers[name] ??= []).push(f); return () => {}; }, emit: async () => {}},
    webview: {getCurrentWebview: () => ({onDragDropEvent: async () => {}})}, window: {getCurrentWindow: () => ({listen: async () => {}, onFocusChanged: async () => {}, startDragging() {}, setBadgeCount: async () => {}})},
  };
  try { localStorage.clear(); } catch {}
})();
