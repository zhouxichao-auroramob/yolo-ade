#!/bin/bash
# 把 site/ 发到官网（gh-pages 分支）。给了安装包目录就一起放到官网的 dl/ 下，不给就保留官网上现有的安装包。
# 安装包放官网是因为国内直连 GitHub Releases 经常下不动。用法：tools/publish-site.sh [安装包目录]
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
git fetch -q origin gh-pages
old=$(git rev-parse FETCH_HEAD)
export GIT_INDEX_FILE=$(mktemp -u)
trap 'rm -f "$GIT_INDEX_FILE"' EXIT
git read-tree HEAD:site
# 首页里跑的就是 ADE 自己的界面（site/demo.html 用）：取安装包那一版，免得演示里有的、下载下来没有
v=$(git show HEAD:site/index.html | grep -oE '[0-9]+\.[0-9]+\.[0-9]+，[0-9]+ 月' | head -1 | sed 's/，.*//')
ui=$(git log -1 --format=%H --grep="^${v//./\\.}$")
[ -n "$ui" ] || { echo "找不到 $v 的发布提交，演示用的界面取不到"; exit 1; }
git read-tree --prefix=ui/ "$ui:app/ui"
for f in $(git show "$ui:app/ui/index.html" | grep -oE 'src="[^"]+\.js"' | sed 's/src="//;s/"//' | grep -v vendor/xterm.js | grep -v vendor/addon-fit.js); do
  git show HEAD:site/demo.html | grep -q "ui/$f" || { echo "site/demo.html 少了 ui/$f，首页的演示会跑不起来"; exit 1; }
done
if [ $# -gt 0 ]; then
  for f in "$1"/*.dmg "$1"/*.apk; do git update-index --add --cacheinfo "100644,$(git hash-object -w "$f"),dl/$(basename "$f")"; done
elif git rev-parse -q --verify "$old:dl" >/dev/null; then
  git read-tree --prefix=dl/ "$old:dl"
fi
tree=$(git write-tree)
[ "$tree" = "$(git rev-parse "$old^{tree}")" ] && { echo "官网没有变化"; exit 0; }
c=$(git -c user.email="$(git log -1 --format=%ae)" commit-tree "$tree" -p "$old" -m "Site from $(git rev-parse --short HEAD)")
git push -q origin "$c:refs/heads/gh-pages" && echo "官网已更新"
