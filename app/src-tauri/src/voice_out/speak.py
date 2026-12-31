# 念出来的那个常驻小程序：一行一个 JSON 进，一行一个 JSON 出。用本机的 Qwen3-TTS，边生成边给。
#   进：{"n":1,"say":"…","voice":"dylan"}  {"hush":true} 都别念了
#   出：{"ready":true}  {"n":1,"pcm":"…"} 24k 单声道 16 位，base64  {"n":1,"end":true}
# 标准输入一关就退出。带 try：念一句试试能不能用，成了出 {"ok":true}
import base64, json, os, queue, re, sys, threading, time

RATE, STEP = 24000, .4
HOW = "像同事当面聊天一样，自然、连贯、语速稍快，不要播音腔"
D = "零一二三四五六七八九"


def han(n):
    """整数念法：1200000 → 一百二十万"""
    if n < 10: return D[n]
    for unit, name in ((10**8, "亿"), (10**4, "万"), (1000, "千"), (100, "百"), (10, "十")):
        if n >= unit:
            head, rest = divmod(n, unit)
            s = ("" if unit == 10 and head == 1 else han(head)) + name
            return s + (("零" if rest < unit // 10 else "") + (("一" if 10 <= rest < 20 else "") + han(rest)) if rest else "")


def number(s):
    whole, _, part = s.partition(".")
    if len(whole) > 12 or (len(whole) > 1 and whole[0] == "0"): return "".join(D[int(c)] for c in whole)
    return han(int(whole)) + ("点" + "".join(D[int(c)] for c in part) if part else "")


def big(m):
    v = float(m[1]) * {"k": 1e3, "m": 1e6}[m[2].lower()]
    return number(str(round(v)))


def spoken(t):
    """写给人看的写法换成念的：#128、71%、1.2M、app.js 直接给模型会念乱"""
    if not re.search(r"[\u4e00-\u9fff]", t): return t
    A, Z = r"(?<![A-Za-z0-9_.-])", r"(?![A-Za-z0-9_])"
    for a, b in (
        (r"(?<=\d),(?=\d{3}(?!\d))", ""),
        (r"\b([\w-]*[A-Za-z][\w-]*)\.([a-z]{1,5})\b", r"\1 点 \2"),
        (r"#(\d+)\s*(?:号)?", lambda m: number(m[1]) + "号"),
        (A + r"(\d+(?:\.\d+)?)\s*%", lambda m: "百分之" + number(m[1])),
        (A + r"v?(\d+(?:\.\d+){2,})" + Z, lambda m: "点".join("".join(D[int(c)] for c in p) for p in m[1].split("."))),
        (A + r"(\d+(?:\.\d+)?)([kKM])" + Z, big),
        (A + r"(\d{4})(?=\s*年)", lambda m: "".join(D[int(c)] for c in m[1])),
        (A + r"2(?=\s*[个次条位轮天项张份台种遍])", "两"),
        (A + r"(?<!:)(\d+(?:\.\d+)?)" + Z + r"(?!:\d)", lambda m: number(m[1])),
    ): t = re.sub(a, b, t)
    return t


def enough(have, spent, about):
    """手上这些够不够开口：电脑忙的时候生成得比念得慢，先多攒一点，免得念到一半断掉。照现在的速度，剩下的要赶在念完之前生成好"""
    return have > 0 and (about - have) * spent / have <= about * .85


def main():
    out, jobs, now = sys.stdout, queue.Queue(), [0]
    sys.stdout = sys.stderr   # 库里打印的东西别混进来

    def tell(**v): out.write(json.dumps(v) + "\n"); out.flush()

    def read():
        for line in sys.stdin:
            v = json.loads(line)
            if v.get("hush"): now[0] += 1
            else: jobs.put((now[0], v))
        os._exit(0)
    if sys.argv[2:] != ["try"]: threading.Thread(target=read, daemon=True).start()

    import numpy as np
    from mlx_audio.tts.utils import load
    model = load(sys.argv[1])

    def make(text, voice):
        zh = re.search(r"[\u4e00-\u9fff]", text)
        for r in model.generate(text, voice=voice, lang_code="chinese" if zh else "english", instruct=HOW if zh else None, stream=True, streaming_interval=STEP):
            yield (np.clip(np.array(r.audio), -1, 1) * 32767).astype("<i2").tobytes()
    for _ in make("好的。", "dylan"): pass
    if sys.argv[2:] == ["try"]: return tell(ok=True)
    tell(ready=True)
    while True:
        turn, v = jobs.get()
        if turn != now[0]: continue
        text, held, made, began = spoken(v["say"]), [], 0, time.monotonic()
        send = lambda b: tell(n=v["n"], pcm=base64.b64encode(b).decode())
        for b in make(text, v["voice"]):
            if turn != now[0]: break
            made += len(b) / 2 / RATE
            if held is not None:
                held.append(b)
                if not enough(made, time.monotonic() - began, len(text) * .23): continue
                b, held = b"".join(held), None
            send(b)
        else:
            if held: send(b"".join(held))
            tell(n=v["n"], end=True)


if __name__ == "__main__": main()
