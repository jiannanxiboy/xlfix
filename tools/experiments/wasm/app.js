"use strict";
const $ = id => document.getElementById(id);
const workerURL = URL.createObjectURL(new Blob([__WORKER_SOURCE__], {type: "text/javascript"}));
const MiB = 1 << 20;
const size = n => n < 1024 ? n + " B" : n >= MiB ? (n / MiB).toFixed(2) + " MiB" : (n / 1024).toFixed(1) + " KiB";
const scope = () => $("optimize").checked ? "optimize" : "repair";
let file, session, report, url, scanned, state;
const errors = {
  FORMAT_MISMATCH: "文件扩展名与内容不一致。请核实原件的实际格式。",
  CORRUPT: "容器或内容损坏，无法可靠读取。请使用其他副本。",
  SIGNED: "文件包含数字签名。为保留原签名，已停止处理。",
  ENCRYPTED: "当前不支持加密工作簿。请选择有权使用的未加密副本。",
  MACRO_ENABLED: "当前不支持含宏的工作簿。",
  BINARY_WORKBOOK: "当前不支持 XLSB 工作簿。",
  INPUT_CHANGED: "原件已更改，请重新选择并诊断。",
  UNSUPPORTED_BIFF: "仅支持 BIFF8 格式的 XLS。",
  UNSUPPORTED_FORMAT: "请选择 XLSX 或 BIFF8 XLS 工作簿。",
  ZIP_LIMIT: "文件中的部件数量、解压量或压缩比超出限制。",
  PROTOCOL: "客户端与引擎版本不兼容，请重新加载完整页面。",
  CONFIRMATION_REQUIRED: "存在需要确认的有损动作，请重新核对计划。",
  FORMAT: "请选择格式与扩展名一致的 XLSX 或 BIFF8 XLS 文件。",
  TOO_LARGE: "文件超过验证版的 128 MiB 上限，请使用原生版处理。",
  READ: "读取失败，文件可能已移动或发生变化。请重新选择。",
  CAPACITY: "临时存储空间不足，已中止处理并丢弃未完成的副本。",
  TRAP: "引擎中止，可能超出内存上限。请改用原生版。",
  RUNTIME: "浏览器无法运行此任务，请尝试桌面版 Chromium 或 Edge。",
  ENGINE: "处理失败。请检查文件格式、加密状态及文件是否已更改。"
};
function update(value) {
  state = value;
  document.body.dataset.state = state;
  const busy = ["scanning", "writing"].includes(state);
  $("action").hidden = busy || state === "done";
  $("action").disabled = !file || (state === "preview" && !$("risk").hidden && !$("confirm").checked);
  $("action").textContent = state === "preview" ? (report[scope()].actions.length ? "确认并生成副本" : "生成原样副本") : "开始诊断";
  $("download").hidden = state !== "done";
  $("cancel").hidden = $("track").hidden = !busy;
  $("clear").hidden = busy;
  $("status").hidden = state === "ready";
  $("file").disabled = busy;
  $("repair").disabled = $("optimize").disabled = busy || state === "done";
  $("codec").disabled = busy || state === "done" || /\.xls$/i.test(file?.name || "");
  $("drop").classList.toggle("locked", busy);
}
function stop() {
  session?.dispose();
  session = null;
  report = null;
  if (url) URL.revokeObjectURL(url);
  url = null;
  $("download").removeAttribute("href");
  $("findings").replaceChildren();
  $("metrics").textContent = "";
  $("confirm").checked = false;
  $("risk").hidden = true;
}
function status(title, details) {
  $("title").textContent = title;
  $("details").textContent = details;
}
function fail(code) {
  stop();
  status("未生成副本", errors[code] || errors.RUNTIME);
  update("error");
}
function choose(next) {
  stop();
  file = next;
  $("filename").textContent = file?.name || "拖放工作簿到这里";
  $("filesize").textContent = file ? size(file.size) : "XLSX 或 XLS（BIFF8） · 最大 128 MiB";
  $("choose").textContent = file ? "更换文件" : "选择文件";
  $("file").value = "";
  update("ready");
  if (file && /\.xlsm$/i.test(file.name)) fail("MACRO_ENABLED");
  else if (file && /\.xlsb$/i.test(file.name)) fail("BINARY_WORKBOOK");
  else if (file && (!file.size || !/\.xlsx?$/i.test(file.name))) fail("FORMAT");
  // Keep the original lab's 128 MiB test envelope even with newer SDKs.
  else if (file?.size > Math.min(128 * MiB, capabilities().inputBytes)) fail("TOO_LARGE");
  if (state === "error") {
    file = null;
    update("error");
  }
}
function displayActions(actions) {
  const list = $("findings");
  list.replaceChildren();
  for (const a of actions) {
    const row = document.createElement("div");
    const label = document.createElement("strong");
    label.textContent = (a.requires_confirmation ? "需确认 · " : "") + a.object + "  ·  " + a.count.toLocaleString("zh-CN") + " 处";
    const text = document.createElement("p");
    text.textContent = a.effect;
    row.append(label, text);
    list.append(row);
  }
}
function metrics(s) {
  $("metrics").textContent = "耗时 " + ((scanned + s.ms) / 1000).toFixed(2) +
    " 秒　·　WASM 内存 " + size(s.wasmBytes) + "　·　临时页峰值 " + size(s.stagingPeak);
}
function preview() {
  const actions = report[scope()].actions;
  status(actions.length ? "待确认的处理计划" : "未发现适用的已知问题",
         actions.length ? "共 " + actions.length + " 项操作，请先核对影响范围。" : "如需生成副本，将逐字节复制原件。诊断无法覆盖所有故障。");
  displayActions(actions);
  $("risk").hidden = !actions.some(a => a.requires_confirmation);
  $("confirm").checked = false;
  update("preview");
}
function describe() {
  $("description").textContent = scope() === "repair" ?
    "修复已知的打开故障，补齐缺失的常规样式。" :
    "在修复基础上清理冗余的空白样式和外链缓存，部分格式可能改变。";
  if (state === "preview") preview();
}
function progress(m) {
  const label = {hash: "计算文件指纹", recheck: "复核原件", write: "写入副本", copy: "复制数据", seal: "封装工作簿"};
  $("details").textContent = label[m.stage] || (state === "scanning" ? "检查工作表与引用" : "正在应用已选操作");
  metrics(m.stats);
}
function analyzed(m) {
  report = m.data;
  metrics(m.stats);
  scanned = m.stats.ms;
  preview();
}
function completed(m) {
  session = null;
  const r = m.data;
  metrics(m.stats);
  $("risk").hidden = true;
  displayActions(r.applied.actions);
  const note = r.status === "no_findings" ? "未发现适用的已知问题，已按原样复制。"
    : r.status === "not_executed" ? "未执行任何动作，已按原样复制。"
    : r.partial ? "已执行所选的部分动作。"
    : r.size_fallback ? "纯优化会增大文件，已回退到原件。"
    : r.output_bytes > r.input_bytes ? "修复后文件略有增大，已保留修复。"
    : r.applied.actions.length ? "已应用 " + r.applied.actions.length + " 项操作。" : "已按原样复制。";
  status("副本已就绪", note + "  " + size(r.input_bytes) + " → " + size(r.output_bytes));
  url = URL.createObjectURL(m.blob);
  $("download").href = url;
  $("download").download = file.name.replace(/\.xlsx?$/i, "") + "-" + scope() + "." + report.report.format;
  update("done");
  report = null;
}
async function run(task, done) {
  const active = session;
  try {
    const result = await task;
    if (session === active) done(result);
  } catch (error) {
    if (session === active) fail(error.code);
  }
}
$("file").onchange = e => { if (e.target.files.length) choose(e.target.files[0]); };
$("repair").onchange = $("optimize").onchange = describe;
$("codec").onchange = () => choose(file);
$("confirm").onchange = () => update("preview");
$("clear").onclick = () => choose(null);
$("cancel").onclick = () => {
  session?.cancel();
  stop();
  status("已取消", "已释放本次任务，没有生成副本。");
  update("cancelled");
};
$("action").onclick = () => {
  if (state === "preview") {
    if (!$("risk").hidden && !$("confirm").checked) return;
    status("正在生成副本", "复核原件");
    $("risk").hidden = true;
    update("writing");
    const plan = report[scope()];
    const confirmations = $("confirm").checked
      ? plan.actions.filter(a => a.requires_confirmation).map(a => a.id) : [];
    run(session.execute(plan, confirmations), completed);
    return;
  }
  if (!file) return;
  scanned = 0;
  update("scanning");
  status("正在诊断", "启动离线引擎");
  try {
    session = openSession({
      createWorker: () => new Worker(workerURL),
      encoded: "__WASM__",
      onProgress: progress,
      experimentalFast: $("codec").value === "fast"
    });
    run(session.analyze(file), analyzed);
  } catch { fail("RUNTIME"); }
};
for (const name of ["dragover", "drop"]) {
  window.addEventListener(name, e => {
    e.preventDefault();
    if (name === "drop" && !$("file").disabled && e.dataTransfer.files.length)
      choose(e.dataTransfer.files[0]);
  });
}
window.addEventListener("pagehide", () => { stop(); URL.revokeObjectURL(workerURL); });
choose(null);
describe();
