import { App } from "@modelcontextprotocol/ext-apps"
import { createTree } from "./tree.js"

const $ = id => document.getElementById(id)
const app = new App({ name: "opclook-monitor", version: MONITOR_VERSION }, {}, {
  autoResize: false, webMcpBridge: false, strict: true
})
const labels = TRANSLATIONS
let lang = "ru"
const t = (key, ...args) => labels[lang][key].replace(/\{(\d+)\}/g, (_, i) => args[i])
const quality = { good: "Good", bad: "FilterBad", uncertain: "FilterUncertain", waiting: "Waiting" }
const state = { connected: "Connected", disconnected: "NoLink", connecting: "Connecting", recovering: "Recovering" }
const counters = ["total", ...Object.keys(quality)]
const selected = new Map()
const hostTimeout = 15000
const toolTimeout = 22000
const previousOffsets = []
let panel, current, page, inspected, textDialog, sessions = []
let offset = 0, filter = "", condition = "", sort = "key", descending = false
let generation = 0, query = 0, timer, searchTimer, handshakeTimer
let reselect = false, paused = false, blocked = false, disposed = false, onscreen = false
let running = false, refresh = false, discover = false, action
const tree = createTree({ $, t, label, call, enqueue, notice, setRefresh: () => { refresh = true } })

function label(el, key) {
  el.title = t(key)
  el.setAttribute("aria-label", t(key))
  if (el.tagName === "INPUT") el.placeholder = t(key)
}

function applyHost(ctx) {
  if (ctx?.theme) document.documentElement.dataset.theme = ctx.theme
  if (ctx?.locale) {
    const next = ctx.locale.toLowerCase().split(/[-_]/)[0]
    lang = Object.hasOwn(labels, next) ? next : "en"
  }
  document.documentElement.lang = lang
  document.querySelectorAll("[data-text]").forEach(el => { el.textContent = t(el.dataset.text) })
  document.querySelectorAll("[data-label]").forEach(el => label(el, el.dataset.label))
  for (const option of $("period").options) option.textContent = t("Seconds", option.value)
  showSessions()
  status()
  tree.render()
  render()
  if ($("dialog").open) renderDialog()
}

function notice(text = "", error = false) {
  $("notice").firstElementChild.textContent = text
  $("notice").classList.toggle("error", error)
  $("notice").hidden = !text
}
$("notice").lastElementChild.onclick = () => notice()

function status() {
  const connection = current?.state ?? "disconnected"
  document.body.classList.toggle("blocked", blocked)
  $("status").dataset.state = blocked ? "disconnected" : connection
  $("status").textContent = blocked ? t("Retry") : t(state[connection] || "NoLink")
  $("pause").setAttribute("aria-pressed", String(paused))
  label($("pause"), paused ? "Play" : "Pause")
  $("updated").textContent = paused ? t("Paused") : page?.updated || ""
  $("reload").disabled = connection !== "connected"
}

function showSessions() {
  const select = $("session")
  select.replaceChildren()
  if (!current) select.add(new Option(t("InspectSession"), ""))
  for (const entry of sessions) {
    const title = "#" + entry.session + " · " + (entry.address || entry.host)
    select.add(new Option(title, String(entry.session)))
  }
  select.disabled = !sessions.length
  select.value = current ? String(current.session) : ""
  $("protocol").textContent = current ? "OPC " + current.protocol.toUpperCase() : "OPC"
}

function switchSession(entry) {
  generation++
  current = entry
  action = null
  selected.clear()
  page = inspected = null
  offset = 0
  previousOffsets.length = 0
  condition = filter = ""
  sort = "key"
  descending = false
  $("watchSearch").value = ""
  $("treeSearch").value = ""
  $("dialog").close()
  $("summary").value = ""
  clearTimeout(searchTimer)
  tree.reset()
  showSessions()
  status()
  render()
}

async function list() {
  const result = await call("ui_sessions")
  sessions = result.sessions.filter(s => Number.isSafeInteger(s.session) && s.session > 0 && s.epoch)
  const next = current
    ? sessions.find(s => s.session === current.session && s.epoch === current.epoch)
    : sessions.find(s => s.session === result.active) ?? sessions[0]
  if ((current && !next) || reselect) {
    // Never rebind an old selection to a recycled session number after a GUI restart.
    reselect = true
    switchSession(null)
    notice(t("SessionChanged"), true)
  } else if (!current) {
    switchSession(next)
  } else {
    current = next
    showSessions()
    status()
  }
  if (!sessions.length) notice(t("Sessions"))
  else if (result.truncated) notice(t("SessionsCut", sessions.length))
}

class Failure extends Error {}

async function call(name, args = {}) {
  const version = generation
  const target = name === "ui_sessions" ? {} : { session: current.session, epoch: current.epoch }
  let result
  try {
    result = await app.callServerTool({
      name, arguments: { panel_id: panel, ...target, ...args }
    }, { timeout: toolTimeout, resetTimeoutOnProgress: false })
  } catch (error) {
    if (version !== generation || disposed) throw new Failure("cancelled")
    throw new Failure(error.code === -32001 || /timed out|timeout/i.test(error.message) ? "timeout" : "host")
  }
  if (version !== generation || disposed) throw new Failure("cancelled")
  const reply = result.structuredContent
  if (result.isError || !reply?.ok || !reply.data) throw new Failure(reply?.error || "host")
  if (reply.data.session !== undefined && reply.data.session !== current?.session) throw new Failure("session_changed")
  return reply.data
}

function failed(error) {
  const code = error instanceof Failure ? error.message : "invalid_response"
  if (code === "cancelled" || disposed) return
  const message = {
    host: "Host", gui_not_running: "Missing", busy: "Busy", session_busy: "Busy",
    operator_busy: "Busy", session_changed: "SessionChanged", session_hidden: "SessionChanged",
    session_missing: "SessionChanged", session_not_ready: "HintStale", watch_changed: "RosterChanged",
    timeout: "Timeout", invalid_panel: "Invalid", panel_expired: "Invalid"
  }[code] || "Failed"
  if (message === "SessionChanged" || message === "Missing") {
    reselect = !!current || reselect
    sessions = []
    switchSession(null)
  }
  if (message === "RosterChanged") { selected.clear(); render() }
  // Do not turn permission prompts, missing hosts or timeouts into an automatic retry loop.
  if (!["Busy", "RosterChanged", "HintStale"].includes(message)) {
    blocked = true
    action = null
    refresh = discover = false
  }
  notice(t(message) + " · " + code, true)
  status()
  inspect()
}

// One outstanding host request. Coalesce refresh intents and retain at most one manual action.
// Manual actions always target the session in which they were requested.
const visible = () => !disposed && onscreen && !document.hidden
function enqueue(operation) {
  if (!panel || disposed || !current || blocked) return
  if (action) return notice(t("Busy"), true)
  action = operation
  pump()
}

function request(full = false) {
  discover ||= full
  refresh = true
  pump()
}

function schedule() {
  clearTimeout(timer)
  if (visible() && !blocked && !paused && current && !running && !$("dialog").open) {
    timer = setTimeout(() => request(), Number($("period").value) * 1000)
  }
}

async function pump() {
  clearTimeout(timer)
  if (running || !visible() || !panel || blocked || $("dialog").open) return
  running = true
  try {
    while (visible() && !blocked && !$("dialog").open) {
      if (discover) {
        discover = false
        await list()
      } else if (action) {
        const run = action
        action = null
        await run()
      } else if (refresh && current) {
        refresh = false
        await snapshot()
      } else if (current?.state === "connected" && tree.needsRoot()) {
        await tree.loadRoot()
      } else break
    }
  } catch (error) {
    failed(error)
  } finally {
    running = false
    if (discover || action || (refresh && current)) queueMicrotask(pump)
    else schedule()
  }
}

function visibility() {
  clearTimeout(timer)
  if (!visible()) return
  if (!paused && current) refresh = true
  pump()
}
const observer = new IntersectionObserver(entries => {
  onscreen = entries.some(e => e.isIntersecting && e.intersectionRatio > 0)
  visibility()
})
observer.observe(document.body)
document.addEventListener("visibilitychange", visibility)

$("refresh").onclick = () => {
  blocked = false
  notice()
  request(true)
}
$("period").onchange = schedule
$("pause").onclick = () => {
  paused = !paused
  status()
  if (!paused) request()
  else schedule()
}
$("session").onchange = () => {
  const next = sessions.find(s => String(s.session) === $("session").value)
  reselect = false
  blocked = false
  notice()
  switchSession(next)
  request()
}
$("treeToggle").onclick = () => {
  $("browser").hidden = !$("browser").hidden
  $("treeToggle").setAttribute("aria-expanded", String(!$("browser").hidden))
  if (!$("browser").hidden) pump()
}
if (matchMedia("(max-width:685px)").matches) $("treeToggle").click()

function queryPage(start = 0) {
  offset = start
  if (!start) previousOffsets.length = 0
  query++
  $("grid").scrollTop = 0
  request()
}
$("watchSearch").oninput = () => {
  clearTimeout(searchTimer)
  searchTimer = setTimeout(() => {
    filter = $("watchSearch").value.trim()
    queryPage()
  }, 200)
}
for (const el of document.querySelectorAll("[data-quality]")) {
  el.onclick = () => {
    condition = condition === el.dataset.quality ? "" : el.dataset.quality
    queryPage()
  }
}
function order(key) {
  descending = key === sort ? !descending : false
  sort = key
  queryPage()
}
document.querySelectorAll("[data-sort]").forEach(el => { el.onclick = () => order(el.dataset.sort) })
$("sort").onchange = () => order($("sort").value)
$("direction").onclick = () => order(sort)
$("previous").onclick = () => queryPage(previousOffsets.pop() ?? Math.max(0, offset - PAGE_SIZE))
$("next").onclick = () => {
  if (page?.next == null || page.offset !== offset) return
  // The byte limit can end a page before the row count limit.
  if (previousOffsets.length >= 512) previousOffsets.shift()
  previousOffsets.push(page.offset)
  queryPage(page.next)
}

async function snapshot() {
  const version = query
  const data = await call("ui_snapshot", {
    limit: PAGE_SIZE, offset,
    ...(filter && { filter }), ...(condition && { quality: condition }),
    ...(sort !== "key" && { sort }), ...(descending && { desc: true })
  })
  if (version !== query) return
  if (offset > 0 && !data.rows.length) return queryPage()
  if (data.rows.length > PAGE_SIZE || !Array.isArray(data.columns)) throw new Failure("invalid_snapshot")
  current.state = data.state
  const rows = data.rows.map(values => {
    const row = Object.fromEntries(data.columns.map((key, i) => [key, values[i]]))
    if (typeof row.key !== "string" || !Object.hasOwn(quality, row.quality)) throw new Failure("invalid_snapshot")
    return row
  })
  page = { ...data, rows, updated: time(Date.now()) }
  for (const row of rows) {
    if (selected.has(row.key)) selected.set(row.key, row)
  }
  if (data.omitted) notice(t("Hidden"), true)
  status()
  render()
}

function time(ms, full = false) {
  if (!Number.isSafeInteger(ms)) return "—"
  const date = new Date(ms)
  if (!Number.isFinite(date.getTime())) return "—"
  const pad = (n, size = 2) => String(n).padStart(size, "0")
  const day = date.getFullYear() + "-" + pad(date.getMonth() + 1) + "-" + pad(date.getDate())
  return (full ? day + " " : "") + [date.getHours(), date.getMinutes(), date.getSeconds()]
    .map(n => pad(n)).join(":") + "." + pad(date.getMilliseconds(), 3)
}

function code(row) {
  return Number.isInteger(row.code)
    ? "0x" + row.code.toString(16).toUpperCase().padStart(current.protocol === "da" ? 4 : 8, "0")
    : "—"
}
const value = row => row.type === "datetime" ? time(row.value, true) : String(row.value ?? "—")
const type = row => row.data_type || (row.type === "unavailable" ? "—" : row.type)
function text(el, str, title = str) {
  if (el.textContent !== str) el.textContent = str
  if (el.title !== title) el.title = title
}
function element(parent, tag, content = "", cls = "") {
  const el = document.createElement(tag)
  el.textContent = content
  el.className = cls
  parent.append(el)
  return el
}

function toggle(row, additive) {
  if (selected.has(row.key) && (additive || selected.size === 1)) {
    selected.delete(row.key)
    inspected = Array.from(selected.keys()).at(-1)
  } else {
    if (!additive) selected.clear()
    if (selected.size >= MAX_SELECTION) { render(); return notice(t("Limit", MAX_SELECTION), true) }
    selected.set(row.key, row)
    inspected = row.key
  }
  render()
}
$("clear").onclick = () => {
  selected.clear()
  inspected = null
  render()
}

// Server-side windowing bounds this DOM to one page even on large sessions.
// Preserve focused controls and selection by immutable row key across polls.
function makeRow(key) {
  const tr = document.createElement("tr")
  tr.dataset.key = key
  const checkbox = element(tr.insertCell(), "input")
  checkbox.type = "checkbox"
  for (const tag of ["b", "b", "span", "span", "span"]) {
    const td = tr.insertCell()
    element(td, tag)
    element(td, "small")
  }
  tr.onclick = event => {
    const row = page?.rows.find(r => r.key === key)
    if (row) toggle(row, event.target === checkbox || event.ctrlKey || event.metaKey || event.shiftKey)
  }
  return tr
}

function drawRow(tr, row) {
  tr.setAttribute("aria-selected", String(selected.has(row.key)))
  const cells = tr.cells
  const checkbox = cells[0].firstChild
  checkbox.checked = selected.has(row.key)
  checkbox.setAttribute("aria-label", row.name || row.node || row.key)
  text(cells[1].firstChild, row.name || row.node || "—")
  text(cells[1].lastChild, row.node ?? "—")
  cells[2].firstChild.classList.toggle("long", value(row).length >= 16)
  text(cells[2].firstChild, value(row))
  text(cells[2].lastChild, type(row))
  cells[3].firstChild.className = "quality " + row.quality
  text(cells[3].firstChild, t(quality[row.quality]), row.detail || t(quality[row.quality]))
  cells[3].lastChild.className = row.stale || row.paused ? "warning" : ""
  text(cells[3].lastChild, row.stale ? t("Stale") : row.paused ? t("Paused") : code(row), code(row))
  for (const [i, ms] of [[4, row.timestamp], [5, row.received_at]]) {
    text(cells[i].firstChild, time(ms), time(ms, true))
    text(cells[i].lastChild, time(ms, true).split(" ")[0])
  }
}

function render() {
  for (const key of counters) $(key).textContent = page?.[key] ?? "—"
  document.querySelectorAll("[data-quality]").forEach(el => {
    el.setAttribute("aria-pressed", String(condition === el.dataset.quality))
  })
  document.querySelectorAll("[data-sort]").forEach(el => {
    el.parentElement.setAttribute("aria-sort", sort === el.dataset.sort ? (descending ? "descending" : "ascending") : "none")
  })
  $("sort").value = sort
  $("sort").parentElement.classList.toggle("active", sort !== "key")
  $("sort").title = $("sort").selectedOptions[0].textContent
  $("direction").textContent = descending ? "↓" : "↑"
  const body = $("rows")
  const existing = new Map(Array.from(body.rows, tr => [tr.dataset.key, tr]))
  const rows = page?.rows ?? []
  for (const [i, row] of rows.entries()) {
    const tr = existing.get(row.key) ?? makeRow(row.key)
    existing.delete(row.key)
    drawRow(tr, row)
    if (body.rows[i] !== tr) body.insertBefore(tr, body.rows[i] || null)
  }
  existing.forEach(tr => tr.remove())
  $("empty").hidden = !!rows.length
  $("empty").textContent = t(!page ? (current || !panel ? "Loading" : reselect && sessions.length ? "SessionChanged" : "Sessions") : page.total ? "NoMatch" : "Empty")
  $("previous").disabled = !page?.offset
  $("next").disabled = page?.next == null
  $("count").textContent = page ? (rows.length ? (page.offset + 1) + "–" + (page.offset + rows.length) : "0") + " / " + page.matching : ""
  inspect()
}

function inspect() {
  $("selected").textContent = t("Selected", selected.size)
  $("clear").disabled = !selected.size
  $("prepare").disabled = !selected.size || blocked
  $("copy").disabled = !page
  const box = $("inspector")
  box.replaceChildren()
  const row = selected.get(inspected)
  if (!row) {
    element(box, "b", t("InspectTag"))
    element(box, "span", t("InspectSelect"))
    return
  }
  const last = !page.rows.some(r => r.key === row.key)
  element(box, "b", [row.name, row.node, value(row) + " (" + type(row) + ")", code(row)].filter(Boolean).join("  ·  "))
  element(box, "span", (last ? t("Cached") + " · " : "") + t("Timestamp") + " " + time(row.timestamp, true)
    + "  ·  " + t("Received") + " " + time(row.received_at, true))
  const hint = row.stale ? "HintStale" : row.paused ? "HintPaused"
    : { bad: "HintBad", uncertain: "HintUncertain", waiting: "HintWaiting" }[row.quality]
  if (hint || row.detail) element(box, "span", [row.detail, hint && t(hint)].filter(Boolean).join(" · "), hint ? "issue" : "")
}

function renderDialog() {
  const { selection, summary, direct, feedback } = textDialog
  $("dialogTitle").textContent = t(selection ? "Prepare" : "Summary")
  $("send").textContent = t(direct ? "Send" : "Context")
  $("help").textContent = feedback ? t(feedback) : selection
    ? t("Paste", selection.count, Math.floor(selection.ttl_seconds / 60)) : ""
  const box = $("summary")
  const body = selection ? t("Prompt", selection.selection_id) : summary()
  if (box.value === body) return
  // Preserve select-all and any highlighted reference without moving focus.
  const { value, selectionStart: start, selectionEnd: end, selectionDirection } = box
  const part = value.slice(start, end)
  const at = part ? body.indexOf(part) : -1
  box.value = body
  if (!start && end === value.length) box.setSelectionRange(0, body.length, selectionDirection)
  else if (at >= 0) box.setSelectionRange(at, at + part.length, selectionDirection)
  else box.setSelectionRange(start, end, selectionDirection)
}

function openText({ selection, summary }) {
  const caps = app.getHostCapabilities()
  const send = $("send")
  const direct = !!caps?.message?.text
  const dialog = { selection, summary, direct }
  textDialog = dialog
  renderDialog()
  send.hidden = !selection || (!direct && !caps?.updateModelContext?.text)
  send.disabled = false
  send.onclick = send.hidden ? null : async () => {
    send.disabled = true
    try {
      // Only a local, fixed prompt and the validated opaque reference can enter the chat.
      const content = [{ type: "text", text: t("Prompt", selection.selection_id) }]
      const result = direct
        ? await app.sendMessage({ role: "user", content }, { timeout: hostTimeout })
        : await app.updateModelContext({ content }, { timeout: hostTimeout })
      if (result.isError) throw new Failure("not_accepted")
      dialog.feedback = "Sent"
    } catch {
      dialog.feedback = "SendFailed"
      if (textDialog === dialog) $("summary").select()
    }
    if (textDialog === dialog) renderDialog()
  }
  clearTimeout(timer)
  $("dialog").showModal()
  $("summary").select()
}

async function copyText() {
  const dialog = textDialog
  const box = $("summary")
  box.select()
  try {
    await navigator.clipboard.writeText(box.value)
    dialog.feedback = "Copied"
  } catch {
    // OpenCode denies clipboard write in sandbox. Keep selectable text for Ctrl+C.
    if (textDialog !== dialog) return
    box.focus()
    box.select()
    dialog.feedback = "Manual"
  }
  if (textDialog === dialog) renderDialog()
}
$("copyText").onclick = copyText
$("dismiss").onclick = () => $("dialog").close()
$("dialog").onclose = () => {
  textDialog = null
  $("summary").value = ""
  $("send").onclick = null
  if (refresh || action || discover) pump()
  else schedule()
}
$("copy").onclick = () => {
  if (!page) return
  const stats = counters.map(k => k + "=" + page[k]).join(" ")
  const heading = "OPCLook · OPC " + current.protocol.toUpperCase() + " #" + current.session + " · " + page.updated
  // Capture the data once. Only the heading above the quoted rows changes language.
  const rows = Array.from(selected.values(), row => JSON.stringify({
    node: row.node, name: row.name, value: row.value, type: type(row),
    quality: row.quality, code: code(row), stale: row.stale, paused: row.paused,
    timestamp: row.timestamp, received_at: row.received_at
  }))
  openText({ summary: () => [heading, stats, ...(rows.length ? [t("Cached"), ...rows] : [])].join("\n") })
  copyText()
}
$("prepare").onclick = () => {
  const keys = [...selected.keys()]
  if (!keys.length || keys.length > MAX_SELECTION) return
  enqueue(async () => {
    const data = await call("ui_select", { keys })
    if (typeof data.selection_id !== "string" || !/^[0-9a-f]{32}$/.test(data.selection_id) || data.count !== keys.length) throw new Failure("invalid_selection")
    openText({ selection: data })
  })
}

function dispose() {
  disposed = true
  clearTimeout(timer)
  clearTimeout(searchTimer)
  clearTimeout(handshakeTimer)
  observer.disconnect()
  document.removeEventListener("visibilitychange", visibility)
  action = panel = null
  sessions = []
  switchSession(null)
  // Give the SDK a turn to acknowledge ui/resource-teardown before detaching its listener.
  setTimeout(() => app.close(), 0)
}
app.onteardown = async () => { dispose(); return {} }
window.addEventListener("pagehide", dispose, { once: true })
app.addEventListener("hostcontextchanged", applyHost)
app.addEventListener("toolresult", result => {
  clearTimeout(handshakeTimer)
  if (disposed || panel) return
  const id = result._meta?.panel_id
  if (result.isError || typeof id !== "string" || !/^[0-9a-f]{32}$/.test(id)) return failed(new Failure("invalid_panel"))
  panel = id
  blocked = false
  notice()
  $("refresh").disabled = false
  request(true)
})
applyHost({})
async function start() {
  try {
    if (window.parent === window) throw new Failure("invalid_panel")
    await app.connect(undefined, { timeout: hostTimeout })
    applyHost(app.getHostContext())
    await app.sendSizeChanged({ height: 600 })
    if (!panel) handshakeTimer = setTimeout(() => failed(new Failure("invalid_panel")), hostTimeout)
  } catch (error) {
    failed(error instanceof Failure ? error : new Failure("host"))
  }
}
start()
