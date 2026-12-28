// Offline development probe. Requires Node 24 and a trusted clone containing this commit.
// Only text-only successful OPCLook calls are replayed. No credentials or LLM calls.
import assert from "node:assert/strict"
import { execFileSync } from "node:child_process"
import { once } from "node:events"
import { readFileSync } from "node:fs"
import { stripTypeScriptTypes } from "node:module"
import { createInterface } from "node:readline"
import { runInNewContext } from "node:vm"

const revision = "a8fe768419b218adf18861efc1f11dd5c4de6dad"
const [, , checkout, mode] = process.argv
assert(checkout && (!mode || mode === "--jsonl"), "node scripts/check-opencode-apps.mjs <OpenCode> [--jsonl]")

// Read the audited Git objects, never the contents of the working tree. These slices
// are deliberately revision-specific. Review and re-pin before changing the host.
const files = new Map()
function source(path, first, last) {
  const pkg = path.startsWith("protocols/") ? "ai" : path === "agent" ? "schema" : "core"
  if (!files.has(path)) {
    const blob = revision + ":packages/" + pkg + "/src/" + path + ".ts"
    const text = execFileSync("git", ["--no-replace-objects", "-C", checkout, "cat-file", "blob", blob],
      { encoding: "utf8", env: { ...process.env, GIT_NO_LAZY_FETCH: "1" } })
    files.set(path, text.split("\n"))
  }
  return files.get(path).slice(first - 1, last).join("\n").replace(/^export /gm, "")
}

const compile = (ts, globals = {}) => runInNewContext(stripTypeScriptTypes(ts), globals, { timeout: 5000 })
const isRecord = x => x !== null && typeof x === "object" && !Array.isArray(x)
// Bridge the original pure functions without requiring Bun, Effect or a provider.
// Fail if a future branch needs an actual Effect or a non-text content decoder.
const sync = generator => (...args) => {
  const step = generator(...args).next()
  assert(step.done, "Unsupported asynchronous result")
  return step.value
}
const host = compile([
  source("mcp/client", 1360, 1381),
  source("tool/mcp", 284, 292),
  "function executeMcp(result, tool, view) { const content = result.content",
  source("tool/mcp", 138, 171),
  "}",
  source("tool/runtime", 448, 461),
  source("codemode/tool", 1431, 1443),
  source("codemode/tool", 1567, 1591),
  source("codemode/tool", 1626, 1629),
  source("session/runner/to-llm-message", 219, 250),
  source("protocols/shared", 352, 362),
  "const ProviderShared = {toolResultText}",
  source("protocols/openai-chat", 621, 651),
  source("protocols/openai-chat", 657, 661),
  source("protocols/open-responses", 609, 620),
  ";({toCallToolResult,appView,executeMcp,normalizeContent,resultValue,formatResult,toolResult,lowerToolMessages,lowerToolResultOutput})"
].join("\n"), {
  isRecord,
  Effect: { fnUntraced: sync },
  ToolResultPart: { make: part => part },
  Option: { getOrElse: (parse, fallback) => { try { return parse() } catch { return fallback() } } },
  decodeJson: text => () => JSON.parse(text),
})

function wireText(name, result) {
  const content = host.normalizeContent(result.content, result.output)
  const state = { status: "completed", content, metadata: result.metadata }
  const part = host.toolResult({ id: "call_1", name, state })
  assert.equal(part.result.type, "text")
  const chat = host.lowerToolMessages({ content: [part] }, {}).messages[0]
  assert.equal(chat.role, "tool")
  assert.equal(chat.content, host.lowerToolResultOutput(part, {}, {}))
  return chat.content
}

const uri = "ui://opclook/monitor"
const internal = new Set(["ui_sessions", "ui_browse", "ui_watch", "ui_snapshot", "ui_select"])
function project(record) {
  const { name, result } = record
  assert.equal(typeof name, "string")
  assert(result && !result.isError && Array.isArray(result.content), "Expected successful CallToolResult")
  assert(result.content.length <= 1 && result.content.every(p => p.type === "text" && typeof p.text === "string"))
  // The host's appCall route has no model tool result. The ui_* branch is a routing assumption.
  if (internal.has(name)) return { plain: null, code: null, apps: null }
  const tool = { name, server: "opclook", outputSchema: record.outputSchema }
  const view = name === "open_monitor" ? uri : undefined
  const executed = host.executeMcp(host.toCallToolResult(result), tool, view)
  const plain = wireText("opclook_" + name, executed)
  const value = Object.hasOwn(record, "returned") ? record.returned : host.resultValue(executed)
  const content = host.formatResult({ ok: true, value, logs: record.logs }, [])
  const code = wireText("execute", { content, metadata: { toolCalls: [{ metadata: executed.metadata }] } })
  return { plain, code, apps: view || name === "get_selection" ? code : null }
}

function selfTest() {
  const path = new URL("../examples/opencode.jsonc", import.meta.url)
  const config = JSON.parse(readFileSync(path, "utf8"))
  const windows = { process: { platform: "win32" } }
  const match = compile(source("util/wildcard", 3, 20) + "\nmatch", windows)
  const evaluate = compile([
    source("permission/policy", 9, 43), source("permission/policy", 65, 70),
    source("permission/policy", 84, 89), source("permission/policy", 128, 163), "evaluate",
  ].join("\n"), { ...windows, Wildcard: { match } })
  const policy = { _tag: "rules", rules: config.permissions }
  const action = "opencode_read_mcp_resource"
  assert.equal(evaluate(policy, action, "opclook:" + uri).effect, "deny")
  assert.equal(evaluate(policy, action, "other:" + uri).effect, "ask")
  assert.equal(evaluate(policy, action, "opclook:docs://opclook/manual").effect, "ask")
  assert.equal(evaluate(policy, "opclook_ui_snapshot", "*").effect, "ask")
  // Config rules are appended to defaults by config/plugin/agent.ts. Distinguish
  // an unmatched standalone rule (ask) from the default agent's effective allow.
  const defaults = compile("({" + source("agent", 55, 60) + "}).permissions")
  const effective = { _tag: "rules", rules: [...defaults, ...policy.rules] }
  assert.equal(evaluate(effective, action, "opclook:" + uri).effect, "deny")
  assert.equal(evaluate(effective, action, "other:" + uri).effect, "allow")
  for (const name of internal) assert.equal(evaluate(effective, "opclook_" + name, "*").effect, "allow")
  const substitute = compile(source("config/variable", 27, 41) + "\nsubstituteEnv", {
    parse: (text, errors) => { try { JSON.parse(text) } catch { errors.push("invalid") } },
  })
  const base = "C:\\Users\\Пётр Иванов\\AppData\\Local"
  const parsed = JSON.parse(substitute(JSON.stringify(config), { LOCALAPPDATA: base }))
  const server = parsed.mcp.servers.opclook
  assert.deepEqual(server.command, [base + "\\Programs\\OPCLook\\opclook-cli.exe", "mcp"])
  assert(parsed.experimental.mcp_apps && server.codemode && server.protocol === "legacy")
  assert(!host.appView({ _meta: { ui: { visibility: ["app"] } } }).visibility.includes("model"))
  assert(!host.appView({ _meta: { ui: { visibility: ["model"] } } }).visibility.includes("app"))
  const data = { ok: true, data: { rows: [{ value: "18446744073709551615" }] } }
  const result = { content: [{ type: "text", text: "ok" }], structuredContent: data, _meta: { secret: "hidden" } }
  const query = { name: "inspect", result }
  assert.deepEqual(project(query), { plain: "ok", code: JSON.stringify(data), apps: null })
  assert.equal(project({ ...query, result: { ...result, content: [] } }).plain, JSON.stringify(data))
  assert.equal(project({ ...query, returned: 1 }).code, "1")
  assert.match(project({ ...query, returned: 1, logs: ["leak"] }).code, /leak/)
  assert.equal(project({ name: "open_monitor", result }).apps, JSON.stringify(data))
  assert.equal(project({ name: "ui_snapshot", result }).apps, null)
  console.log("PASS OpenCode " + revision + " – Windows path, permission scope, visibility, Chat / Responses text")
}

if (mode === "--jsonl") {
  for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    const output = project(JSON.parse(line))
    if (!process.stdout.write(JSON.stringify(output) + "\n")) await once(process.stdout, "drain")
  }
} else selfTest()
