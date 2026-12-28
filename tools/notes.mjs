// 把一条条更新说明排成 GitHub 发布页的正文。
// 用法：node tools/notes.mjs mac|android <版本号> <说明.json> （说明.json：["标题：一句说明", "修复：…"] 或 {"notes":[…]}）
// 写法：用大陆软件更新说明的常见说法，不写口语。标题 4–14 个字，冒号后面说在哪用、有什么变化；修复的问题以「修复：」开头，只写原来的问题、句尾不加句号。ADE 和手机里的更新弹窗也按这个拆
import fs from 'node:fs';
const [kind, v, file] = process.argv.slice(2);
const raw = JSON.parse(fs.readFileSync(file, 'utf8')), notes = Array.isArray(raw) ? raw : raw.notes;
const base = 'https://github.com/zhouxichao-auroramob/yolo-ade/releases/download', web = 'https://zhouxichao-auroramob.github.io/yolo-ade/';
const fixes = notes.filter(n => n.startsWith('修复：')).map(n => n.slice(3)), news = notes.filter(n => !n.startsWith('修复：'));
const item = n => { const i = n.indexOf('：'); return i < 0 ? `- **${n}**` : `- **${n.slice(0, i)}**<br>${n.slice(i + 1)}`; };
const out = [];
if (news.length) out.push('### 新变化', '', ...news.map(item), '');
if (fixes.length) out.push('### 问题修复', '', ...fixes.map(n => `- ${n}`), '');
out.push('### 下载', '', kind === 'mac'
  ? `**[Mac 版 ${v}](${base}/v${v}/YOLO-ADE-arm64.dmg)**（Apple 芯片）。已经装过的，在 ADE 左下角点「更新」就行。`
  : `**[安卓版 ${v}](${base}/android-v${v}/YOLO-ADE-android.apk)**。已经装过的，打开 App 点「更新」就行。`, '');
if (kind === 'mac') out.push('<details><summary>第一次安装打不开？</summary>', '', '在终端运行一次：', '', '```bash', 'xattr -dr com.apple.quarantine "/Applications/YOLO ADE.app"', '```', '', '</details>', '');
out.push(`[官网和使用说明](${web})`);
console.log(out.join('\n'));
