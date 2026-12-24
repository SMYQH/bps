"""Smoke test an installed Codex with a temporary home and a synthetic Responses server."""
import http.server, json, os, subprocess, tempfile, threading, pathlib
events = []
class Probe(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_POST(self):
        events.append((self.path, bool(self.headers.get('Session-Id')), bool(self.headers.get('Authorization')),self.headers.get('content-encoding')))
        self.rfile.read(int(self.headers.get("content-length",0)))
        message=dict(type="message",id="msg_1",role="assistant",status="completed",content=[dict(type="output_text",text="OK")])
        body=b""
        for event in [dict(type="response.created",response=dict(id="resp_1",output=[])),dict(type="response.output_item.done",item=message,output_index=0),dict(type="response.completed",response=dict(id="resp_1",status="completed",output=[message]))]:
            body+=f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode()
        self.send_response(200)
        self.send_header("Content-Type","text/event-stream")
        self.send_header("Content-Length",str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with tempfile.TemporaryDirectory() as folder, http.server.ThreadingHTTPServer(("127.0.0.1",0),Probe) as server:
    root=pathlib.Path(folder)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    for key in [False,True]:
        config=f'''model_provider = "smarter_gpt"
model = "gpt-6.2-sol"
[model_providers.smarter_gpt]
name = "Smarter GPT"
base_url = "http://127.0.0.1:{server.server_port}/v1"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
'''
        if key: config+='env_key = "SMARTER_GPT_API_KEY"\n'
        (root/"config.toml").write_text(config)
        env={k:v for k,v in os.environ.items() if k.lower() in ('path','systemroot','temp','tmp','localappdata','appdata','comspec','pathext','userprofile')}
        env.update(CODEX_HOME=folder,SMARTER_GPT_API_KEY='synthetic')
        result=subprocess.run(
            ['codex','exec','--skip-git-repo-check','--ephemeral','--sandbox','read-only','OK'],
            cwd=folder,env=env,stdin=subprocess.DEVNULL,capture_output=True,timeout=35,
        )
        print(events, result.returncode, flush=True)
        if result.returncode: print(result.stderr.decode(errors='replace')[-800:])
        assert events==[('/v1/responses',True,key,None)] and result.returncode==0
        events.clear()
    server.shutdown()
