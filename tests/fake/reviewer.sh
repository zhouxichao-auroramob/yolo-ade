#!/bin/sh
# 假审者：没有 F1 时报一个 major；有 F1 时看文件内容（diff 里有 world 就关闭），FAKE_REVIEW_MODE=insist 时坚持。
p=$(cat)
if echo "$p" | grep -q "^- F1"; then
  if [ "${FAKE_REVIEW_MODE:-ok}" = insist ] || ! echo "$p" | grep -q "+world"; then
    echo '```json'; echo '{"complete":true,"summary":"F1 仍在","findings":[{"id":"F1","status":"open","evidence":"还是少 world"}]}'; echo '```'
  else
    echo '```json'; echo '{"complete":true,"summary":"已修好","findings":[{"id":"F1","status":"closed","evidence":"有 world 了"}]}'; echo '```'
  fi
else
  echo '```json'
  echo '{"complete":true,"summary":"缺第二行","findings":[{"severity":"major","file":"hello.txt","line":1,"claim":"缺少 world 行","evidence":"hello.txt 只有一行","verify":"cat hello.txt"},{"severity":"minor","file":"nope.txt","line":3,"claim":"引用不存在的文件","evidence":"-"}]}'
  echo '```'
fi
