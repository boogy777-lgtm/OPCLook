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
const host = { calls: [], tree: [], messages: [], pending: 0, peak: 0, epoch: "a".repeat(16) }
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
    if (name === "ui_browse") host.tree.push([name, args.offset])
    if (name === "ui_watch") host.tree.push([name, args.folder ?? args.nodes])
    host.peak = Math.max(host.peak, ++host.pending)
    const respond = () => {
      --host.pending
      if (host.fail) return post({ id, error: { code: host.fail, message: "injected" } })
      const data = {
        ui_sessions: { truncated: host.truncated, sessions: Array.from({length: host.truncated ? 2 : 1},
          (_, i) => ({ session: i + 1, epoch: host.epoch, protocol: "ua", state: "connected" })) },
        ui_snapshot: { session: 1, state: "connected", total: 3, matching: 3, good: 3,
          bad: 0, uncertain: 0, waiting: 0, columns, rows: [row], offset: args.offset,
          next: args.offset < 2 ? args.offset + 1 : null },
        ui_browse: args.offset === 0
          ? { rows: [["ns=2;s=A", "Unit A", "branch", true], ["ns=2;s=P", "PT101", "item", false]], next: 2 }
          : { rows: [["ns=2;s=T", "TT101", "item", false]], next: null },
        ui_watch: { added: 1 },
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


def start(browser, errors, caps=None, *, width=420, height=600):
    page = browser.new_page(viewport={"width": width, "height": height})
    page.set_default_timeout(15000)
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.on("request", lambda request: errors.append(request.url))
    page.set_content(HOST)
    page.evaluate("([html, caps]) => { host.caps = caps; frame.srcdoc = html }", [HTML, caps or {}])
    ui = page.frame_locator("iframe")
    expect(ui.locator("#rows")).to_contain_text("18446744073709551615")
    expect(ui.locator("#rows img")).to_have_count(0)
    expect(ui.locator("#rows")).to_contain_text("<img src=x onerror=alert(1)>")
    return page, ui


def tree_paging(browser, errors):
    for key in ["Enter", "Space"]:
        page, ui = start(browser, errors, width=1280, height=720)
        tree = ui.get_by_role("tree")
        more = tree.get_by_role("button", name="Show more")
        more.focus()
        page.keyboard.press(key)
        page.wait_for_function("host.tree.length >= 2 && !host.pending")
        assert page.evaluate("host.tree") == [["ui_browse", 0], ["ui_browse", 2]], page.evaluate("host.tree")
        expect(tree).to_contain_text("TT101")
        expect(tree).to_be_focused()
        tree.press("Enter")
        tree.press("ArrowDown")
        tree.press("Enter")
        page.wait_for_function("host.tree.length >= 4")
        assert page.evaluate("host.tree.slice(2)") == [["ui_watch", "ns=2;s=A"], ["ui_watch", ["ns=2;s=P"]]]
        page.close()


def tree_labels(browser, errors):
    page, ui = start(browser, errors, width=1280, height=720)
    tree = ui.get_by_role("tree")
    add = ui.locator("#add")
    for lang, folder, tag in [
        ("ru", "Добавить теги из папки и всех её подпапок", "Добавить в Watch"),
        ("en", "Add folder recursively", "Add to Watch"),
        ("zh", "递归添加文件夹", "添加到 Watch"),
    ]:
        change_language(page, ui, lang)
        tree.press("Home")
        expect(add).to_have_attribute("title", folder)
        expect(add).to_have_accessible_name(folder)
        tree.press("ArrowDown")
        expect(add).to_have_attribute("title", tag)
        expect(add).to_have_accessible_name(tag)
    page.close()


def change_language(page, ui, lang):
    page.evaluate("""locale => post({method:'ui/notifications/host-context-changed', params:{locale}})""", lang)
    expect(ui.locator("html")).to_have_attribute("lang", lang)


def analysis_language(browser, errors):
    page, ui = start(browser, errors, {"message": {"text": {}}}, width=1280, height=720)
    change_language(page, ui, "ru")
    ui.locator("#rows input").check()
    ui.locator("#prepare").click()
    summary = ui.locator("#summary")
    expect(summary).to_be_focused()
    for lang, title, prompt, hint, send in [
        ("ru", "Подготовить для анализа", "Вызови", "Срок действия", "Отправить в чат"),
        ("en", "Prepare for analysis", "Call OPCLook", "valid for", "Send to chat"),
        ("zh", "准备分析", "调用", "有效期", "发送到聊天"),
    ]:
        change_language(page, ui, lang)
        expect(ui.locator("#dialogTitle")).to_have_text(title)
        expect(summary).to_have_accessible_name(title)
        expect(summary).to_have_accessible_description(ui.locator("#help").inner_text())
        expect(ui.locator("#help")).to_contain_text(hint)
        expect(ui.locator("#send")).to_have_text(send)
        expect(summary).to_be_focused()
        assert summary.evaluate("el => el.selectionStart === 0 && el.selectionEnd === el.value.length")
        assert summary.input_value().startswith(prompt) and "selection_id=" + "b" * 32 in summary.input_value()
        expect(ui.locator("#rows input")).to_be_checked()
    assert page.evaluate("host.calls.filter(x => x === 'ui_select').length") == 1
    expected = summary.input_value()
    ui.locator("#send").click()
    expect(ui.locator("#help")).to_contain_text("主机已接受")
    assert page.evaluate("host.messages[0].params.content[0].text") == expected
    summary.evaluate("""el => {
        const start = el.value.indexOf("b".repeat(32))
        el.setSelectionRange(start, start + 32)
    }""")
    ui.locator("#copyText").focus()
    change_language(page, ui, "en")
    expect(ui.locator("#copyText")).to_be_focused()
    assert summary.evaluate("el => el.value.slice(el.selectionStart, el.selectionEnd)") == "b" * 32
    expect(ui.locator("#help")).to_contain_text("accepted")
    expect(ui.locator("#send")).to_be_disabled()
    page.keyboard.press("Escape")
    expect(ui.locator("#prepare")).to_be_focused()
    ui.locator("#copy").click()
    expect(ui.locator("#help")).to_contain_text("Ctrl+C")
    change_language(page, ui, "zh")
    expect(summary).to_have_accessible_name("摘要")
    expect(ui.locator("#help")).to_contain_text("已选择文本")
    assert "上次查看时的所选信号" in summary.input_value()
    expect(ui.locator("#send")).to_be_hidden()
    page.close()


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


def session_count(browser, errors):
    page, ui = start(browser, errors)
    page.evaluate("host.truncated = true")
    ui.locator("#refresh").click()
    expect(ui.locator("#notice")).to_contain_text("Showing the first 2 sessions.")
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
            for case in [tree_paging, tree_labels, analysis_language, capabilities, session_count, scheduling, failures]:
                case(browser, errors)
                assert not errors, errors
                print(f"PASS {case.__name__}")
        finally:
            browser.close()
