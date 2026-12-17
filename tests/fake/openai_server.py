# 假的 OpenAI 兼容接口：/v1/models 和 /v1/chat/completions，审查结果固定为「无问题」。
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def _send(self, obj):
        b = json.dumps(obj).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        self._send({"data": [{"id": "fake-model"}]})
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0)); body = json.loads(self.rfile.read(n))
        ok = "hello" in body["messages"][-1]["content"]
        content = "看过了。\n```json\n" + json.dumps({"complete": True, "summary": "HTTP 审者：无问题" if ok else "没看到改动", "findings": []}, ensure_ascii=False) + "\n```"
        self._send({"choices": [{"message": {"role": "assistant", "content": content}}]})

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
