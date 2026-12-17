#!/bin/sh
# 假作者：第 1 轮写 hello.txt；之后按 FAKE_AUTHOR_MODE 回应问题（fix / rebut）。
p=$(cat)
sleep "${FAKE_SLEEP:-0}"
if echo "$p" | grep -q "审查者提出的问题"; then
  if [ "${FAKE_AUTHOR_MODE:-fix}" = rebut ]; then
    echo '```json'; echo '{"responses":[{"id":"F1","disposition":"rebut","note":"空行是故意的，见 README"}]}'; echo '```'
  else
    printf 'hello\nworld\n' > hello.txt
    echo '```json'; echo '{"responses":[{"id":"F1","disposition":"fixed","note":"补了 world"}]}'; echo '```'
  fi
else
  printf 'hello\n' > hello.txt
  echo "写好了 hello.txt"
fi
