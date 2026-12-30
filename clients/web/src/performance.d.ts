import type { Diagnosis, PerformanceProfile } from "@xlfix/sdk"
import type { Decision } from "@/presentation"

type Grade = "blocked" | "high" | "watch" | "unknown" | "clear"
interface Project {
  id: string
  state: Grade
  title: string
  scope: string
  location?: string
  text?: string
  related?: { title: string, text: string }[]
  share?: string
  bars?: { index: number, label: string, value: number, total: number }[]
  paths?: { from: string, to: string }[]
  range?: boolean
  layout?: { start: number, end: number, left: string, right: string }
  split?: { total: number, part: number, label: string }
  faults?: string[]
}
export interface Performance {
  input: unknown
  state: Grade
  gap: string
  cards: Project[]
}
export const gradeLabels: Record<Grade, string>
export const gaps: Record<string, string>
export function inspectPerformance(report?: Diagnosis, profile?: PerformanceProfile): Performance | undefined
export function relatedActions(input: unknown, cards: Project[], groups: Decision[]): Map<string, Decision[]>
