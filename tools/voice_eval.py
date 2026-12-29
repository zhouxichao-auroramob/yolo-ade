#!/usr/bin/env python3
"""语音读法的回放测试：把 voice_cases.json 里的每条交给跟 ADE 一样的提示和快模型，对照期望。改提示前后都跑一遍。
用法：python3 -I tools/voice_eval.py [claude|agy|codex] [型号]；PART=1/4 只跑四份里的第一份，几份可以同时跑"""
import json, os, subprocess, sys, time
here = os.path.dirname(os.path.abspath(__file__))
root = os.path.dirname(here)
system = open(os.path.join(root, "app/src-tauri/src/voice_prompt.txt")).read()
cases = json.load(open(os.path.join(here, "voice_cases.json")))
k, n = map(int, os.environ.get("PART", "1/1").split("/")); cases = cases[k - 1::n]
off = os.path.join(os.environ.get("TMPDIR", "/tmp"), "yade-hooks-off.json")
open(off, "w").write('{"disableAllHooks":true}')
sysf = os.path.join(os.environ.get("TMPDIR", "/tmp"), "yade-voice-sys.txt")
open(sysf, "w").write(system)
cmd = ["zsh", "-l", "-i", "-c", f'claude -p --model {(sys.argv + ["", ""])[2] or "haiku"} --effort low --input-format stream-json --output-format stream-json --verbose --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --settings {off} --system-prompt "$(cat {sysf})"']
cli, model = (sys.argv + ["claude"])[1], (sys.argv + ["", ""])[2]
if cli == "agy": cmd[-1] = f"agy -p='' --model {model or 'gemini-helium-low'} --effort low --input-format stream-json --output-format stream-json --disable-slash-commands"
if cli == "codex": cmd[-1] = "codex app-server"
work = os.path.join(os.environ.get("TMPDIR", "/tmp"), "yade-voice-eval"); os.makedirs(work, exist_ok=True); os.chdir(work)
p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
def put(d): p.stdin.write(json.dumps(d, ensure_ascii=False) + "\n"); p.stdin.flush()
def get(f):
    while True:
        line = p.stdout.readline()
        if not line: return ""
        try: r = f(json.loads(line))
        except ValueError: continue
        if r is not None: return r
thread, part, first = "", [""], True
if cli == "codex":
    put({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "yolo-ade", "version": "1"}}}); put({"method": "initialized", "params": {}})
    put({"id": 2, "method": "thread/start", "params": {"ephemeral": True, "baseInstructions": system, "sandbox": "read-only", "approvalPolicy": "never", "model": model or "gpt-6-luna"}})
    thread = get(lambda d: d["result"]["thread"]["id"] if d.get("id") == 2 else None)
def codex_done(d):
    it = d.get("params", {}).get("item", {})
    if d.get("method") == "item/completed" and it.get("type") == "agentMessage": part[0] = it["text"]
    return part[0] if d.get("method") == "turn/completed" else None
def ask(msg):
    global first
    if cli == "claude":
        put({"type": "user", "message": {"role": "user", "content": msg}}); return get(lambda d: d.get("result", "") if d.get("type") == "result" else None)
    if cli == "agy":
        if first: msg = system + "\n\n---\n以后每条消息都是一次调用，按上面的格式只输出 JSON，不用任何工具。第一条：\n" + msg
        first = False
        put({"event": "user", "message": {"role": "user", "content": msg}}); return get(lambda d: d["result"].get("response", "") if d.get("event") == "result" else None)
    part[0] = ""; put({"id": 9, "method": "turn/start", "params": {"threadId": thread, "effort": "low", "input": [{"type": "text", "text": msg}]}}); return get(codex_done)
fails = 0
for c in cases:
    caps = {"interrupt": True, "terminal": True, "buttons": c.get("buttons", []), "tasks": [], "people": c.get("people", True), "actions": [{"id": a} for a in c.get("actions", [])]}
    msg = (f"<conversation>\n{c['conversation']}\n</conversation>\n\n" if c.get("conversation") else "") + (f"<other_tasks>\n{c['other']}\n</other_tasks>\n\n" if c.get("other") else "") + (f"<context>\ntask_title: 测试\nterms: {c.get('terms','')}\nrecent_messages:\n{c.get('recent','')}\n</context>\n\n"
           f"<capabilities>\n{json.dumps(caps, ensure_ascii=False)}\n</capabilities>\n\n<box>\nbefore: {json.dumps(c.get('before',''), ensure_ascii=False)}\nafter: \"\"\n</box>\n\n"
           f"<prev_clean>\n{c['prev']}\n</prev_clean>\n\n<trigger>pause</trigger>\n\n<sounds_like>\n{c.get('near','')}\n</sounds_like>\n\n<also_heard>\n{c.get('also','')}\n</also_heard>\n\n<timeline>\n{c['timeline']}\n</timeline>")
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
    if "py" in e and not any(x.get("py") == e["py"] for x in v.get("to") or []): bad.append(f"to={v.get('to')}")
    fails += bool(bad)
    print(f"{'✗' if bad else '✓'} {dt:4.1f}s {c['name']}  {'; '.join(bad)}\n      {json.dumps(v, ensure_ascii=False)}")
p.kill()
print(f"\n{len(cases) - fails}/{len(cases)} 通过")
sys.exit(1 if fails else 0)
