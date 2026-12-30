import type { PerformanceProfile, PerformanceSheet, StoragePart } from "@xlfix/sdk"
import { size } from "./text"
import { num } from "./presentation"

// Presentation threshold only. File size never participates in the speed verdict.
export const showSizeSummary = 10 * 1024 ** 2
export const labels = {
  cells: "单元格与公式", image: "图片", media: "其他媒体", embedded: "嵌入对象",
  strings: "共享文本", styles: "样式", chain: "计算链", links: "外部链接",
  workbook: "工作簿设置与名称", cache: "数据透视缓存", pivot: "数据透视表",
  drawing: "图表与绘图", comments: "批注", other: "其他与文件结构"
} satisfies Record<StoragePart["kind"], string>
export type Kind = StoragePart["kind"]
export interface Allocation {
  index: number
  sheet: string
  source?: PerformanceSheet
  kind: Kind
  bytes: number
  parts: StoragePart[]
}
export interface Ranking {
  name: string
  bytes: number
  items: Allocation[]
}
export interface StorageReport {
  total: number
  sheets: Ranking[]
  kinds: Ranking[]
}
export function percent(bytes: number, total: number) {
  const p = bytes * 100 / total
  return p < 0.1 ? "<0.1%" : p > 99.9 && bytes < total ? ">99.9%" : +p.toFixed(1) + "%"
}
function bySize(a: {bytes: number}, b: {bytes: number}) { return b.bytes - a.bytes }
function rank(items: Allocation[], bySheet: boolean) {
  const groups = new Map<number | Kind, Ranking>()
  for (const part of items) {
    const key = bySheet ? part.index : part.kind
    let group = groups.get(key)
    if (!group) {
      group = {name: bySheet ? part.sheet : labels[part.kind], bytes: 0, items: []}
      groups.set(key, group)
    }
    group.bytes += part.bytes
    group.items.push(part)
  }
  return [...groups.values()].sort(bySize)
}

// Keep validation separate from rendering. An older worker, XLS or missing evidence
// must not hide speed diagnostics or interfere with the plan.
export function hasStorage(profile: PerformanceProfile | undefined, total: number) {
  const parts = profile?.storage
  if (!Array.isArray(parts) || !parts.length || parts.length > 4096) return false
  let bytes = 0
  for (const p of parts) {
    if (!p || !Number.isSafeInteger(p.compressed) || p.compressed <= 0 ||
        !Number.isInteger(p.sheet) || p.sheet < 0 || p.sheet > 4096 ||
        typeof p.kind !== "string" || !Object.hasOwn(labels, p.kind)) return false
    bytes += p.compressed
  }
  return bytes <= total
}

export function storageReport(profile: PerformanceProfile, total: number): StorageReport {
  const sheets = new Map(profile.sheets.filter(s => s.index).map(s => [s.index, s]))
  const pairs = new Map<string, Allocation>()
  let overhead = total
  function add(part: StoragePart) {
    const {sheet: index, kind, compressed} = part
    const key = index + "/" + kind
    let pair = pairs.get(key)
    if (!pair) {
      const source = sheets.get(index)
      const sheet = index ? source?.title || "第 " + index + " 表" : "工作簿公共项"
      pair = {index, sheet, source, kind, bytes: 0, parts: []}
      pairs.set(key, pair)
    }
    pair.bytes += compressed
    pair.parts.push(part)
    overhead -= compressed
  }
  for (const part of profile.storage!) add(part)
  // ZIP headers, directory, comments and any padding aren't in compressed_size.
  if (overhead > 0) add({sheet: 0, kind: "other", compressed: overhead})
  const items = [...pairs.values()].sort(bySize)
  for (const pair of items) pair.parts.sort((a,b) => b.compressed - a.compressed)
  return {total, sheets: rank(items, true), kinds: rank(items, false)}
}

function cell(column?: number, row?: number) {
  if (!column || !row || !Number.isInteger(column) || !Number.isInteger(row) ||
      column < 1 || column > 16384 || row < 1 || row > 1048576) return ""
  let col = ""
  for (let i = column; i; i = Math.floor((i-1)/26)) col = String.fromCharCode(65+(i-1)%26) + col
  return col + row
}
export function anchor(p: StoragePart) {
  return Array.isArray(p.anchor) ? cell(p.anchor[0], p.anchor[1]) : ""
}
export function describe(a: Allocation) {
  const count = num(a.parts.length)
  if (a.kind === "image") return count + " 张图片"
  if (a.kind === "embedded") return count + " 个嵌入对象"
  return labels[a.kind]
}
export function summary(a: Allocation) {
  return describe(a) + "占用 " + size(a.bytes)
}
export function location(a: Allocation) {
  const s = a.source
  if (a.kind === "cells" && s?.coverage === "full") {
    const end = cell(s.content_right, s.content_end)
    const loc = end ? ["内容范围 A1:" + end] : []
    if (s.band_dense && s.formatted) {
      const left = cell(s.band_left, s.formatted.start), right = cell(s.band_right, s.formatted.end)
      if (left && right) loc.push("空白格式 " + left + ":" + right)
    }
    if (loc.length) return loc.join(" · ")
  }
  if (a.kind === "image" || a.kind === "embedded") return describe(a)
  if (a.kind === "other") return "包含 ZIP 目录和文件头"
  return a.index ? num(a.parts.length) + " 个部件" : "工作簿级、共享或归属未确定"
}
