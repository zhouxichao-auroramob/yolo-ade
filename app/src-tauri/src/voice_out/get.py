# 下载模型：大文件切成小段并行下（一条连接很慢），下完按 sha256 核对。断了再跑，下好的段不用重下
import hashlib, json, os, subprocess, sys, threading, time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
CHUNK, NAME = 16 << 20, "mlx-community/Qwen3-TTS-12Hz-0.6B-CustomVoice-8bit"
FROM = [f"https://www.modelscope.cn/models/{NAME}/resolve/master/", f"https://huggingface.co/{NAME}/resolve/main/"]


def tell(**v):
    try: print(json.dumps(v, ensure_ascii=False), flush=True)
    except BrokenPipeError: os._exit(1)   # ADE 关了：别自己接着下，下次再点会和新的抢着写


def fail(why): tell(error=why); os._exit(1)


def count(size): return (size + CHUNK - 1) // CHUNK


def sha(p):
    with open(p, "rb") as f: return hashlib.file_digest(f, "sha256").hexdigest()


def main():
    to = os.path.join(HERE, sys.argv[1])
    with open(os.path.join(HERE, "model.json")) as f: want = json.load(f)
    want = {p: v for p, v in want.items() if not (os.path.exists(f"{to}/{p}") and sha(f"{to}/{p}") == v[1])}   # 坏了的也重下
    parts = [(p, i, min(CHUNK, size - i * CHUNK)) for p, (size, _) in want.items() for i in range(count(size))]
    path = lambda p, i: f"{to}/{p}.parts/{i:04}"
    for p in want: os.makedirs(f"{to}/{p}.parts", exist_ok=True)
    total, got, lock = sum(s for *_, s in parts) or 1, [0], threading.Lock()

    def one(part):
        p, i, size = part; f = path(p, i)
        for go in range(12):
            if os.path.exists(f) and os.path.getsize(f) == size:
                with lock:
                    got[0] += size
                    tell(pct=5 + got[0] * 94 // total)
                return
            # 国内的源直连最快；连着不行就换一个、走你平时的代理
            src = FROM[go % 6 // 3]
            r = subprocess.run(["curl", "-fsSL", "--connect-timeout", "10", "--speed-limit", "20000", "--speed-time", "15", "-r", f"{i * CHUNK}-{i * CHUNK + size - 1}", "-o", f,
                                *(["--noproxy", "*"] if go % 6 < 3 else []), src + p], stderr=subprocess.DEVNULL)
            if r.returncode: time.sleep(min(go, 5))
        fail("模型没下载完，检查一下网络，再点一次会接着下")

    with ThreadPoolExecutor(12) as ex: list(ex.map(one, parts))
    for p, (size, sum_) in want.items():
        out, tmp = f"{to}/{p}", f"{to}/{p}.tmp"
        with open(tmp, "wb") as w:
            for i in range(count(size)):
                with open(path(p, i), "rb") as r: w.write(r.read())
        ok = sha(tmp) == sum_
        for i in range(count(size)): os.remove(path(p, i))
        os.rmdir(f"{to}/{p}.parts")
        if not ok: os.remove(tmp); fail("下载的模型不完整，再点一次重新下载")
        os.rename(tmp, out)


main()
