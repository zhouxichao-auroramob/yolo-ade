// 语音输入的「什么时候读、什么时候发」（不碰页面，tools/voice_replay.mjs 拿录音直接测它）。
// 进来的：识别出的全文 text()、另一个识别器听到的 also()、在说 / 停了 voice()、每 0.1 秒 tick()；出去的：框里该显示的字、让模型读一次、转圈、发、做事。
// 两个模型各干各的：live 只改错字，一两秒一次，说着话就一直在改；read 停下来才问，整理全文、听指令、判断发不发，它的结果最终算数。
// 比对一律只看字、不看标点：识别器停顿后会补个问号、改个逗号，那不是你又说话了。
(function (root) {
  const isWord = c => /[\p{L}\p{N}]/u.test(c);
  const norm = s => [...s].filter(isWord).join('').toLowerCase();
  // 从第 n 个字后面切开（标点不算字）
  function cut(s, n) {
    if (n <= 0) return [0, s];
    let k = 0, i = 0;
    for (const c of s) { i += c.length; if (isWord(c) && ++k === n) return [i, s.slice(i)]; }
    return [s.length, ''];
  }
  const PUNCT = /^[\s，。？！、,.!?；;：:]+/;
  // 停下多久开始转圈、圈转多久。圈每次都转满：判断慢了、你按了停止，都不从圈里扣，不然只闪一下就发了，来不及拦。
  // 没说完的也会发，只是等得久；只有你说了先别发才一直不发
  const SEND = {countdown: {after: 1000, ring: 2500}, slow: {after: 1500, ring: 3000}, wait: {after: 4000, ring: 3000}};
  // 圈不等模型：停够这么久、话又不像没说完，先转起来，判断在圈里同时做。圈转完还没答，就等到它答（或者超时）才发
  // 得是真没声音了：连着说的时候识别器出字会慢一拍，光看出字，圈会一闪一闪
  const EARLY = {after: 800, ring: 2500};
  const OPEN = /(然后|还有|另外|而且|如果|因为|但是|不过|所以|或者|以及|比如|比如说|就是|就是说|的话|之后|那个|这个|[嗯呃和跟把给在与及])$/;
  // 模型最近这么慢（毫秒）时，说着话就先不整理：它一次只答一句，占着的话停下来的那次判断得排队
  const SLOW = 2500;
  // 边说边改。more：多了这么多字就改一次；still：字停下来这么久（毫秒）也改一次
  // whole：不超过这么多字就整段给它；更长的只给最后 tail 个字，前面改好的不再动
  const LIVE = {more: 4, still: 200, whole: 200, tail: 80};
  // 停下这么久还没答上来：不等了
  const GIVE_UP = 15000;
  // 停顿之后单独说的一句「发了」：不用问模型，马上发
  const GO = /^(发|发了|发吧|发送|发出去|发出去吧|直接发|就这样发|发送吧)$/;

  // 前后都一样、中间差不超过 3 个字，也没变长：是改字，不是又说了话
  function small(a, b) {
    if (b.length > a.length + 1 || b.length < a.length - 3) return false;
    let i = 0, j = 0; const n = Math.min(a.length, b.length);
    while (i < n && a[i] === b[i]) i++;
    while (j < n - i && a[a.length - 1 - j] === b[b.length - 1 - j]) j++;
    return Math.max(a.length, b.length) - i - j <= 3;
  }

  // 整理到原文第几个字的一份；tail 用来在识别器改过前面的字后对上位置
  const piece = (key, text) => ({n: key.length, tail: key.slice(-4), text});

  class VoiceCore {
    constructor(h, now = () => performance.now()) {
      this.h = h; this.now = now; const t = now();
      Object.assign(this, {raw: '', key: '', skip: 0, clean: null, seen: 0, lines: [], t0: t, on: false, real: false, onAt: t, offAt: t, textAt: t,
        live: [], fixing: false, fixKey: '', fixAt: 0, fixFails: 0, grown: [], alsoAll: '', alsoCut: 0,
        busy: false, took: 0, held: false, readKey: null, fails: 0, decision: null, ringAt: 0, done: false, over: false, status: ''});
    }
    // ---- 进 ----
    text(full) {
      if (this.over) return;
      const s = cut(full, this.skip)[1].replace(this.skip ? PUNCT : /^\s+/, ''), k = norm(s), t = this.now();
      if (!k && this.key) return;               // 收尾时偶尔来个空的：不能把字抹掉
      if (k !== this.key && this.key && small(this.key, k) && !k.startsWith(this.key)) {   // 后面多出一个字是你还在说，不是改字
        // 没多说字，只是识别器回头改了一两个字：判断照用、倒计时不停，后台再整理一次把字改对
        this.readKey = null; this.fails = 0;
      } else if (this.key && this.dropped(k)) {
        // 去掉了一截：那几个字不是你说的（旁边的人、杂音）。不算你又说了话
      } else if (k !== this.key) {
        // 停过再出的字另起一行，模型看得到停顿
        if (this.gap && this.key) { this.lines.push({at: this.key.length, t: this.onAt - this.t0, pause: this.gap}); }
        this.gap = 0; this.textAt = t; this.fails = 0;
        this.grown = [...this.grown, {n: k.length, t}].slice(-60);
        // 音量没听出来（声音小）但字在长：你还在说。识别器常常一个字一个字地吐，多一个字也算
        if (!this.on && k.length > this.key.length && t - this.offAt > 800) this.offAt = t - 300;
        if (this.on) this.real = true;
        this.decision = null; this.held = false; this.unring();
      }
      this.raw = s; this.key = k; this.h.show(this.shown());
    }
    // 后来的字是现在的去掉中间或末尾一截：照原来的状态接着，跟没出现过那截一样
    dropped(k) {
      if (k.length >= this.key.length) return false;
      let i = 0, j = 0;
      while (i < k.length && this.key[i] === k[i]) i++;
      while (j < k.length - i && this.key[this.key.length - 1 - j] === k[k.length - 1 - j]) j++;
      if (i + j < k.length || this.key.length - k.length < 2) return false;
      const gone = this.key.length - k.length;
      const ok = c => c && c.n <= i;
      if (!ok(this.clean)) this.clean = null;
      this.live = this.live.filter(ok);
      this.lines = this.lines.filter(l => l.at <= i || l.at >= i + gone).map(l => l.at <= i ? l : {...l, at: l.at - gone});
      this.seen = Math.min(this.seen, i); this.real = false; this.fixKey = ''; this.readKey = null; this.fails = 0;
      // 末尾那截没了：最后一次真出字是在它之前
      if (!j) this.textAt = this.grown.findLast(g => g.n <= i)?.t ?? this.textAt;
      return true;
    }
    // 另一个识别器听到的全文：不显示，只给模型对照
    also(full) { this.alsoAll = full; }
    get heardAlso() { return this.alsoAll.slice(this.alsoCut); }
    voice(on) {
      if (this.over || on === this.on) return;
      const t = this.now(); this.on = on;
      // 有声音不等于你在说：出了新字才算（敲键盘、关门、旁边有人都不算），不打断倒计时、不重新数停了多久
      if (on) { if (t - this.offAt >= 400) this.gap = t - this.offAt; this.onAt = t; this.real = false; }
      else if (this.real || !this.key) this.offAt = t - 300;                // 停了 0.3 秒才报的
    }
    // 刚有声音、还没等到字：可能是你又开口了，先别发，等 0.9 秒看出不出字
    maybe() { return this.on && !this.real && this.now() - this.onAt < 900; }
    finish(full) { if (this.done || this.over) return; if (full != null) this.text(full); this.done = true; this.doneAt = this.now(); if (!this.key) return this.end(); this.tick(); }
    end() { if (this.over) return; this.unring(); this.over = true; this.h.end?.(); }

    // ---- 停了多久。一直有杂音时音量说「在说」，但 2 秒没出新字，也当停了 ----
    silence() {
      if (this.done) return 1e9;
      const t = this.now();
      if (this.on && this.real) return t - this.textAt >= 1000 ? t - this.textAt : 0;
      return t - this.offAt;   // 停下后识别器回头改字，不重新数
    }
    tick() {
      if (this.over) return;
      const t = this.now(), quiet = this.silence();
      if (this.ringAt) { if (t >= this.ringEnd && !this.maybe() && this.decision) { this.ringAt = 0; this.send(); return; } if (t >= this.ringEnd && !this.decision) this.say('judging'); }
      if (!this.key) return;
      if (!this.done && !this.ringAt && quiet >= 350 && this.go()) return;
      if (this.canLive()) this.fix();
      if (!this.busy && this.key !== this.readKey && this.fails < 2) {
        if (this.done || (quiet >= 350 && t - this.textAt >= 200)) this.read(this.done ? 'release' : 'pause');
        else if (!this.liveOk() && this.key.length - (this.readKey ?? '').length >= 18 && this.took < SLOW) this.read('speaking');   // 没有边说边改的模型：一口气说着没停时，由它顺带改
      }
      let d = this.decision;
      // 模型没答上来：没改过错字的话不自动发，留在框里告诉你一声（说「发了」、按回车照样能发）。晚到的答案照用
      const late = this.done ? t - this.doneAt : Math.min(quiet, t - this.textAt);
      if (!d && ((!this.busy && this.fails >= 2) || late >= GIVE_UP)) {
        this.unring(); this.say('failed'); if (this.done) this.end(); return;
      }
      if (this.ringAt) return;
      if (!d && this.key.length >= 5 && !OPEN.test(this.key) && (this.done || (!this.on && quiet >= EARLY.after && t - this.textAt >= 500)) && this.h.canSend()) return this.ring(EARLY.ring);
      if (!d) {
        return this.say(this.busy && quiet >= 350 ? 'judging' : 'listening');
      }
      if (d.send === 'now') return this.send();
      if (d.send === 'hold' || (d.send === 'wait' && this.done)) { this.say('wait'); if (this.done) this.end(); return; }
      const {after, ring: ms} = SEND[d.send] ?? SEND.slow;
      if (quiet < after || this.maybe()) return this.say(d.send === 'wait' ? 'wait' : 'judging');
      if (!this.h.canSend()) { if (this.done) this.end(); return; }
      this.ring(ms);
    }
    ring(ms) { this.ringAt = this.now(); this.ringEnd = this.ringAt + ms; this.say('ring'); this.h.ring(true, ms); }
    say(s) { if (s !== this.status) { this.status = s; this.h.status?.(s); } }
    unring() { if (this.ringAt) { this.ringAt = 0; this.h.ring(false); this.say('listening'); } }
    // 你点了「先别发」：这次的判断作废，接着说会重新判断
    hold() { this.unring(); this.held = true; this.decision = {send: 'hold'}; }
    go() {
      const at = this.lines.at(-1)?.at; if (!at || at < this.seen || !GO.test(this.key.slice(at))) return false;
      const text = [this.clean, ...this.live].findLast(c => c?.n === at)?.text ?? this.raw.slice(0, cut(this.raw, at)[0]);
      this.setText(text.replace(/[，,、\s]+$/, '')); this.send(); return true;
    }
    send() { if (this.over) return; this.h.send(); this.end(); }

    // ---- 边说边改 ----
    liveOk() { return !!this.h.live && this.fixFails < 3; }
    canLive() {
      if (this.fixing || this.done || !this.liveOk() || this.key === this.fixKey || this.key.length < 2 || this.clean?.n >= this.key.length || this.now() < this.fixAt) return false;
      return Math.abs(this.key.length - this.fixKey.length) >= LIVE.more || this.now() - this.textAt >= LIVE.still;
    }
    async fix() {
      const key = this.key, skip = this.skip;
      // 整段一起改：后面的话常能说明前面那个词听错了
      const base = key.length > LIVE.whole ? [this.clean, ...this.live].filter(c => c && c.n <= key.length - LIVE.tail).sort((a, b) => a.n - b.n).at(-1) : null;
      const n = base ? this.covered(base) : 0, done = base?.text ?? '';
      const text = cut(this.raw, n)[1].replace(n ? PUNCT : /^\s+/, ''), shown = this.shown();
      this.fixing = true; this.fixKey = key;
      let res = null;
      try { res = await this.h.live({done, text, shown: shown.startsWith(done) ? shown.slice(done.length) : '', also: this.heardAlso}); } catch { }
      this.fixing = false;
      if (this.over || skip !== this.skip) return;
      // 还没起好、正忙：过一会儿再来，不算没答上来
      if (res === 'wait') { this.fixKey = ''; this.fixAt = this.now() + 500; return; }
      this.fixFails = res?.text || res === 'clear' ? 0 : this.fixFails + 1;
      // 「都擦掉」：等它的时候又多出字，先不擦（可能是「都擦掉的那种按钮」），会再问一次
      if (res === 'clear') { if (this.key.length <= key.length && small(key, this.key)) { this.unring(); this.h.act({do: 'clear'}); } return; }
      // 等它的时候 read 已经整理到这儿、或者前面的字变了：不要
      if (res?.text && !(this.clean?.n >= key.length) && (this.key.startsWith(key) || small(key, this.key))) {
        this.live = [...this.live, piece(key, done + this.glue(done, this.raw, n) + res.text)].slice(-20);
        this.h.show(this.shown());
      }
    }

    // ---- 读 ----
    async read(trigger) {
      const key = this.key, raw = this.raw, seen = this.seen;
      const at = this.now(); this.busy = true; this.readKey = key;
      let res = null;
      try { res = await this.h.read({text: cut(raw, seen)[1], dictated: raw, timeline: this.timeline(), prev_clean: this.best()?.text ?? '', also: this.heardAlso, trigger}); } catch { }
      this.busy = false; this.took = this.took ? (this.took + this.now() - at) / 2 : this.now() - at;
      if (this.over) return;
      if (!res) { this.fails++; if (this.key === key) this.readKey = null; return this.tick(); }
      this.fails = 0;
      const fresh = small(key, this.key);
      const was = norm(this.shown());
      if (fresh || this.key.startsWith(key)) { this.clean = piece(key, res.clean); this.h.show(this.shown()); }
      // 说着话时问的，答回来你正好停在这儿：直接用，不再问一遍
      if (!fresh || (trigger === 'speaking' && !this.done && (this.key !== key || this.silence() < 350))) { if (fresh) this.readKey = null; return this.tick(); }
      if (this.held) return;                       // 等它答的时候你点了「先别发」
      // 指令、「发了」必须真是刚说的原话，防止把正文当指令
      const said = src => !!src && !!norm(src) && key.slice(seen).includes(norm(src));
      if (res.act) {
        this.unring();
        if (said(res.act.src)) { this.seen = key.length; this.h.act(res.act); }
        if (!this.over) this.decision = {send: 'hold'};
        return this.tick();
      }
      this.decision = {send: res.send === 'now' && !said(res.sendSrc) ? 'slow' : res.send};
      // 圈已经在转：像没说完、说了先别发，收掉；拿不准的多等一会；字刚被改过，留半秒多让你看清
      if (this.ringAt) {
        const s = this.decision.send, t = this.now();
        if (s === 'wait' || s === 'hold') this.unring();
        else { const end = Math.max(this.ringEnd + (s === 'slow' ? 1000 : 0), norm(this.shown()) !== was ? t + 700 : 0); if (end > this.ringEnd) { this.ringEnd = end; this.h.ring(true, end - t); } }
      }
      this.tick();
    }
    timeline() {
      const out = [], sec = ms => (ms / 1000).toFixed(1), marks = [{at: 0, t: 0, pause: 0}, ...this.lines.filter(l => l.at < this.key.length)];
      marks.forEach((l, i) => {
        const from = cut(this.raw, l.at)[0], to = marks[i + 1] ? cut(this.raw, marks[i + 1].at)[0] : this.raw.length;
        const text = this.raw.slice(from, to).replace(PUNCT, '').trim(); if (!text) return;
        if (l.pause) out.push(`[${sec(l.t - l.pause)}s] (停顿 ${sec(l.pause)} 秒)`);
        out.push(`[${sec(l.t)}s]${(marks[i + 1]?.at ?? this.key.length) > this.seen ? ' [NEW]' : ''} ${text}`);
      });
      const q = this.done ? this.now() - this.offAt : this.silence();
      if (q > 0) out.push(`[${sec(this.now() - this.t0)}s] (停顿中，已 ${sec(q)} 秒)`);
      return out.join('\n');
    }
    // ---- 框里显示的：整理好的 + 之后新说的。识别器回头改了前面一两个字也不退回原文，免得跳 ----
    shown() {
      const c = this.best(); if (!c) return this.raw;
      const n = this.covered(c), tail = cut(this.raw, n)[1];
      return norm(tail) ? c.text + this.glue(c.text, this.raw, n) + tail.replace(PUNCT, '') : c.text;
    }
    // 整理好的和边说边改的，用管到最后面的那份；一样远的用整理好的
    best() { const l = this.live.at(-1); return l && l.n > (this.clean?.n ?? 0) ? l : this.clean; }
    // 这份整理到原文的第几个字：识别器回头改过前面的字，就按结尾那几个字对
    covered({n, tail}) {
      if (this.key.slice(Math.max(0, n - 4), n) === tail) return n;
      const i = this.key.indexOf(tail, Math.max(0, n - 10));
      return i >= 0 && i <= n + 6 ? i + tail.length : n;
    }
    // 整理好的和后面新说的之间：前面没标点就用原文那里的
    glue(text, raw, n) { return !text || /[。？！，、；：,.!?;:]$/.test(text) ? '' : (cut(raw, n)[1].match(PUNCT)?.[0].trim() ?? ''); }
    setText(text) { this.live = []; this.clean = piece(this.key, text); this.h.show(this.shown()); }
    clear() { this.skip += this.key.length; this.alsoCut = this.alsoAll.length; Object.assign(this, {raw: '', key: '', clean: null, live: [], fixKey: '', seen: 0, lines: [], readKey: null, decision: null}); this.h.show(''); }
  }
  // ADE 不在最前面时要先叫名字：「小优小优」「你好小优」（识别器写成同音字也算）。返回名字后面的话；没叫是 null
  const NAME = '[小晓肖笑校][优悠幽尤由游油有右又友佑诱忧]';
  const CALL = new RegExp(`(?:${NAME}[，,。.！!\\s]*${NAME}|(?:嘿|嗨|喂|你好|哈喽|hey|hi)[，,\\s]*${NAME})`, 'gi');
  const called = raw => { const m = [...raw.matchAll(CALL)].at(-1); return m ? raw.slice(m.index + m[0].length).replace(PUNCT, '') : null; };
  root.VoiceCore = VoiceCore; Object.assign(root.VoiceCore, {norm, called});
})(typeof window === 'undefined' ? globalThis : window);
