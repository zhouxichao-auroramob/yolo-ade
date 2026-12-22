// ---------- 定时任务：系统 crontab / launchd、Claude 会话里的，按任务列出来，能停、能删 ----------
const WD = () => LANG === 'en' ? ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'] : ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
const p2 = n => String(n).padStart(2, '0');
const CRON_AT = {'@hourly': '0 * * * *', '@daily': '0 0 * * *', '@midnight': '0 0 * * *', '@weekly': '0 0 * * 0', '@monthly': '0 0 1 * *', '@yearly': '0 0 1 1 *', '@annually': '0 0 1 1 *'};
const CRON_NAMES = {jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6, jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12, sun: 0, mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6};

// 一段 cron（「*」「*/5」「1-5」「1,3」）展开成一组数；写得不对返回 null
function cronField(f, lo, hi) {
  const out = new Set(), num = x => CRON_NAMES[x.toLowerCase()] ?? (/^\d+$/.test(x) ? +x : NaN);
  for (const part of f.split(',')) {
    const [r, st] = part.split('/'), step = st === undefined ? 1 : +st;
    let [a, b] = r === '*' ? [lo, hi] : r.split('-').map(num);
    if (b === undefined) b = st === undefined ? a : hi;
    if (!(a >= lo && b <= hi && step >= 1)) return null;
    for (let i = a; i <= b; i += step) out.add(i);
  }
  return out;
}
function cronParse(s) {
  const f = (CRON_AT[s] ?? s ?? '').trim().split(/\s+/); if (f.length !== 5) return null;
  const [m, h, d, mo, w] = [cronField(f[0], 0, 59), cronField(f[1], 0, 23), cronField(f[2], 1, 31), cronField(f[3], 1, 12), cronField(f[4], 0, 7)];
  if (!m || !h || !d || !mo || !w) return null;
  if (w.has(7)) w.add(0);
  return {f, m, h, d, mo, w};
}
// 日和周都写了时，cron 是满足一个就跑
const dayHit = (c, t) => c.mo.has(t.getMonth() + 1) && (c.f[2][0] !== '*' && c.f[4][0] !== '*' ? c.d.has(t.getDate()) || c.w.has(t.getDay()) : c.d.has(t.getDate()) && c.w.has(t.getDay()));
function cronNext(s, now = Date.now()) {
  const c = cronParse(s); if (!c) return null;
  const start = new Date(now), hs = [...c.h].sort((a, b) => a - b), ms = [...c.m].sort((a, b) => a - b);
  for (let i = 0; i < 366 * 5; i++) {
    const day = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i);
    if (!dayHit(c, day)) continue;
    for (const h of hs) for (const m of ms) {
      const t = new Date(day.getFullYear(), day.getMonth(), day.getDate(), h, m);
      if (+t > now && t.getHours() === h) return +t;
    }
  }
  return null;
}
function cronText(s) {
  if (s === '@reboot') return _t('开机时');
  const c = cronParse(s); if (!c) return s;
  const [m, h, d, mo, w] = c.f, en = LANG === 'en', one = x => /^\d+$/.test(x), every = x => /^\*\/(\d+)$/.exec(x)?.[1];
  const anyDay = d === '*' && mo === '*' && w === '*';
  if (anyDay && h === '*') {
    if (m === '*') return _t('每分钟');
    if (every(m)) return _t('每 {0} 分钟', every(m));
    if (one(m)) return _t('每小时的第 {0} 分', +m);
  }
  if (anyDay && every(h) && one(m)) return _t('每 {0} 小时', every(h));
  if (!one(m) || !h.split(',').every(one)) return s;
  const at = h.split(',').map(x => `${p2(x)}:${p2(m)}`).join(en ? ', ' : '、');
  if (anyDay) return _t('每天 {0}', at);
  if (d === '*' && mo === '*') return w === '1-5' ? _t('工作日 {0}', at) : _t('每{0} {1}', [...c.w].filter(x => x < 7).sort((a, b) => (a || 7) - (b || 7)).map(x => WD()[x]).join(en ? ', ' : '、'), at);
  if (w === '*' && one(d) && mo === '*') return _t('每月 {0} 号 {1}', +d, at);
  if (w === '*' && one(d) && one(mo)) return _t('每年 {0} 月 {1} 日 {2}', +mo, +d, at);
  return s;
}
// launchd 的日历项写成 cron 的样子，一起算
const calCron = o => [o.Minute, o.Hour, o.Day, o.Month, o.Weekday].map(x => x ?? '*').join(' ');
function schedText(s) {
  if (s.once_at) return _t('只跑一次');
  if (s.every) return s.every % 3600 === 0 ? (s.every === 3600 ? _t('每小时') : _t('每 {0} 小时', s.every / 3600)) : s.every % 60 === 0 ? (s.every === 60 ? _t('每分钟') : _t('每 {0} 分钟', s.every / 60)) : _t('每 {0} 秒', s.every);
  if (s.calendar?.length) return [...new Set(s.calendar.map(o => cronText(calCron(o))))].join(LANG === 'en' ? ', ' : '、');
  return cronText(s.cron);
}
function schedNext(s, now = Date.now()) {
  if (!s.on) return null;
  if (s.once_at) return s.once_at;
  if (s.calendar?.length) { const l = s.calendar.map(o => cronNext(calCron(o), now)).filter(Boolean); return l.length ? Math.min(...l) : null; }
  return s.cron ? cronNext(s.cron, now) : null;   // 「每隔多久」的系统不说上次几点跑的，不猜
}
function nextText(ms, now = Date.now()) {
  const t = new Date(ms), hm = `${p2(t.getHours())}:${p2(t.getMinutes())}`, d0 = new Date(now); d0.setHours(0, 0, 0, 0);
  const days = Math.floor((new Date(t).setHours(0, 0, 0, 0) - d0) / 86400_000 + .5);
  return days === 0 ? _t('今天 {0}', hm) : days === 1 ? _t('明天 {0}', hm) : days < 7 ? `${WD()[t.getDay()]} ${hm}` : `${t.getMonth() + 1}/${t.getDate()} ${hm}`;
}
if (typeof module !== 'undefined') module.exports = {cronText, cronNext, schedText, schedNext, nextText};
