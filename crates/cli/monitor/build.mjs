// Dev-only build. Cargo embeds the checked-in artifact; OPCLook needs no JS runtime.
import { readFileSync, writeFileSync, existsSync } from "node:fs"
import { createHash } from "node:crypto"
import { build } from "esbuild"

const read = file => readFileSync(file, "utf8").replaceAll("\r\n", "\n")

// Keep opclook-locale and the GUI contract out of the CLI runtime dependency graph.
// Reuse the same exhaustive dictionaries as Rune. Refuse missing or nonliteral entries.
const source = read("../../locale/src/lib.rs")
const common = "Connected Connecting NoLink Refresh RefreshBranch InspectSession InspectSelect InspectTag AddWatchCtx ExpandCollapse ClearSelection ColType ColValue ColQuality Close Copied SelectedLabel FilterAll FilterIssues FilterBad FilterUncertain NoData MenuSignals".split(" ")
const keys = [...common, ...Array.from(source.matchAll(/^    (Live\w+),$/gm), m => m[1])]
const translations = {}
for (const lang of ["ru", "en", "zh"]) {
  const section = source.split("fn " + lang + "(key: Tr)")[1]?.split("\n}")[0] ?? ""
  const table = new Map(Array.from(section.matchAll(/^\s*(\w+)\s*=>\s*\{?\s*("(?:\\.|[^"\\])*")/gm), m => [m[1], JSON.parse(m[2])]))
  translations[lang] = Object.fromEntries(keys.map(key => {
    if (!table.get(key)) throw Error("Missing " + lang + " translation for " + key)
    return [key.replace(/^Live/, ""), table.get(key)]
  }))
}
// The checked-in panel must use the same bounds as the validator and MCP schemas.
const control = read("../../control/src/lib.rs")
function bound(name) {
  const match = control.match(new RegExp(`^pub const ${name}: (?:usize|u16|u32) = ([\\d_]+);$`, "m"))
  const value = Number(match?.[1].replaceAll("_", ""))
  if (!Number.isSafeInteger(value) || value <= 0) throw Error("Invalid control limit: " + name)
  return value
}
const result = await build({
  entryPoints: ["app.js"], bundle: true, minify: true, write: false,
  platform: "browser", target: "es2022", metafile: true, charset: "utf8",
  // The SDK's debug stream includes full RPC payloads. Keep telemetry out of logs.
  drop: ["console"], define: {
    TRANSLATIONS: JSON.stringify(translations),
    MONITOR_VERSION: JSON.stringify(JSON.parse(read("package.json")).version),
    DEFAULT_TIMEOUT_MS: String(bound("DEFAULT_TIMEOUT_MS")),
    PAGE_SIZE: String(bound("MAX_LIMIT")),
    MAX_SELECTION: String(bound("MAX_SELECTION"))
  }
})

// Include license notices in the offline document, only for code in the emitted bundle.
const packages = new Set()
for (const path of Object.keys(Object.values(result.metafile.outputs)[0].inputs)) {
  const name = path.match(/^node_modules\/((?:@[^/]+\/)?[^/]+)\//)?.[1]
  if (name) packages.add(name)
}
const licenses = new Map()
for (const name of [...packages].sort()) {
  const base = "node_modules/" + name + "/"
  const pkg = JSON.parse(read(base + "package.json"))
  const license = ["LICENSE", "LICENSE.md", "license"].find(file => existsSync(base + file))
  if (!license) throw Error("Missing license for " + name)
  const notice = read(base + license).trim() + (existsSync(base + "NOTICE") ? "\n" + read(base + "NOTICE") : "")
  licenses.set(notice, [...(licenses.get(notice) ?? []), name + " " + pkg.version])
}
const script = result.outputFiles[0].text
const hash = createHash("sha256").update(script).digest("base64")
const notices = [...licenses].map(([text, names]) => names.join(", ") + "\n" + text).join("\n\n")
if (/<\/script/i.test(script + notices)) throw Error("Inline script boundary")
const html = read("template.html")
  .replace("{{HASH}}", hash)
  // Keep the entire search term inside the IPC budget even with four-byte UTF-8.
  .replace("{{FILTER_LENGTH}}", String(Math.floor(bound("MAX_FILTER_BYTES") / 4)))
  .replace("{{CSS}}", () => read("styles.css"))
  .replace("{{LICENSES}}", () => notices)
  .replace("{{BUNDLE}}", () => script)
if (process.argv.includes("--check")) {
  if (read("index.html") !== html) throw Error("Stale monitor. Run npm run build.")
} else {
  writeFileSync("index.html", html)
}
