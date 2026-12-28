#!/usr/bin/env python3
"""Exercise real GUI automation, MCP stdio, the embedded SDK and the sandboxed HTML.
Only OPC replies are synthetic. --inbox is a test-only pipe adapter for restricted runners.
"""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile

MIME = "text/html;profile=mcp-app"
URI = "ui://opclook/monitor"
EXT = "io.modelcontextprotocol/ui"
BASE = Path(__file__).resolve().parents[1]
FLAGS = ["--ignored", "--nocapture", "--test-threads=1"]
SIZES = (10, 100, 1000, 10000)


def compact(o):
    return json.dumps(o, ensure_ascii=False, separators=(",", ":"))


class Client:
    def __init__(self, process):
        self.proc = process
        self.serial = self.size = 0

    def rpc(self, method, params, notify=False):
        self.serial += 1
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            msg["id"] = self.serial
        line = (compact(msg) + "\n").encode()
        self.size += len(line)
        self.proc.stdin.write(line)
        self.proc.stdin.flush()
        if notify:
            return
        response = self.proc.stdout.readline()
        self.size += len(response)
        assert response, (method, self.proc.poll())
        reply = json.loads(response)
        assert reply["id"] == self.serial and "result" in reply, reply
        return reply["result"]

    def init(self, apps=True):
        caps = {"extensions": {EXT: {"mimeTypes": [MIME]}}} if apps else {}
        hello = self.rpc("initialize", {"capabilities": caps, "protocolVersion": "2025-11-25",
                                        "clientInfo": {"name": "OPCLook-lab", "version": "1"}})
        assert ("resources" in hello["capabilities"]) == apps
        self.rpc("notifications/initialized", {}, True)
        catalog = self.rpc("tools/list", {})["tools"]
        assert len(catalog) == (14 if apps else 7)
        if apps:
            assert self.rpc("resources/list", {})["resources"][0]["uri"] == URI
            assert not self.rpc("resources/templates/list", {})["resourceTemplates"]
        self.size = 0
        return hello.get("instructions", "")

    def call(self, name, args=None, owner="ses_live", ok=True):
        r = self.rpc("tools/call", {"name": name, "arguments": args or {},
                                   "_meta": {"ai.opencode/sessionID": owner}})
        if ok:
            assert not r["isError"] and r["structuredContent"]["ok"], (name, r)
        return r

    def document(self):
        item, = self.rpc("resources/read", {"uri": URI})["contents"]
        assert item["uri"] == URI and item["mimeType"] == MIME
        assert not any(item["_meta"]["ui"]["csp"].values())
        return item["text"]


def ready(proc, marker):
    for line in proc.stdout:
        if marker in line:
            return
    raise RuntimeError(f"Fixture exited before {marker!r}")


@contextmanager
def session(opts, count):
    with tempfile.TemporaryDirectory(prefix="opclook-") as home:
        env = dict(os.environ, HOME=home, LOCALAPPDATA=home, OPCLOOK_MONITOR_PROFILE=home,
                   OPCLOOK_MONITOR_FIXTURE=str(count), OPCLOOK_GUI_TEST=str(opts.gui.resolve()))
        env.pop("OPCLOOK_MONITOR_INBOX", None)
        procs = []

        def start(path, *args):
            p = sp.Popen([str(path.resolve()), *args], env=env, stdin=sp.PIPE, stdout=sp.PIPE)
            procs.append(p)
            return p

        try:
            if opts.inbox:
                cli = start(opts.cli, "--exact", "mcp::tests::monitor_bridge", *FLAGS)
                ready(cli, b"OPCLOOK_BRIDGE_READY")
            else:
                gui = start(opts.gui, "--exact", "app::automation::tests::monitor_fixture", *FLAGS)
                ready(gui, b"OPCLOOK_FIXTURE_READY")
                cli = start(opts.cli, "mcp")
            yield Client(cli), procs
        finally:
            for proc in reversed(procs):
                proc.stdin.close()
                try:
                    code = proc.wait(timeout=10)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise
                assert code == 0, (proc.args, code)


def data(result):
    return result["structuredContent"]["data"]


def verify(opts, count):
    with session(opts, count) as (c, _):
        c.init()
        opened = c.call("open_monitor")
        assert opened["structuredContent"] == {"ok": True}
        panel = {"panel_id": opened["_meta"]["panel_id"]}
        ua, da = data(c.call("ui_sessions", panel))["sessions"]
        assert ua["protocol"] == "ua" and da["protocol"] == "da"
        target = {**panel, "session": 1, "epoch": ua["epoch"]}
        snapshot = data(c.call("ui_snapshot", dict(target, limit=100)))
        assert snapshot["total"] == count and len(snapshot["rows"]) == min(count, 100)
        assert snapshot["rows"][5][4] == "18446744073709551615"
        assert snapshot["rows"][4][8] and snapshot["rows"][4][4] is None
        assert data(c.call("ui_snapshot", dict(target, offset=count - 1)))["next"] is None
        assert c.call("ui_snapshot", dict(target, session=2), ok=False)["isError"]
        assert data(c.call("ui_snapshot", dict(target, session=2, epoch=da["epoch"])))["total"] == 10
        assert c.call("ui_sessions", panel, "ses_other", False)["isError"]
        for added in [4, 0]:
            r = data(c.call("ui_watch", dict(target, folder="ns=2;s=Pump", limit=0)))
            assert r["added"] == added and not r["browse_errors"], r
        rows = data(c.call("ui_snapshot", dict(target, filter="pump", sort="value")))["rows"]
        assert len(rows) == 4
        print(f"PASS {count} signals, exact UInt64, stale, isolated UA/DA, recursive Watch, duplicate folder")


# A local host double matching OpenCode Desktop's iframe, bridge and CSP. No HTTP server.
WRAPPER = """<style>*{margin:0;border:0}iframe{display:block;width:100%;height:100%}</style>
<iframe sandbox="allow-scripts allow-forms" allow="clipboard-read 'none'; clipboard-write 'none'"></iframe>"""
BRIDGE = """([html,initial])=>{
  const f=document.querySelector("iframe")
  const send = msg=>f.contentWindow.postMessage({jsonrpc:'2.0',...msg},'*')
  window.post = send
  window.events = []
  addEventListener("message",async e=>{
    if(e.source!==f.contentWindow)return
    const {id,method,params}=e.data
    events.push(method||'response:'+id)
    if(method==='ui/initialize'){
      send({id,result:{protocolVersion:params.protocolVersion,hostInfo:{name:'opencode',version:'lab'},
        hostCapabilities:{openLinks:{},serverTools:{},serverResources:{},logging:{},sandbox:{csp:{},permissions:{}}},
        hostContext:{theme:'dark',locale:'ru-RU',timeZone:'Asia/Yekaterinburg',platform:'desktop',
          displayMode:'inline',availableDisplayModes:['inline'],containerDimensions:{maxHeight:640}}}})
    }else if(method==='ui/notifications/initialized'){
      send({method:'ui/notifications/tool-input',params:{arguments:{}}})
      send({method:'ui/notifications/tool-result',params:initial})
    }else if(method==='tools/call'){
      send({id,result:await window.callMonitor(params)})
    }else if(method && id!==undefined){
      send({id,error:{code:-32000,message:'Unsupported'}})
    }
  })
  f.srcdoc=html
}"""
POLICY = """<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob: data:; style-src 'self' 'unsafe-inline' blob: data:; img-src 'self' data: blob:; font-src 'self' data: blob:; media-src 'self' data: blob:; worker-src 'self' blob:; connect-src 'none'; frame-src 'none'; object-src 'none'; form-action 'none'; base-uri 'self'">"""


def browser_test(opts):
    from playwright.sync_api import sync_playwright, expect
    with session(opts, 10000) as (c, _), sync_playwright() as pw:
        c.init()
        launch = c.call("open_monitor")
        args = ["--disable-dev-shm-usage"]
        if opts.single_process:
            args += ["--single-process", "--no-zygote", "--disable-gpu"]
        browser = pw.chromium.launch(executable_path=opts.chromium, args=args)
        page = browser.new_page(viewport={"width": 1180, "height": 600}, timezone_id="Asia/Yekaterinburg")
        errors, calls, requests = [], [], []
        page.on("pageerror", lambda exc: errors.append(str(exc)))
        page.on("request", lambda req: requests.append(req.url))
        page.set_default_timeout(6000)
        page.set_content(WRAPPER)
        opts.out.mkdir(exist_ok=True, parents=True)

        def call(params):
            name = params["name"]
            assert name in {"ui_sessions", "ui_browse", "ui_watch", "ui_snapshot", "ui_select"}
            calls.append(name)
            return c.call(name, params.get("arguments"))

        page.expose_function("callMonitor", call)
        page.evaluate(BRIDGE, [POLICY + c.document(), launch])
        f = page.frame_locator("iframe")
        loc = f.locator
        try:
            expect(loc("#total")).to_have_text("10000")
            expect(loc("#tree [role=treeitem]")).to_have_count(3)
            assert loc("#rows tr").count() == 100
            expect(loc("#rows")).to_contain_text("18446744073709551615")
            loc("#tree").press("ArrowRight")
            expect(loc("#tree [role=treeitem]")).to_have_count(6)
            loc("#tree").press("ArrowDown")
            loc("#tree").press("ArrowRight")
            expect(loc("#tree [role=treeitem]")).to_have_count(8)
            loc("#rows input").nth(2).check()
            loc("#rows input").nth(1).check()
            expect(loc("#inspector")).to_contain_text("PT102")
            page.screenshot(path=opts.out / "OPCLook-Live-Dark.png")
            loc("#prepare").click()
            expect(loc("#dialog")).to_be_visible()
            assert not loc("#send").is_visible()
            prompt = loc("#summary").input_value()
            key = re.search(r"[a-f0-9]{32}", prompt).group()
            assert "PT102" not in prompt
            request = {"selection_id": key}
            assert c.call("get_selection", request, "ses_other", False)["isError"]
            selected = data(c.call("get_selection", request))
            assert {row[1].split(".")[-1] for row in selected["rows"]} == {"PT102", "FT103"}
            page.screenshot(path=opts.out / "OPCLook-Live-Selection.png")
            loc("#dismiss").click()
            loc("#clear").click()
            loc("#tree").press("Home")
            loc("#tree").press("Enter")
            expect(loc("#total")).to_have_text("10004")
            loc("#tree [role=treeitem] span").first.dblclick()
            expect(loc("#notice")).to_contain_text("0")
            assert calls.count("ui_watch") == 2
            expect(loc("#total")).to_have_text("10004")
            loc("#watchSearch").fill("INERT")
            expect(loc("#rows")).to_contain_text("<img")
            assert not loc("#rows img").count()
            loc("#watchSearch").fill("")
            expect(loc("#rows tr")).to_have_count(100)
            loc("#next").click()
            expect(loc("#count")).to_contain_text("101")
            loc("#issues").click()
            expect(loc("#count")).to_contain_text("/ 400")
            loc("#session").select_option("2")
            expect(loc("#total")).to_have_text("10")
            expect(loc("#protocol")).to_have_text("OPC DA")
            page.evaluate("post({method:'ui/notifications/host-context-changed',params:{theme:'light'}})")
            expect(loc("html")).to_have_attribute("data-theme", "light")
            loc("#rows input").nth(1).check()
            page.screenshot(path=opts.out / "OPCLook-Live-Light.png")
            page.set_viewport_size({"width": 420, "height": 600})
            if loc("#browser").is_visible():
                loc("#treeToggle").click()
            loc("#issues").click()
            expect(loc("#rows tr")).to_have_count(4)
            page.screenshot(path=opts.out / "OPCLook-Live-Panel.png")
            loc("#copy").click()
            expect(loc("#summary")).to_have_value(re.compile(".*PT102", re.S))
            loc("#dismiss").click()
            loc("#period").select_option("1")
            loc("#pause").click()
            page.wait_for_timeout(200)
            n = len(calls)
            page.wait_for_timeout(1200)
            assert len(calls) == n
            loc("#refresh").click()
            page.wait_for_timeout(300)
            assert len(calls) > n
            loc("#pause").click()
            page.wait_for_timeout(300)
            page.evaluate("post({id:900,method:'ui/resource-teardown',params:{}})")
            page.wait_for_function("events.includes('response:900')")
            n = len(calls)
            page.wait_for_timeout(1200)
            assert len(calls) == n
            events = page.evaluate("events")
            assert not ({"ui/message", "ui/update-model-context"} & set(events))
            assert not errors and not requests, (errors, requests)
            print(f"PASS Chromium {browser.version}, {len(calls)} app calls, no external traffic, no model events")
        except Exception:
            page.screenshot(path=opts.out / "debug.png")
            print("bridge", calls, errors, requests, page.evaluate("events"))
            print(loc("#notice").text_content(), loc("#count").text_content())
            raise
        finally:
            browser.close()


def executable(*args):
    # Resolve cargo's exact artifact rather than picking a stale libtest hash.
    cmd = ["cargo", *args, "--locked", "--message-format=json-render-diagnostics"]
    result = sp.run(cmd, check=True, stdout=sp.PIPE, cwd=BASE)
    paths = [record["executable"] for record in map(json.loads, result.stdout.splitlines())
             if record.get("executable")]
    assert len(paths) == 1, paths
    return Path(paths[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gui", type=Path, help="opclook --lib test executable")
    parser.add_argument("--cli", type=Path, help="opclook-cli or its test executable with --inbox")
    parser.add_argument("--inbox", action="store_true", help="test-only stdin adapter, skips native socket")
    parser.add_argument("--chromium", help="optional Chromium path, defaults to Playwright")
    parser.add_argument("--single-process", action="store_true")
    parser.add_argument("--out", type=Path, default=BASE / "target" / "monitor")
    parser.add_argument("--opencode", type=Path, help="audited OpenCode checkout for benchmark")
    parser.add_argument("--mode", choices=["all", "browser", "smoke", "bench"], default="all")
    opts = parser.parse_args()
    if not opts.gui:
        opts.gui = executable("test", "--no-run", "-p", "opclook", "--lib", "--features", "ui-snapshots,test-support")
    if not opts.cli:
        args = ["test", "--no-run"] if opts.inbox else ["build"]
        opts.cli = executable(*args, "-p", "opclook-cli", "--bin", "opclook-cli")
    if opts.mode in ("all", "smoke"):
        for count in SIZES:
            verify(opts, count)
    if opts.mode in ("all", "browser"):
        browser_test(opts)
    if opts.mode == "bench" or (opts.mode == "all" and opts.opencode):
        from monitor_benchmark import measure
        measure(opts, session, SIZES, BASE, compact)


if __name__ == "__main__":
    main()
