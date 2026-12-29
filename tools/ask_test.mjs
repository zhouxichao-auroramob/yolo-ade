// 「要你做的」卡片一直留到你回话：后来冒出来的进展顶不掉它，它收回了才消失。用法：node tools/ask_test.mjs
import {openPage} from './page.mjs';

const {run, ok, done} = await openPage();
const ASK = '好了。\n\n**要你做的**\n1. 选颜色，推荐蓝。回「1A：蓝」或「1B：棕」\n2. 插上手机。回「2A：插好了」或「2B：晚点」';
const NEWS = '后台任务结束了，没有新情况。';
// 依次说这些话，看最后画出来的卡片，以及对话里还看不看得到最后那句
const show = said => run(`const c=DEMO.tasks.find(t=>!t.parent),msgs=${JSON.stringify(said)}.map(([role,text,ade],i)=>({role,text,at:1000+i,...(ade?{ade:[{key:'k',parts:[{t:'buttons',items:[]}],send:[]}]}:{})}));
  refreshDetail=async()=>{};S.sel=c.id;todoHidden.clear();$('#body').innerHTML='<div class="page"><div class="msgs" id="msgs"></div></div>';if(!$('#todocard'))document.body.insertAdjacentHTML('beforeend','<div id="todocard"></div>');
  const d={conversation:c,messages:msgs};renderMsgs({...d,messages:msgs.map(m=>({...m,ade:undefined}))},c,true);setTodo(d,c);await new Promise(r=>setTimeout(r,50));
  const box=$('#todocard'),b=[...document.querySelectorAll('#msgs .msg.assistant .bubble > *')].filter(e=>e.offsetHeight).map(e=>e.textContent).join(' ');
  return {card:!box.hidden&&box.innerText.includes('颜色'),buttons:box.hidden?0:box.querySelectorAll('[data-tpick]').length,news:b.includes('没有新情况'),ask:b.includes('选颜色')}`);
let r = await show([['user', '做深色'], ['assistant', ASK]]);
ok('刚问完：有卡片，原文收起来不重复', r.card && r.buttons >= 4 && !r.ask, r);
r = await show([['user', '做深色'], ['assistant', ASK], ['assistant', NEWS]]);
ok('后来又说了进展：卡片还在，那句进展也看得到', r.card && r.buttons >= 4 && r.news, r);
r = await show([['user', '做深色'], ['assistant', ASK], ['user', '[ADE · 通知] 交回了'], ['assistant', NEWS]]);
ok('中间隔着 ADE 的通知：卡片还在', r.card && r.news, r);
r = await show([['user', '做深色'], ['assistant', ASK], ['user', '1A：蓝'], ['assistant', NEWS]]);
ok('你回过了：卡片收掉', !r.card, r);
r = await show([['user', '做深色'], ['assistant', ASK], ['assistant', '**要你做的**\n目前无需操作。']]);
ok('它说不用了：卡片收掉', !r.card, r);
r = await show([['user', '做深色'], ['assistant', ASK], ['assistant', '改在下面选', 1]]);
ok('换成了能点的组件：不同时出两个', !r.card, r);
r = await run(`S.detail={messages:[${JSON.stringify(ASK)},'**要你做的**\\n1. 上面那 2 个问题也请定。\\n2. 插上手机。回「2A：插好了」',${JSON.stringify(NEWS)}].map((text,i)=>({role:'assistant',text,at:i+1}))};return earlierQs('上面那 2 个问题也请定。')?.items[0].text`);
ok('「上面那 2 个问题」找到的是更早那条', r?.includes('选颜色'), r);
await done();
