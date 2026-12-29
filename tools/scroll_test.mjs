// 往上翻着看时，新内容、发送状态变化都不能把页面拉回底；停在最底时要一直跟着。用法：node tools/scroll_test.mjs
import {openPage, sleep} from './page.mjs';

const {cdp, run, ok, done} = await openPage();
const wheel = async (dy, k = 1) => { for (let i = 0; i < k; i++) { await cdp('Input.dispatchMouseEvent', {type: 'mouseWheel', x: 620, y: 300, deltaX: 0, deltaY: dy}); await sleep(16); } };
const st = () => run(`const b=$('#body');return {gap:Math.round(gapOf(b)),top:Math.round(b.scrollTop),stick}`);
const grow = n => run(`const m=$('#msgs');for(let i=0;i<${n};i++){m.insertAdjacentHTML('beforeend','<p class="msg">新内容 '+i+'<br>第二行</p>');await new Promise(r=>setTimeout(r,40));}`);
await run(`const t=DEMO.tasks.find(t=>!t.parent);S.sel=t.id;$('#body').innerHTML='<div class="page"><div class="msgs" id="msgs"></div><div id="pendbox"></div></div>';clearInterval(0);renderBody=()=>{};refreshDetail=async()=>{};`);
await grow(40); await sleep(900);
let a = await st(); ok('一直在底：跟着新内容', a.gap <= 1, a);
await wheel(-6, 5); await grow(6); await sleep(1200); a = await st(); ok('慢慢往上翻 30 像素，新内容来了不拉回', a.gap > 100 && !a.stick, a);
await run(`stick=true;toBottom($('#body'))`); await sleep(900);
await wheel(-100, 4); await sleep(1000); let t0 = (await st()).top; await grow(20); await run(`showPending(S.sel);showPending(S.sel)`); await sleep(1000); a = await st();
ok('翻上去读，出内容 + 发送状态变化，位置不动', a.top === t0 && !a.stick, [t0, a]);
await wheel(3000, 3); await sleep(900); a = await st(); await grow(5); await sleep(300); let c = await st(); ok('自己滑回最底，接着跟', a.stick && c.gap <= 1, [a, c]);
await cdp('Input.dispatchMouseEvent', {type: 'mouseMoved', x: await run(`return $('#body').getBoundingClientRect().right-6`), y: 300}); await run(`$('#body').scrollTop-=300`); await sleep(100); await grow(5); await sleep(900); a = await st(); ok('拖滚动条往上（没有按下通知），不拉回', a.gap > 300 && !a.stick, a);
await run(`showPending(S.sel,true)`); await sleep(300); a = await st(); ok('自己发一句，跳到最底', a.gap <= 1 && a.stick, a);
await run(`const m=$('#msgs'),k=[...m.children].slice(-10);k.forEach(x=>x.remove());await new Promise(r=>setTimeout(r,30));k.forEach(x=>m.append(x));`); await sleep(300); a = await st(); ok('在最底时重画（一缩一涨），仍在底', a.gap <= 1 && a.stick, a);
// 以下都没有人在滚：不管页面自己怎么变，停在最底的就要一直在最底
await cdp('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 620, y: 300});
const home = async () => { await run(`upAt=0;stick=true;toBottom($('#body'))`); await sleep(1000); };
await home(); await run(`const f=$('#resume')||$('#body').nextElementSibling;for(let i=0;i<4;i++){f.style.display='none';void $('#body').scrollTop;f.style.display='';void $('#body').scrollTop;await new Promise(r=>setTimeout(r,250));}`); await grow(4); await sleep(400); a = await st(); ok('下面的进展栏刷新（一缩一涨）后，新内容照样跟', a.gap <= 1 && a.stick, a);
await home(); await run(`const m=$('#msgs'),k=[...m.children].slice(-10);k.forEach(x=>x.remove());void $('#body').scrollTop;k.forEach(x=>m.append(x));void $('#body').scrollTop;await 0;const t=performance.now();while(performance.now()-t<300);`); await sleep(300); await grow(4); await sleep(400); a = await st(); ok('重画时电脑正忙（卡 0.3 秒），新内容照样跟', a.gap <= 1 && a.stick, a);
await home(); await run(`$('#msgs').insertAdjacentHTML('beforeend','<p class="msg"><img id="late"></p>');await new Promise(r=>setTimeout(r,300));$('#late').src='data:image/svg+xml,'+encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="400" height="500"/>')`); await sleep(500); a = await st(); ok('图片后加载出来把页面撑高，仍在底', a.gap <= 1 && a.stick, a);
await home(); await run(`$('#late').dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));$('#late').dispatchEvent(new PointerEvent('pointercancel',{bubbles:true}))`); await sleep(900); await run(`$('#body').scrollTop-=60`); await sleep(100); await grow(4); await sleep(400); a = await st(); ok('拖过图片（没有松手通知）后，照样跟', a.gap <= 1 && a.stick, a);
await home(); await wheel(-1, 3); await grow(6); await sleep(1200); a = await st(); ok('手指蹭了一下（3 像素），新内容照样跟', a.gap <= 1 && a.stick, a);
await home(); const from = (await st()).top; for (let i = 0; i < 4; i++) { await wheel(-5); await sleep(320); } await grow(4); await sleep(1000); a = await st(); ok('翻得很慢（每次 5 像素、隔 0.3 秒），不拉回', !a.stick && from - a.top >= 18, [from, a]);
// 逐帧看：画到屏幕上的每一帧，最后一条都要在原来的位置，不能先跳开再拉回来。
// 位置取自 IntersectionObserver：它在布局和跟随都做完、画之前那一刻算，不会读到还没画的中间状态
await home(); a = await run(`const b=$('#body'),m=$('#msgs'),f=b.nextElementSibling,off=[];let on=true;
const tick=()=>{const io=new IntersectionObserver(l=>{const e=l[0];if(e.target.isConnected&&e.rootBounds)off.push(Math.round(e.boundingClientRect.bottom-e.rootBounds.bottom));io.disconnect()},{root:b});io.observe($('#endmark'));on&&requestAnimationFrame(tick)};
$('#pendbox').insertAdjacentHTML('afterend','<i id="endmark" style="display:block;height:1px;flex:none"></i>');const w=ms=>new Promise(r=>setTimeout(r,ms));await w(100);requestAnimationFrame(tick);await w(60);const base=off.at(-1);
for(let i=0;i<30;i++){m.insertAdjacentHTML('beforeend','<p class="msg">流式内容 '+i+'<br>第二行</p>');if(i%5===0)f.style.paddingTop=(i%10?60:0)+'px';if(i%7===0){const k=[...m.children].slice(-6);k.forEach(x=>x.remove());void b.scrollTop;k.forEach(x=>m.append(x));}await w(35);}
m.insertAdjacentHTML('beforeend','<img id="late2">');$('#late2').src='data:image/svg+xml,'+encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="300" height="400"/>');await w(400);f.style.paddingTop='';await w(100);on=false;const d=off.map(x=>x-base);return {worst:Math.max(...d.map(Math.abs)),n:d.length,bad:d.map((x,i)=>[i,x]).filter(x=>Math.abs(x[1])>1).slice(0,8),gap:Math.round(gapOf(b)),stick}`); ok('边输出边重画、进展栏变高变矮、图片加载：每一帧都在底，不跳', a.worst <= 1 && a.n > 40 && a.gap <= 1, a);
await done();
