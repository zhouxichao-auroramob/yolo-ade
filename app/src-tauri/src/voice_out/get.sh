#!/bin/bash
# 下载念话用的模型和运行环境，都放在 $1 里，不碰这台电脑上别的东西。进度一行一个 JSON 写到标准输出。断了再跑会接着下
set -eu
D=$1; cd "$D"
fail() { printf '{"error":"%s"}\n' "$1"; exit 1; }
[ "$(df -g . | awk 'NR==2{print $4}')" -ge 6 ] || fail "磁盘空间不够，要留出 6 GB"
echo '{"pct":0}'
if ! cmp -s req.txt env/req.done; then
  rm -rf env uv.tmp; mkdir uv.tmp
  P=packages/4f/b6/53273f03693939d28b735d44d37dadd578187efefab8f91e1b3fdfb5dbfe/uv-0.14.0-py3-none-macosx_11_0_arm64.whl
  for u in https://pypi.tuna.tsinghua.edu.cn https://files.pythonhosted.org; do
    curl -fsS --connect-timeout 10 -m 120 -o uv.tmp/uv.whl "$u/$P" && break || true
  done
  echo "facb765f1064d5831935155ff350e181a691aeb57671edac3df03e4fc19c43ee  uv.tmp/uv.whl" | shasum -a 256 -cs || fail "运行环境没下载下来，检查一下网络"
  unzip -qo uv.tmp/uv.whl -d uv.tmp
  U=$(echo "$D"/uv.tmp/uv-*.data/scripts/uv); chmod +x "$U"
  export UV_PYTHON_INSTALL_DIR="$D/py" UV_PYTHON_PREFERENCE=only-managed UV_NO_CONFIG=1 UV_NO_CACHE=1 UV_LINK_MODE=copy
  UV_PYTHON_INSTALL_MIRROR=https://registry.npmmirror.com/-/binary/python-build-standalone "$U" venv -q -p 3.12 env || "$U" venv -q -p 3.12 env || fail "运行环境没下载下来，检查一下网络"
  echo '{"pct":1}'
  for i in https://pypi.tuna.tsinghua.edu.cn/simple https://pypi.org/simple; do
    "$U" pip install -q -p env/bin/python --require-hashes --only-binary :all: -i "$i" -r req.txt && { cp req.txt env/req.done; break; } || true
  done
  [ -f env/req.done ] || fail "运行环境没装好，检查一下网络"
  rm -rf uv.tmp
fi
env/bin/python -I get.py model || exit 1
# 真念一句试试：确认能用，也让第一次打开不用等
env/bin/python -I speak.py model try 2>/dev/null || fail "下载好了，但在这台电脑上运行不起来，先用系统声音"
