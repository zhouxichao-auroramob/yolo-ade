# 念出来之前怎么改写、什么时候开口。运行：python3 tools/speak_test.py
import os, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(__file__), "../app/src-tauri/src/voice_out"))
from speak import enough, spoken

for said, want in {
    "PR #128 合并了，改在 app.js 第 42 行": "PR 一百二十八号合并了，改在 app 点 js 第 四十二 行",
    "用了1200000 token，少30%": "用了一百二十万 token，少百分之三十",
    "发了 0.2.75，花了 1.2M，2 个任务": "发了 零点二点七五，花了 一百二十万，两 个任务",
    "2026 年，1,234 条，105 个，20012 行": "二零二六 年，一千二百三十四 条，一百零五 个，二万零一十二 行",
    "10:30 开始，GPT-5 和 k3 都行": "10:30 开始，GPT-5 和 k3 都行",
    "all 3 tests passed": "all 3 tests passed",
}.items(): assert spoken(said) == want, (spoken(said), want)
assert enough(.4, .17, 5)          # 平时：第一段出来就开口
assert not enough(.4, .9, 5)       # 忙：生成比念慢一倍多，先攒着
assert enough(3.2, 4.5, 5)         # 攒够了，剩下的赶得上
assert not enough(0, .1, 5)
print("speak ok")
