// 发新版时用：写官网上的版本说明 site/latest.json，并签名。ADE 和手机 App 靠它知道有新版。
// 用法：node tools/release.mjs <说明.json> <签名私钥.pem>
// 说明.json：{version, date, notes:[], notes_en:[], mac:{file,url,mirror}, android:{file,url,mirror,version,code,notes:[],notes_en:[]}}
import {createHash, createPrivateKey, createPublicKey, sign, verify} from 'node:crypto';
import {readFileSync, writeFileSync} from 'node:fs';
const [spec, pem] = process.argv.slice(2), v = JSON.parse(readFileSync(spec, 'utf8'));
for (const k of ['mac', 'android']) {
  const {file, ...rest} = v[k], b = readFileSync(file);
  v[k] = {...rest, size: b.length, sha256: createHash('sha256').update(b).digest('hex')};
}
// 前面几版的说明也带上：隔了几版才更新的人，能看到中间每一版改了什么
const read = p => { try { return JSON.parse(readFileSync(new URL(p, import.meta.url), 'utf8')); } catch { return null; } };
v.history = (read('../app/ui/notes.json') ?? []).filter(x => x.v !== v.version).slice(0, 12);
const was = JSON.parse(read('../site/latest.json')?.payload ?? '{}').android;
v.android.history = was ? (was.version === v.android.version ? was.history ?? [] : [{v: was.version, code: was.code, notes: was.notes}, ...was.history ?? []]).slice(0, 12) : [];
// 安卓的说明写成 {notes, notes_en} 一整块的，摊平：App 只认 notes 是一条条字的，认不出就当没有说明
const flat = x => Array.isArray(x.notes) ? x : {...x, notes: x.notes?.notes, notes_en: x.notes?.notes_en};
v.android = {...flat(v.android), history: v.android.history.map(flat)};
for (const [who, x] of [['Mac', v], ['安卓', v.android], ...v.history.map(h => [`Mac ${h.v}`, h]), ...v.android.history.map(h => [`安卓 ${h.v}`, h])])
  if (!Array.isArray(x.notes) || !x.notes.length || x.notes.some(n => typeof n !== 'string' || !n.trim())) throw new Error(`${who} 的更新说明是空的或格式不对`);
const key = createPrivateKey(readFileSync(pem)), payload = JSON.stringify(v), sig = sign(null, Buffer.from(payload), key), pub = createPublicKey(key);
// 签名用的钥匙要跟 App 里写的是同一把，不然发出去谁都收不到
const want = readFileSync(new URL('../app/src-tauri/src/selfup.rs', import.meta.url), 'utf8').match(/PUBKEY: &str = "([^"]+)"/)[1];
if (pub.export({type: 'spki', format: 'der'}).subarray(-32).toString('base64') !== want || !verify(null, Buffer.from(payload), pub, sig)) throw new Error('私钥和 App 里的公钥对不上');
writeFileSync(new URL('../site/latest.json', import.meta.url), JSON.stringify({payload, sig: sig.toString('base64')}, null, 1) + '\n');
console.log(payload);
