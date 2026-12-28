#!/bin/bash
# 发 Mac 新版：改版本号 → 提交 → 干净目录里出包 → 签版本说明 → GitHub Releases → 官网 → 从官网下回来核对。
# 安卓那份原样保留。用法：tools/release.sh <版本号> <签名私钥.pem> <说明.json>
# 说明.json：{"notes":["标题：说明","修复：…"],"notes_en":["Title: detail","Fixed: …"]}（写法见 tools/notes.mjs）
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
v=$1 pem=$2 notes=$3 repo=https://github.com/zhouxichao-auroramob/yolo-ade web=https://zhouxichao-auroramob.github.io/yolo-ade
[ -z "$(git status --porcelain)" ] || { echo "有没提交的改动，先提交"; exit 1; }
# 网络断了隔几秒再试；断在半路重新跑同一条命令就能接着发
again() { for i in 1 2 3 4 5; do "$@" && return; sleep 5; done; return 1; }
tmp=$(mktemp -d); trap 'git worktree remove --force "$tmp/src" 2>/dev/null || true' EXIT
mail=$(git log -1 --format=%ae); ci() { git diff --cached --quiet || git -c user.email="$mail" commit -q -m "$1" -m "Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>"; }
python3 -I - "$v" "$notes" <<'PY'
import json, re, sys, datetime
v = sys.argv[1]; d = datetime.date.today()
def sub(p, pat, to, n=1):
    s = open(p).read(); s, k = re.subn(pat, to, s, count=n, flags=re.M); assert k == n, (p, k); open(p, 'w').write(s)
sub('Cargo.toml', r'^version = "[^"]+"', f'version = "{v}"')
sub('Cargo.lock', r'(name = "(?:yolo-ade|yade-core)"\nversion = )"[^"]+"', rf'\1"{v}"', 2)
sub('app/src-tauri/tauri.conf.json', r'"version": "[^"]+"', f'"version": "{v}"')
sub('app/package.json', r'"version": "[^"]+"', f'"version": "{v}"')
sub('app/package-lock.json', r'"version": "[^"]+"', f'"version": "{v}"', 2)
sub('site/index.html', r'\d+\.\d+\.\d+，\d+ 月 \d+ 日更新', f'{v}，{d.month} 月 {d.day} 日更新')
# ADE「使用说明 → 更新内容」里的一条
n = json.load(open(sys.argv[2])); f = 'app/ui/notes.json'
old = [x for x in json.load(open(f)) if x['v'] != v]
open(f, 'w').write('[\n' + ',\n'.join(json.dumps(x, ensure_ascii=False) for x in [{'v': v, 'date': str(d), 'notes': n['notes'], 'notes_en': n['notes_en']}, *old]) + '\n]\n')
PY
git diff --stat | cat
git add Cargo.toml Cargo.lock app/src-tauri/tauri.conf.json app/package.json app/package-lock.json site/index.html app/ui/notes.json; ci "$v"
git worktree add -q --detach "$tmp/src" HEAD; ln -s "$PWD/app/node_modules" "$tmp/src/app/node_modules"
export CARGO_TARGET_DIR="$PWD/target/public"
(cd "$tmp/src/app" && RUSTFLAGS="--remap-path-prefix=$HOME=/home/user" npx tauri build --bundles app,dmg --config '{"bundle":{"macOS":{"signingIdentity":"-"}}}' > "$tmp/build.log" 2>&1) || { tail -20 "$tmp/build.log"; exit 1; }
app="$CARGO_TARGET_DIR/release/bundle/macos/YOLO ADE.app"
if strings -a "$app/Contents/MacOS/yolo-ade" | grep -iE "$(id -un)|/Users/[a-z]+/code"; then echo "包里有本机信息，没有发"; exit 1; fi
mkdir "$tmp/out"; cp "$CARGO_TARGET_DIR/release/bundle/dmg/YOLO ADE_${v}_aarch64.dmg" "$tmp/out/YOLO-ADE-arm64.dmg"
curl -fsSL --retry 6 --retry-all-errors --retry-delay 3 -m 180 -o "$tmp/out/YOLO-ADE-android.apk" "$web/dl/YOLO-ADE-android.apk"
python3 -I - "$v" "$tmp" "$notes" "$repo" "$web" <<'PY'
import json, sys, datetime, hashlib
v, tmp, notes, repo, web = sys.argv[1:]
old = json.loads(json.load(open('site/latest.json'))['payload']); a = old['android']
apk = f'{tmp}/out/YOLO-ADE-android.apk'
assert hashlib.sha256(open(apk, 'rb').read()).hexdigest() == a['sha256'], '官网上的安卓包和版本说明对不上'
a.pop('sha256'); a.pop('size'); a['file'] = apk
n = json.load(open(notes))
json.dump({'version': v, 'date': str(datetime.date.today()), 'notes': n['notes'], 'notes_en': n['notes_en'],
  'mac': {'file': f'{tmp}/out/YOLO-ADE-arm64.dmg', 'url': f'{web}/dl/YOLO-ADE-arm64.dmg', 'mirror': f'{repo}/releases/download/v{v}/YOLO-ADE-arm64.dmg'}, 'android': a}, open(f'{tmp}/spec.json', 'w'), ensure_ascii=False)
PY
node tools/notes.mjs mac "$v" "$notes" > "$tmp/notes.md"
node tools/release.mjs "$tmp/spec.json" "$pem" >/dev/null
git add site/latest.json; ci "Version feed for $v"; again git push -q origin HEAD:main
gh release view "v$v" >/dev/null 2>&1 || again gh release create "v$v" "$tmp/out/YOLO-ADE-arm64.dmg" "$tmp/out/YOLO-ADE-android.apk" site/latest.json --target "$(git rev-parse HEAD)" --title "YOLO ADE $v" --notes-file "$tmp/notes.md"
again tools/publish-site.sh "$tmp/out"
for _ in $(seq 40); do
  curl -fsS -m 10 "$web/latest.json" 2>/dev/null | cmp -s - site/latest.json && curl -fsSL -m 120 "$web/dl/YOLO-ADE-arm64.dmg" | cmp -s - "$tmp/out/YOLO-ADE-arm64.dmg" && { echo "官网已经是 ${v}，下载回来核对一致"; exit 0; }
  sleep 6
done
echo "官网还没更新过来，过几分钟再看"; exit 1
