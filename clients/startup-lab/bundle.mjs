// Bundle the real, locally checked-out Vue application. Keep all lab changes here.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs"
import { createRequire } from "node:module"
import { createHash } from "node:crypto"
import { fileURLToPath, pathToFileURL } from "node:url"
import { resolve } from "node:path"
const lab = fileURLToPath(new URL(".", import.meta.url))
const web = resolve(lab, "../web")
const fromWeb = createRequire(resolve(web, "package.json"))
const load = name => import(pathToFileURL(fromWeb.resolve(name)).href)
const { build } = await load("vite")
const { default: vue } = await load("@vitejs/plugin-vue")
const { default: tailwindcss } = await load("@tailwindcss/vite")
const version = fromWeb("./package.json").version
const out = resolve(lab, "out")
mkdirSync(out, { recursive: true })

// Replace only the host binding and copy that would promise unsupported features.
// A stale hook is a build error, never silently ship the browser engine.
function replace(source, marker, value) {
  const result = source.replace(marker, value)
  if (result === source) throw Error("Web template changed: " + marker)
  return result
}
const desktop = {
  name: "read-only-lab",
  enforce: "pre",
  transform(code, id) {
    id = id.replaceAll("\\", "/")
    if (id.endsWith("/src/App.vue")) {
      code = replace(code, 'from "./job"', 'from "lab-adapter"')
      code = replace(code, 'picker.value?.click()', 'window.chrome.webview.postMessage("open")')
      code = replace(code, '或将工作簿拖到这里', '只读诊断演示')
      code = replace(code, /<h3><BookOpen\/>如何处理工作簿[\s\S]*?可离线使用<\/div>/,
        '<h3><BookOpen/>启动性能演示</h3><p>点击“选择文件”打开可信的本地工作簿。' +
        '使用与插件相同的 Rust 引擎，只读诊断和预览方案。可展开明细、试选项目，点左上角返回。</p>' +
        '<p>本演示不写文件，未接入性能报告、细分日志、拖放或 Excel 当前工作簿。</p>' +
        '<div class="muted text-xs mt-6">xlfix · Vue {{ version }} · WebView2</div>')
      return replace(code, 'window.addEventListener("dragover", drag)', '/* Host blocks external drops. */')
    }
    if (id.endsWith("/components/Review.vue")) {
      return replace(code, /<div class="review-footer">[\s\S]*?<\/div>/,
        '<div class="review-footer"><p class="muted">只读演示，未对文件做任何修改</p>' +
        '<Button id="back" variant="outline" @click="job.reset()">选择其他文件</Button></div>')
    }
  }
}
const result = await build({
  configFile: false, root: web, publicDir: false,
  resolve: { alias: { "@": resolve(web, "src"), "lab-adapter": resolve(lab, "native.ts") }, dedupe: ["vue"] },
  plugins: [desktop, vue(), tailwindcss()],
  define: { "process.env.NODE_ENV": '"production"', __WEB_VERSION__: JSON.stringify(version) },
  build: { write: false, target: "es2022", cssCodeSplit: false, minify: true,
    lib: { entry: resolve(web, "src/main.ts"), formats: ["iife"], name: "xlfix" } }
})
const outputs = (Array.isArray(result) ? result : [result]).flatMap(r => r.output)
const chunk = outputs.find(c => c.type === "chunk")
const css = outputs.find(c => c.fileName.endsWith(".css"))
if (outputs.length !== 2 || !css || !chunk || !Object.keys(chunk.modules).some(p => p.endsWith("native.ts"))
    || Object.keys(chunk.modules).some(p => p.endsWith("/job.ts") || p.includes("worker.js")))
  throw Error("Unexpected UI bundle: " + JSON.stringify([outputs.map(o=>o.fileName), Object.keys(chunk.modules).filter(p => /worker|native|job\.ts/.test(p))]))
const js = chunk.code.replaceAll("\r\n", "\n").replace(/<\/script/gi, "<\\/script")
const styles = css.source.toString().replaceAll("\r\n", "\n") +
  '\nhtml[data-boot] .nav nav { visibility:hidden } html[data-boot] * { transition:none!important }'
const hash = s => "'sha256-" + createHash("sha256").update(s).digest("base64") + "'"
const csp = ["default-src 'none'", "script-src " + hash(js), "style-src " + hash(styles),
  "connect-src 'none'", "base-uri 'none'", "form-action 'none'", "object-src 'none'"].join("; ")
const html = '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">' +
  '<meta http-equiv="Content-Security-Policy" content="' + csp + '">' +
  '<meta name="viewport" content="width=device-width,initial-scale=1"><style>' + styles + '</style>' +
  '</head><body><div id="app"></div><script>' + js + '</script></body></html>'
if (Buffer.byteLength(html, "utf16le") >= 2_000_000) throw Error("Page too large for NavigateToString")
writeFileSync(resolve(out, "app.html"), html)
const licenses = [resolve(web, "shadcn-LICENSE.txt"), ...[
  "vue/LICENSE", "reka-ui/LICENSE", "@lucide/vue/LICENSE", "@vueuse/core/LICENSE",
  "class-variance-authority/LICENSE", "clsx/license", "tailwind-merge/LICENSE.md", "tailwindcss/LICENSE"
].map(name => resolve(web, "node_modules", name))]
writeFileSync(resolve(out, "WEB-LICENSES.txt"), licenses.map(name =>
  name.slice(web.length + 1) + "\n" + readFileSync(name, "utf8")).join("\n\n"))
console.log("Local Vue " + version + ", " + Buffer.byteLength(html) + " bytes, native bridge")
