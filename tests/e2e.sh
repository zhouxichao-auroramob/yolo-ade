#!/bin/sh
# 端到端：用假 CLI 跑通 写+审 / 争议裁决 / 只审 / 飞书命令 / daemon 重启恢复 / 合并交付。
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
Y="$ROOT/target/debug/yade"
export YADE_HOME=$(mktemp -d /tmp/yade-e2e.XXXXXX)
REPO=$(mktemp -d /tmp/yade-repo.XXXXXX)
FAKE="$ROOT/tests/fake"
trap '"$Y" daemon stop >/dev/null 2>&1 || true' EXIT
ok() { echo "✅ $*"; }
die() { echo "❌ $*"; exit 1; }

cd "$REPO"; git init -q -b main; echo "# demo" > README.md; git add -A; git -c user.name=t -c user.email=t@t commit -qm init
"$Y" project add "$REPO" --validate "test -f hello.txt" >/dev/null
"$Y" runner add-cli fake-a --bin sh --author-cmd "sh $FAKE/author.sh" --review-cmd "sh $FAKE/author.sh" >/dev/null
"$Y" runner add-cli fake-r --bin sh --author-cmd "sh $FAKE/reviewer.sh" --review-cmd "sh $FAKE/reviewer.sh" >/dev/null
DEV=$("$Y" member ls | grep ' dev ' | awk '{print $1}'); QA=$("$Y" member ls | grep ' qa ' | awk '{print $1}')
"$Y" member set "$DEV" --runner fake-a >/dev/null; "$Y" member set "$QA" --runner fake-r >/dev/null

echo "── 1. 写+审：第 1 轮被审出 major，第 2 轮修好 → PASS"
"$Y" run "写一个 hello.txt，两行 hello world" --wait > "$YADE_HOME"/out1.txt 2>&1 || true
grep -q "PASS 是" "$YADE_HOME"/out1.txt || { cat "$YADE_HOME"/out1.txt; die "1 没通过"; }
grep -q "F2 .*unverified" "$YADE_HOME"/out1.txt || { cat "$YADE_HOME"/out1.txt; die "引用不存在文件的问题应标待核实"; }
ok "写+审两轮后 PASS；不存在的文件引用被标为 unverified"
"$Y" accept 1 --merge >/dev/null; [ "$(cat hello.txt | wc -l | tr -d ' ')" = 2 ] || die "合并后 hello.txt 不对"
ok "接受并合并到 main"

echo "── 2. 争议：作者反驳、审者坚持 → 等主人裁决 → 采纳作者 → PASS"
git rm -q hello.txt; git -c user.name=t -c user.email=t@t commit -qm rm
FAKE_AUTHOR_MODE=rebut FAKE_REVIEW_MODE=insist "$Y" daemon stop >/dev/null; sleep 1
FAKE_AUTHOR_MODE=rebut FAKE_REVIEW_MODE=insist "$Y" daemon start >/dev/null
"$Y" run "再写一次 hello.txt" --wait > "$YADE_HOME"/out2.txt 2>&1 || true
grep -q "待你拍板" "$YADE_HOME"/out2.txt || { cat "$YADE_HOME"/out2.txt; die "2 应该进入待拍板"; }
D=$("$Y" inbox | sed -n 's/.*决策 \([0-9]*\)：.*/\1/p' | head -1)
"$Y" decide "$D" 采纳作者 | grep -q "通过" || die "裁决后应通过"
"$Y" show 2 | grep -q "待交付" && ok "争议裁决后待交付" || die "2 状态不对"
"$Y" decide "$D" 采纳审者 | grep -q "已失效" && ok "重复答复同一决策被判已失效" || die "重复裁决没拦住"
"$Y" discard 2 >/dev/null && ok "丢弃任务、清理 worktree"

echo "── 3. 只审：审当前未提交改动，不建 worktree、不改用户文件"
"$Y" daemon stop >/dev/null; sleep 1; "$Y" daemon start >/dev/null
echo "draft" > notes.md
"$Y" review > "$YADE_HOME"/out3.txt 2>&1 || true
grep -q "审查完成" "$YADE_HOME"/out3.txt || { cat "$YADE_HOME"/out3.txt; die "3 只审没完成"; }
[ "$(cat notes.md)" = draft ] && git status --porcelain | grep -q notes.md && ok "只审完成，用户工作区原样未动" || die "工作区被改了"

echo "── 4. 飞书：去重、新任务、状态、非主人消息"
R=$("$Y" feishu ingest --json '{"message_id":"om_1","content":"新任务 写 hello","from_owner":true}')
echo "$R" | grep -q '已接，任务 #4' || { echo "$R"; die "飞书新任务"; }
R2=$("$Y" feishu ingest --json '{"message_id":"om_1","content":"新任务 写 hello","from_owner":true}')
echo "$R2" | grep -q '"duplicate":true' && ok "同一 message_id 不会重复建任务" || die "去重失败"
"$Y" feishu ingest --json '{"message_id":"om_2","content":"状态 #4","from_owner":true}' | grep -q '#4' && ok "状态查询"
"$Y" feishu ingest --json '{"message_id":"om_3","content":"新任务 删库","from_owner":false}' | grep -q '"handled":false' && ok "同事消息不建任务"
"$Y" stop 4 >/dev/null || true

echo "── 5. daemon 重启：作者跑到一半 daemon 挂了，重启后接着跟踪到完成"
"$Y" daemon stop >/dev/null; sleep 1
FAKE_SLEEP=4 "$Y" daemon start >/dev/null
"$Y" run "慢任务" --solo > /dev/null
sleep 2; "$Y" daemon stop >/dev/null; sleep 4
"$Y" daemon start >/dev/null
"$Y" wait 5 > "$YADE_HOME"/out5.txt 2>&1 || true
grep -q "待交付" "$YADE_HOME"/out5.txt && ok "daemon 重启后接上了子进程结果" || { cat "$YADE_HOME"/out5.txt; die "5 恢复失败"; }

echo "── 6. 进程丢失：pid 不在且无退出码 → 状态未知，不自动重跑"
"$Y" daemon stop >/dev/null; sleep 1
FAKE_SLEEP=30 "$Y" daemon start >/dev/null
"$Y" run "会被杀的任务" --solo > /dev/null; sleep 2
"$Y" daemon stop >/dev/null; sleep 1
PID=$(cat "$(ls -t "$YADE_HOME"/runs/*/pid | head -1)"); kill -9 -"$PID" 2>/dev/null || kill -9 "$PID"; sleep 1
"$Y" daemon start >/dev/null; sleep 2
"$Y" show 6 | grep -q "状态未知" && ok "进程丢失标为状态未知" || { "$Y" show 6; die "6 不对"; }
"$Y" inbox | grep -q "#6" && ok "出现在「需要我处理」"

echo "── 7. HTTP 审者：OpenAI 兼容接口当审查成员（单次调用）"
"$Y" daemon stop >/dev/null; sleep 1; "$Y" daemon start >/dev/null
PORT=18765; python3 -I "$FAKE/openai_server.py" $PORT & SRV=$!; sleep 1
"$Y" runner add-http fake-http --base-url "http://127.0.0.1:$PORT/v1" --model fake-model --data-flow local >/dev/null
"$Y" runner probe fake-http | grep -q "✓" && ok "HTTP 执行端探测可达"
"$Y" member set "$QA" --runner fake-http >/dev/null
"$Y" run "写 hello" --wait > "$YADE_HOME"/out7.txt 2>&1 || true
kill $SRV 2>/dev/null || true
grep -q "待交付" "$YADE_HOME"/out7.txt && grep -q "HTTP 审者：无问题" "$YADE_HOME"/out7.txt && ok "研发 CLI 写 + HTTP 模型审，PASS" || { cat "$YADE_HOME"/out7.txt; die "7 失败"; }
"$Y" member set "$DEV" --runner fake-http >/dev/null
"$Y" run "HTTP 不能写" 2>&1 | grep -q "只能审查" && ok "HTTP 执行端不能当作者" || die "HTTP 当作者没被拦"
echo; echo "全部通过。数据目录 ${YADE_HOME}，仓库 ${REPO}"
