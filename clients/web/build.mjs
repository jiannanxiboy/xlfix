import { createHash } from "node:crypto"
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, resolve } from "node:path"
import { execFileSync } from "node:child_process"
import { PROTOCOL_VERSION } from "@xlfix/sdk"
import { build } from "vite"
import vue from "@vitejs/plugin-vue"
import tailwindcss from "@tailwindcss/vite"

const read = path => readFileSync(path, "utf8").replaceAll("\r\n", "\n")
const hash = (bytes, encoding = "hex") => createHash("sha256").update(bytes).digest(encoding)
// Compare the two products even between releases with identical version numbers.
// Both manifests cover the same inputs, including both entry points. No local paths
// or line-ending differences enter the digest.
function sources(dir) {
  return readdirSync(dir, {withFileTypes: true}).flatMap(entry => {
    const path = dir + "/" + entry.name
    return entry.isDirectory() ? sources(path) : [path]
  })
}
const inputs = ["build.mjs", "package.json", "package-lock.json", "tsconfig.json",
  "../../packages/sdk/package.json", "../../packages/sdk/tsconfig.json",
  ...sources("src"), ...sources("../../packages/sdk/src")]
const uiSource = hash(JSON.stringify(inputs.sort().map(path => [path, hash(read(path))])))
const { version } = JSON.parse(read("package.json"))
const desktop = process.argv[2] === "--excel"
const excel = desktop ? process.argv[4] : undefined
if (desktop && (!process.argv[3] || !excel || !/^\d+\.\d+\.\d+$/.test(excel)))
  throw Error("Expected --excel <cargo-out-dir> <version>")
const dir = desktop ? resolve(process.argv[3]) : resolve("../../dist")
const workspace = JSON.parse(execFileSync("cargo", [
  "metadata", ...(desktop ? ["--no-deps"] : ["--filter-platform", "wasm32-wasip1"]),
  "--format-version", "1", "--locked", "--manifest-path", "../../Cargo.toml"
], {encoding: "utf8"}))
const engine = workspace.packages.find(p => p.name === "xlfix-core").version
const wasm = desktop ? undefined : readFileSync("../../target/wasm32-wasip1/release/xlfix_wasm.wasm")
const sdk = JSON.parse(read("../../packages/sdk/package.json")).version
const marker = "__XLFIX_BUILD_ID__"
const result = await build({
  configFile: false,
  publicDir: false,
  resolve: { alias: { "@": resolve("src") } },
  plugins: [vue(), tailwindcss()],
  define: { "process.env.NODE_ENV": '"production"',
    __XLFIX_BUILD__: JSON.stringify({ version, sdk, engine, excel, id: marker }) },
  build: {
    target: "es2022", write: false, cssCodeSplit: false, minify: true,
    lib: { entry: desktop ? "src/desktop.ts" : "src/main.ts", formats: ["iife"], name: "xlfix" }
  }
})
const files = (Array.isArray(result) ? result : [result]).flatMap(r => r.output)
const js = files.find(f => f.type === "chunk")
const css = files.find(f => f.fileName.endsWith(".css"))
if (files.length !== 2 || !js || !css || js.imports.length || js.dynamicImports.length)
  throw Error("Expected only one self-contained script and one stylesheet")

const modules = Object.keys(js.modules).map(s => s.replaceAll("\\", "/"))
if (desktop && modules.some(s => s.endsWith("/hosts/browser.ts") || s.includes("/worker.js")))
  throw Error("Desktop UI must not bundle the Web Worker")
if (!desktop && modules.some(s => s.endsWith("/hosts/excel.ts")))
  throw Error("Browser UI must not contain the desktop bridge")

// Hash the exact inline text after escaping, including its final newline.
const template = js.code.replaceAll("\r\n", "\n").replace(/<\/script/gi, "<\\/script")
const style = css.source.toString().replaceAll("\r\n", "\n")
// A short reproducible identifier for the exact client and engine, before CSP hashing.
const buildId = hash(template + style + (wasm ? hash(wasm) : engine)).slice(0, 12)
if (!template.includes(marker)) throw Error("Missing Web build identifier")
const script = template.replaceAll(marker, buildId)
if (/<\/style/i.test(style) || /@import\s|url\(/i.test(style)) throw Error("Unexpected CSS resource")
const csp = [
  "default-src 'none'", "script-src 'sha256-" + hash(script, "base64") + "'" + (desktop ? "" : " 'wasm-unsafe-eval'"),
  "style-src 'sha256-" + hash(style, "base64") + "'", desktop ? "worker-src 'none'" : "worker-src blob:",
  "connect-src 'none'", "form-action 'none'", "base-uri 'none'", "object-src 'none'"
].join("; ")
// The desktop packager ships its Rust notices separately. The Web file travels alone.
function wasmNotices() {
  const nodes = new Map(workspace.resolve.nodes.map(n => [n.id, n]))
  const used = new Set([workspace.packages.find(p => p.name === "xlfix-wasm").id])
  for (const id of used) {
    for (const dep of nodes.get(id).deps)
      if (dep.dep_kinds.some(k => k.kind === null)) used.add(dep.pkg)
  }
  const texts = new Map()
  for (const pkg of workspace.packages.filter(p => p.source && used.has(p.id))) {
    const dir = dirname(pkg.manifest_path)
    const files = readdirSync(dir).filter(f => /^(licen[cs]e|notice|copying)([._-]|$)/i.test(f))
    if (!files.length) throw Error("Missing license for " + pkg.name)
    for (const file of files.sort()) {
      const text = read(resolve(dir, file)).trim()
      if (!texts.has(text)) texts.set(text, [])
      texts.get(text).push(pkg.name + " " + pkg.version + " / " + file)
    }
  }
  return [...texts].map(([text, packages]) => packages.join(", ") + "\n" + text).join("\n\n")
}
const notices = ["../../LICENSE", "shadcn-LICENSE.txt", ...[
  "vue/LICENSE", "reka-ui/LICENSE", "@lucide/vue/LICENSE", "@vueuse/core/LICENSE",
  "class-variance-authority/LICENSE", "clsx/license", "tailwind-merge/LICENSE.md", "tailwindcss/LICENSE"
].map(p => "node_modules/" + p)].map(p => p + "\n" + read(p)).join("\n") +
  (desktop ? "" : "\n\n" + wasmNotices())
const html = `<!doctype html>
<html lang="zh-CN"><head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="referrer" content="no-referrer">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>xlfix · Excel 工作簿修复</title>
<style>${style}</style></head>
<body><div id="app"></div>
<noscript>请启用 JavaScript 以在本机处理工作簿。</noscript>
${wasm ? '<script id="engine" type="application/octet-stream">' + wasm.toString("base64") + '</script>' : ""}
<script>${script}</script>
<!--${notices.replaceAll("--", "—")}-->
</body></html>\n`
if (desktop && Buffer.byteLength(html, "utf16le") >= 2_000_000)
  throw Error("Embedded page exceeds the WebView2 NavigateToString budget")
const file = desktop ? "desktop.html" : "xlfix-web.html"
mkdirSync(dir, {recursive: true})
const manifest = {
  file, version, engine, protocol: PROTOCOL_VERSION, sdk, build: buildId,
  ui_source_sha256: uiSource, style_sha256: hash(style),
  bytes: Buffer.byteLength(html), sha256: hash(html), wasm_sha256: wasm && hash(wasm), excel
}
writeFileSync(resolve(dir, file), html)
if (desktop) writeFileSync(resolve(dir, "WEB-NOTICES.txt"), notices)
writeFileSync(resolve(dir, desktop ? "desktop.json" : "xlfix-web.json"), JSON.stringify(manifest, null, 2) + "\n")
console.log(manifest)
