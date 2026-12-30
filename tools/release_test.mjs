// 发版说明：手机只认一条条的 notes。写成一整块的要摊平，空的、格式不对的不让发。用法：node tools/release_test.mjs
import {generateKeyPairSync} from 'node:crypto';
import {copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert';
const dir = mkdtempSync(join(tmpdir(), 'ade-release-')), at = p => join(dir, p), {privateKey, publicKey} = generateKeyPairSync('ed25519');
try {
  for (const d of ['tools', 'site', 'app/ui', 'app/src-tauri/src']) mkdirSync(at(d), {recursive: true});
  copyFileSync(new URL('release.mjs', import.meta.url), at('tools/release.mjs'));
  writeFileSync(at('key.pem'), privateKey.export({type: 'pkcs8', format: 'pem'}));
  writeFileSync(at('app/src-tauri/src/selfup.rs'), `const PUBKEY: &str = "${publicKey.export({type: 'spki', format: 'der'}).subarray(-32).toString('base64')}";`);
  writeFileSync(at('app/ui/notes.json'), '[{"v":"1.0","notes":["旧的"]}]');
  writeFileSync(at('pkg'), 'x');
  // 上一版：说明是一整块的，更早一版是一条条的
  const was = JSON.stringify({payload: JSON.stringify({android: {version: '0.2', code: 2, notes: {notes: ['中间'], notes_en: ['mid']}, history: [{v: '0.1', code: 1, notes: ['最早']}]}})});
  const go = notes => {
    writeFileSync(at('site/latest.json'), was);
    writeFileSync(at('spec.json'), JSON.stringify({version: '1.1', date: 'd', notes: ['新'], mac: {file: at('pkg'), url: 'u'}, android: {file: at('pkg'), url: 'u', version: '0.3', code: 3, notes}}));
    const r = spawnSync('node', [at('tools/release.mjs'), at('spec.json'), at('key.pem')], {encoding: 'utf8'});
    return r.status ? r.stderr.match(/Error: (.*)/)?.[1] : JSON.parse(JSON.parse(readFileSync(at('site/latest.json'), 'utf8')).payload).android;
  };
  for (const notes of [['标题：说明'], {notes: ['标题：说明'], notes_en: ['T'], code: 'bad'}]) {
    const a = go(notes);
    assert.deepEqual([a.notes, a.code, a.history.map(h => [h.v, h.notes])], [['标题：说明'], 3, [['0.2', ['中间']], ['0.1', ['最早']]]]);
  }
  for (const notes of [[], [' '], [1], {}, {notes_en: ['x']}, null, undefined, '一句话']) assert.equal(go(notes), '安卓 的更新说明是空的或格式不对');
  console.log('全部通过');
} finally { rmSync(dir, {recursive: true}); }
