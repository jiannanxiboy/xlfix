import { groupActions } from "@xlfix/sdk"
import type { Action, ActionGroup, Display, Goal, Rule } from "@xlfix/sdk"

type Copy = [title: string, unit: string, impact: string, note?: string]
const copy: Record<string, Copy> = {
  "name-ref": ["修复名称引用", "个名称", "保留名称，将损坏的引用标记为 #REF!。", "在名称管理器中核对需要重新指定的地址。"],
  formula: ["修复公式写法", "个公式", "移除开头多余的等号。", "核对修复后的计算结果。"],
  copies: ["修正打印份数", "处打印设置", "将异常的打印份数从 0 改为 1。"],
  "link-title": ["修复外链中的表名", "个表名", "缩短缓存中过长的表名，保留外链。", "核对外部引用。"],
  control: ["移除异常控件", "个控件", "移除工作表中损坏的占位控件。", "副本中将无法使用\n这些控件及其交互功能。"],
  "query-range": ["修复查询区域", "个区域", "根据查询字段恢复缺失的局部名称。", "核对查询结果的范围。"],
  "sst-runs": ["修复文本格式", "处字体记录", "整理重复的字体区段，保留原有文字。", "核对富文本格式。"],
  "rebuild-biff": ["重建 XLS 工作簿", "条损坏的格式记录", "将可恢复的数据和公式写入新工作簿。", "副本将使用默认格式，\n无法保留名称、外链和部分对象。"],
  normal: ["补齐常规样式", "个样式", "恢复内置常规样式，保留自定义样式。"],
  "dead-names": ["删除失效名称", "个名称", "从名称管理器中移除引用已失效的名称。", "其他工作簿或手动导航\n可能仍在使用这些名称。"],
  "unused-names": ["删除未发现引用的名称", "个名称", "清理当前工作簿中未找到引用的定义名称。", "删除后可能影响加载项、\n动态引用或手动导航。"],
  "compact-links": ["精简外链缓存", "条空记录", "清理空记录，保留外链。", "如果使用动态引用，请核对副本中的计算结果。"],
  "normal-view": ["切换至普通视图", "处视图设置", "退出非活动工作表的分页预览。返回预览时需要重新分页。"],
  "blank-styles": ["精简空白单元格格式", "个空白单元格", "部分区域可能恢复默认格式。", "请核对预留的填报区域。"]
}

export function knownRule(id: string) {
  return typeof id === "string" && Object.hasOwn(copy, id)
}

export const sections = ["建议修复", "可选修复", "建议优化", "可选优化", "可选清理"] as const
interface NameOptions { singles: boolean; regular?: Action; expanded: Action }
export interface Decision extends ActionGroup {
  nameOptions?: NameOptions
  goals: Goal[]
  title: string
  unit: string
  impact: string
  check: string
  warning?: string
  section: typeof sections[number]
  objectUnit: string
}
export const num = (n: number) => n.toLocaleString("zh-CN")
export const quantity = (n: number, unit: string) => num(n) + " " + unit

export function decisions(actions: Action[], rules: Rule[], display: Display, names?: NameOptions): Decision[] {
  const groups = groupActions(actions, rules)
  // An all-single-character match needs a way into the dialog, but must
  // contribute no actions to the selection until the scope is enabled.
  const singlesOnly = names && !names.regular && !names.singles
  if (singlesOnly) groups.push(...groupActions([names.expanded], rules))
  return groups.map(g => {
    const [title, unit, impact, note] = copy[g.rule] ?? [g.rule, "处", "请查看处理明细。"]
    const section = sectionFor(g)
    const goals = [...new Set(g.actions.flatMap(a => a.goals))]
    const objectUnit = g.granularity === "sheet" ? "张工作表" : g.granularity === "workbook" ? "份工作簿"
      : g.actions.every(a => a.object.startsWith("xl/externalLinks/")) ? "条外链" : "个对象"
    const inherited = g.rule === "blank-styles" && g.actions.every(a => display[a.object]?.formats_reset === 0)
    const nameOptions = g.rule === "dead-names" ? names : undefined
    return { ...g, title, unit, section, objectUnit, goals, nameOptions,
      ...(singlesOnly && nameOptions ? { actions: [], count: 0 } : {}),
      impact: inherited ? "精简重复记录，保留现有空白格式。" : impact,
      check: inherited || g.risk === "lossy" ? "" : note ?? "",
      warning: g.risk === "lossy" ? note ?? "副本可能丢失部分内容。" : undefined }
  })
}

function sectionFor(g: ActionGroup): Decision["section"] {
  if (g.scope === "repair") return g.optional ? "可选修复" : "建议修复"
  if (!g.optional) return "建议优化"
  return g.rule === "dead-names" || g.rule === "unused-names" ? "可选清理" : "可选优化"
}

export function extent(g: Decision, n: number) {
  if (!g.actions.length) return "仅含单字符名称"
  if (g.granularity === "workbook") return quantity(g.count, g.unit)
  const total = quantity(g.actions.length, g.objectUnit)
  return n && n < g.actions.length ? num(n) + " / " + total : total
}

export function details(g: Decision, display: Display) {
  const labels = new Map<string, number>()
  const rows = g.actions.map((a, i) => {
    const info = display[a.object]
    const id = a.object.match(/(?:externalLink|[Ss]heet)(\d+)(?:\.xml|\/Window2)$/)?.[1]
    const fallback = g.granularity === "workbook" ? "整份工作簿"
      : (g.granularity === "sheet" ? "工作表" : g.objectUnit === "条外链" ? "外链" : "对象") + " " + (id ?? i + 1)
    const title = info?.label || fallback
    labels.set(title, (labels.get(title) ?? 0) + 1)
    const range = g.rule === "blank-styles" && info?.blank_range
      ? info.blank_range + (info.formats_reset ? " · " + quantity(info.formats_reset, "格恢复默认格式") : "") : ""
    return { a, title, fallback, range, search: [title, fallback, range, a.object].join(" ").toLowerCase() }
  })
  for (const row of rows) if (labels.get(row.title)! > 1) row.title += " · " + row.fallback
  return rows
}
