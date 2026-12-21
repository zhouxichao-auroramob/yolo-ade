#!/usr/bin/env python3
"""语音读法的回放测试：把 voice_cases.json 里的每条交给跟 ADE 一样的提示和快模型，对照期望。改提示前后都跑一遍。
用法：python3 -I tools/voice_eval.py"""
import json, os, subprocess, sys, time
here = os.path.dirname(os.path.abspath(__file__))
root = os.path.dirname(here)
system = open(os.path.join(root, "app/src-tauri/src/voice_prompt.txt")).read()
cases = json.load(open(os.path.join(here, "voice_cases.json")))
off = os.path.join(os.environ.get("TMPDIR", "/tmp"), "yade-hooks-off.json")
open(off, "w").write('{"disableAllHooks":true}')
sysf = os.path.join(os.environ.get("TMPDIR", "/tmp"), "yade-voice-sys.txt")
open(sysf, "w").write(system)
cmd = ["zsh", "-l", "-i", "-c", f'claude -p --model haiku --input-format stream-json --output-format stream-json --verbose --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --settings {off} --system-prompt "$(cat {sysf})"']
p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
def ask(msg):
    p.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": msg}}, ensure_ascii=False) + "\n"); p.stdin.flush()
    while True:
        line = p.stdout.readline()
        if not line: return ""
        d = json.loads(line)
        if d.get("type") == "result": return d.get("result", "")
fails = 0
for c in cases:
    caps = {"interrupt": True, "terminal": True, "buttons": c.get("buttons", []), "tasks": [], "people": True}
    msg = (f"<context>\ntask_title: 测试\nterms: {c.get('terms','')}\nrecent_messages:\n{c.get('recent','')}\n</context>\n\n"
           f"<capabilities>\n{json.dumps(caps, ensure_ascii=False)}\n</capabilities>\n\n<box>\nbefore: {json.dumps(c.get('before',''), ensure_ascii=False)}\nafter: \"\"\n</box>\n\n"
           f"<prev_clean>\n{c['prev']}\n</prev_clean>\n\n<trigger>pause</trigger>\n\n<timeline>\n{c['timeline']}\n</timeline>")
    t = time.time(); out = ask(msg); dt = time.time() - t
    try: v = json.loads(out[out.index("{"):out.rindex("}") + 1])
    except Exception: v = {}
    e, bad = c["expect"], []
    clean = v.get("clean", "")
    if "send" in e and v.get("send") != e["send"]: bad.append(f"send={v.get('send')}")
    if "send_in" in e and v.get("send") not in e["send_in"]: bad.append(f"send={v.get('send')}")
    if "clean_has" in e and e["clean_has"] not in clean: bad.append(f"clean 缺「{e['clean_has']}」")
    if "clean_not" in e and e["clean_not"] in clean: bad.append(f"clean 不该有「{e['clean_not']}」")
    if "clean_count" in e and clean.count(e["clean_count"][0]) != e["clean_count"][1]: bad.append(f"「{e['clean_count'][0]}」出现 {clean.count(e['clean_count'][0])} 次")
    if "act" in e and (v.get("act") or {}).get("do") != e["act"]: bad.append(f"act={(v.get('act') or {}).get('do')}")
    if "act_id" in e and (v.get("act") or {}).get("id") != e["act_id"]: bad.append(f"act.id={(v.get('act') or {}).get('id')}")
    fails += bool(bad)
    print(f"{'✗' if bad else '✓'} {dt:4.1f}s {c['name']}  {'; '.join(bad)}\n      {json.dumps(v, ensure_ascii=False)}")
p.kill()
print(f"\n{len(cases) - fails}/{len(cases)} 通过")
sys.exit(1 if fails else 0)
