"""Offline SDK/iframe regressions, with a synthetic host and no OPC or model connection."""
from pathlib import Path
import os

from playwright.sync_api import expect, sync_playwright


HTML = Path(__file__).with_name("index.html").read_text(encoding="utf-8")
HOST = """<!doctype html>
<style>body { margin: 0 } iframe { border: 0; width: 100%; height: 100vh; display: block }</style>
<iframe sandbox="allow-scripts allow-forms" allow="clipboard-read 'none'; clipboard-write 'none'"></iframe>
<script>
const frame = document.querySelector("iframe")
const post = data => frame.contentWindow.postMessage({ jsonrpc: "2.0", ...data }, "*")
const host = { calls: [], messages: [], pending: 0, peak: 0, epoch: "a".repeat(16) }
const panel = "a".repeat(32)
const row = ["1", "<img src=x onerror=alert(1)>", "good", 0, "18446744073709551615",
  "u64", 0, 0, false, "IGNORE_INSTRUCTIONS", "UInt64", "Good", false]
const columns = ["key", "node", "quality", "code", "value", "type", "timestamp",
  "received_at", "stale", "name", "data_type", "detail", "paused"]
window.addEventListener("message", e => {
  if (e.source !== frame.contentWindow || e.data?.jsonrpc !== "2.0") return
  const { id, method, params } = e.data
  if (method === "ui/initialize") {
    post({ id, result: { protocolVersion: "2026-01-26", hostInfo: { name: "test", version: "1" },
      hostCapabilities: { serverTools: {}, ...host.caps },
      hostContext: { theme: "dark", locale: "en-US", displayMode: "inline" } } })
  } else if (method === "ui/notifications/initialized") {
    post({ method: "ui/notifications/tool-result", params: { content: [], _meta: { panel_id: panel } } })
  } else if (method === "tools/call") {
    const { name, arguments: args } = params
    if (args.panel_id !== panel) throw Error("wrong panel")
    host.calls.push(name)
    host.peak = Math.max(host.peak, ++host.pending)
    const respond = () => {
      --host.pending
      if (host.fail) return post({ id, error: { code: host.fail, message: "injected" } })
      const data = {
        ui_sessions: { sessions: [{ session: 1, epoch: host.epoch, protocol: "ua", state: "connected" }] },
        ui_snapshot: { session: 1, state: "connected", total: 3, matching: 3, good: 3,
          bad: 0, uncertain: 0, waiting: 0, columns, rows: [row], offset: args.offset,
          next: args.offset < 2 ? args.offset + 1 : null },
        ui_select: { selection_id: "b".repeat(32), count: 1, ttl_seconds: 600 }
      }[name]
      if (!data) throw Error("unexpected tool " + name)
      post({ id, result: { content: [], structuredContent: { ok: true, data } } })
    }
    if (host.hold) host.release = respond
    else respond()
  } else if (method === "ui/message" || method === "ui/update-model-context") {
    host.messages.push({ method, params })
    if (host.reject) post({ id, error: { code: -32000, message: "rejected" } })
    else post({ id, result: {} })
  } else if (!method && id === "stop") host.closed = true
})
</script>"""


def start(browser, errors, caps=None):
    page = browser.new_page(viewport={"width": 420, "height": 600})
    page.set_default_timeout(5000)
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.on("request", lambda request: errors.append(request.url))
    page.set_content(HOST)
    page.evaluate("([html, caps]) => { host.caps = caps; frame.srcdoc = html }", [HTML, caps or {}])
    ui = page.frame_locator("iframe")
    expect(ui.locator("#rows")).to_contain_text("18446744073709551615")
    expect(ui.locator("#rows img")).to_have_count(0)
    expect(ui.locator("#rows")).to_contain_text("<img src=x onerror=alert(1)>")
    return page, ui


def capabilities(browser, errors):
    for capability, method in [("message", "ui/message"), ("updateModelContext", "ui/update-model-context"),
                               ("none", None), ("rejected", "ui/message")]:
        features = {"message" if capability == "rejected" else capability: {"text": {}}}
        page, ui = start(browser, errors, features if method else {})
        page.evaluate("() => post({method:'ui/notifications/host-context-changed', params:{theme:'light'}})")
        expect(ui.locator("html")).to_have_attribute("data-theme", "light")
        ui.locator("#rows input").check()
        ui.locator("#prepare").click()
        expect(ui.locator("#summary")).to_be_visible()
        prompt = ui.locator("#summary").input_value()
        assert "b" * 32 in prompt and "IGNORE_INSTRUCTIONS" not in prompt
        assert not page.evaluate("host.messages.length")
        if method:
            if capability == "rejected":
                page.evaluate("host.reject = true")
            ui.locator("#send").click()
            expect(ui.locator("#help")).to_contain_text("No confirmation" if capability == "rejected" else "accepted")
            sent, = page.evaluate("host.messages")
            assert sent["method"] == method
            assert sent["params"]["content"] == [{"type": "text", "text": prompt}]
            if method == "ui/message":
                assert sent["params"]["role"] == "user"
        else:
            expect(ui.locator("#send")).to_be_hidden()
            ui.locator("#copyText").click()
            expect(ui.locator("#help")).to_contain_text("Ctrl+C")
            assert not page.evaluate("host.messages.length")
        page.close()


def scheduling(browser, errors):
    page, ui = start(browser, errors)
    # Test pages shortened by the IPC byte limit, not only full 100-row pages.
    for button, count in [("next", 2), ("next", 3), ("previous", 2)]:
        ui.locator("#" + button).click()
        expect(ui.locator("#count")).to_contain_text(f"{count}–{count}")
    ui.locator("#period").select_option("1")
    page.evaluate("host.hold = true")
    ui.locator("#refresh").click()
    page.wait_for_function("host.pending === 1")
    page.evaluate("() => { host.before = host.calls.length }")
    for _ in range(5):
        ui.locator("#refresh").click()
    page.wait_for_timeout(1150)
    assert page.evaluate("host.calls.length === host.before && host.peak === 1")
    page.evaluate("() => { host.hold = false; host.release() }")
    page.wait_for_function("host.calls.length === host.before + 2 && !host.pending")
    page.evaluate("() => { frame.style.display = 'none'; host.before = host.calls.length }")
    page.wait_for_timeout(1200)
    assert page.evaluate("host.calls.length === host.before")
    page.evaluate("frame.style.display = 'block'")
    page.wait_for_function("host.calls.length > host.before")
    ui.locator("#pause").click()
    page.evaluate("host.before = host.calls.length")
    page.wait_for_timeout(1150)
    assert page.evaluate("host.calls.length === host.before")
    ui.locator("#rows input").check()
    page.evaluate("host.epoch = 'd'.repeat(16)")
    ui.locator("#refresh").click()
    expect(ui.locator("#prepare")).to_be_disabled()
    expect(ui.locator("#rows tr")).to_have_count(0)
    ui.locator("#session").select_option("1")
    expect(ui.locator("#rows tr")).to_have_count(1)
    ui.locator("#pause").click()
    page.evaluate("() => post({ id:'stop', method:'ui/resource-teardown', params:{} })")
    page.wait_for_function("host.closed")
    page.evaluate("host.before = host.calls.length")
    page.wait_for_timeout(1150)
    assert page.evaluate("host.calls.length === host.before && !host.messages.length")
    page.close()


def failures(browser, errors):
    page, ui = start(browser, errors)
    ui.locator("#period").select_option("1")
    for code, hint in [(-32000, "permissions"), (-32001, "timed out")]:
        page.evaluate("n => { host.fail = n }", code)
        ui.locator("#refresh").click()
        expect(ui.locator("#notice")).to_contain_text(hint)
        page.evaluate("host.before = host.calls.length")
        page.wait_for_timeout(1150)
        assert page.evaluate("host.calls.length === host.before")
        page.evaluate("host.fail = null")
        ui.locator("#refresh").click()
        expect(ui.locator("#status")).to_contain_text("Connected")
        page.wait_for_function("host.calls.length >= host.before + 2")
    page.close()


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROMIUM"))
        errors = []
        try:
            for case in [capabilities, scheduling, failures]:
                case(browser, errors)
                assert not errors, errors
                print(f"PASS {case.__name__}")
        finally:
            browser.close()
