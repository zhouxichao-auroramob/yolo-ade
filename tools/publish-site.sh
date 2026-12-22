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
if [ $# -gt 0 ]; then
  for f in "$1"/*.dmg "$1"/*.apk; do git update-index --add --cacheinfo "100644,$(git hash-object -w "$f"),dl/$(basename "$f")"; done
elif git rev-parse -q --verify "$old:dl" >/dev/null; then
  git read-tree --prefix=dl/ "$old:dl"
fi
tree=$(git write-tree)
[ "$tree" = "$(git rev-parse "$old^{tree}")" ] && { echo "官网没有变化"; exit 0; }
c=$(git -c user.email="$(git log -1 --format=%ae)" commit-tree "$tree" -p "$old" -m "Site from $(git rev-parse --short HEAD)")
git push -q origin "$c:refs/heads/gh-pages" && echo "官网已更新"
