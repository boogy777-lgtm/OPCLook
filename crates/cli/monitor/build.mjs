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
const result = await build({
  entryPoints: ["app.js"], bundle: true, minify: true, write: false,
  platform: "browser", target: "es2022", metafile: true, charset: "utf8",
  // The SDK's debug stream includes full RPC payloads. Keep telemetry out of logs.
  drop: ["console"], define: { TRANSLATIONS: JSON.stringify(translations) }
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
  .replace("{{CSS}}", () => read("styles.css"))
  .replace("{{LICENSES}}", () => notices)
  .replace("{{BUNDLE}}", () => script)
if (process.argv.includes("--check")) {
  if (read("index.html") !== html) throw Error("Stale monitor. Run npm run build.")
} else {
  writeFileSync("index.html", html)
}
