import type { ErrorCode, Execution, Goal, Stage } from "@xlfix/sdk"
import { build } from "./host"

const units = ["B", "KiB", "MiB", "GiB"]
export function size(n: number) {
  let i = 0
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++ }
  return n.toLocaleString("zh-CN", { maximumFractionDigits: 2 }) + " " + units[i]
}

export const goalNames: Record<Goal, string> = {
  recovery: "Recovery", startup: "Startup", style: "Style", runtime: "Runtime", size: "Size"
}
export const goalDescriptions: Record<Goal, string> = {
  recovery: "恢复打开", startup: "加快打开", style: "修复样式", runtime: "提升运行速度", size: "减小体积"
}
export const stages: Record<Stage, string> = {
  inspect: "正在验证文件格式和完整性", hash: "正在计算文件指纹", analyze: "正在检查工作表与引用",
  ready: "正在整理诊断结果", preview: "正在更新方案", validate: "正在核对修复方案",
  recheck: "正在复核原件", write: "正在写入副本", sync: "正在同步",
  publish: build.excel ? "正在保存副本" : "正在封装副本", done: build.excel ? "副本已保存" : "正在准备下载"
}

export function outcome(e: Execution, decisions: number) {
  if (e.size_fallback) return "优化会增大文件，已回退到原始内容。"
  if (e.status === "no_findings") return "未发现已知问题，副本与原件一致。"
  if (e.copied_original) return "本次未执行任何操作，副本与原件一致。"
  const applied = (e.partial ? "仅执行了所选的 " : "已完成 ") + decisions + " 项操作。"
  return applied + (e.repair_growth ? "为保留修复结果，副本比原件大。" : "")
}

export const errors: Record<ErrorCode | "MULTIPLE" | "EMPTY", string> = {
  MULTIPLE: "一次只能处理一个工作簿，请重新选择。",
  EMPTY: "文件内容为空，请选择其他工作簿。",
  FORMAT_MISMATCH: "扩展名与文件内容不一致，请检查实际格式。",
  UNSUPPORTED_FORMAT: "请选择 XLSX 或 Excel 97–2003 的 XLS 工作簿。",
  UNSUPPORTED_BIFF: "仅支持 Excel 97–2003 的 XLS（BIFF8）工作簿。",
  MACRO_ENABLED: "暂不支持含宏的工作簿，请选择不含宏的副本。",
  BINARY_WORKBOOK: "暂不支持 XLSB，请先在 Excel 中另存为 XLSX。",
  SIGNED: "为保护数字签名，已停止处理此工作簿。",
  ENCRYPTED: "暂不支持加密工作簿，请选择有权使用的未加密副本。",
  CORRUPT: "无法读取工作簿结构，请检查文件是否完整，或使用其他副本。",
  TOO_LARGE: "文件或修复方案过大，请拆分文件或减少勾选的操作。",
  ZIP_LIMIT: "解压量、压缩比或部件数量超出限制，已停止处理。",
  CAPACITY: build.excel ? "本机可用的暂存空间不足。" : "浏览器可用的暂存空间不足，请改用本机原生版。",
  PROTOCOL: "页面与引擎版本不兼容，请重新获取完整的 xlfix 应用。",
  SELECTION: "当前选项与工作簿不兼容，请重新选择文件。",
  INVALID_REQUEST: "无法生成此方案，请调整设置。",
  INVALID_PLAN: "处理方案已失效，请重新选择文件并诊断。",
  DUPLICATE_ACTION: "处理方案包含重复操作，请重新选择文件并诊断。",
  INVALID_STATE: "处理会话已失效，请重新选择文件。",
  BUSY: "上一项处理还没有完成，请稍后再试。",
  CANCELLED: "已取消处理，未生成副本。",
  DISPOSED: "处理会话已结束，请重新选择文件。",
  WRITE: build.excel ? "副本未能写入，请检查可用磁盘空间和目标文件夹权限。" : "无法写入副本，请重试或改用本机原生版。",
  PUBLISH: build.excel ? "副本未能保存，请确认目标文件名未被占用且目录可写。" : "无法封装副本，请重试或改用本机原生版。",
  OUTPUT_EXISTS: "输出文件已存在，请使用新的文件名。",
  CONFIRMATION_REQUIRED: "未能确认当前选择，请核对方案后再次点“生成副本”。",
  READ: "读取失败，请检查文件是否仍可访问，然后重新选择。",
  INPUT_CHANGED: "文件已更改，请重新选择并诊断。",
  RUNTIME: build.excel ? "本机引擎未能完成处理，请关闭其他占用内存的程序，重新打开窗口再试。"
    : "本机引擎无法完成处理，请关闭其他占用内存的应用，或尝试桌面版 Chrome 或 Edge。"
}
