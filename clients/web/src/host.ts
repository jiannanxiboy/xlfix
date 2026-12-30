import type { Analysis, Capabilities, ErrorCode, Execution, Options, Plan, Progress, Stats, TraceEvent } from "@xlfix/sdk"

// The shared Vue layer never accepts a native path. Each file selection is a
// capability scoped to the window that opened it, invalid after replacement.
export interface NativeFile {
  name: string
  size: number
  ticket: number
  origin: "external" | "saved" | "dirty" | "snapshot"
  catalog: Capabilities
}

export type Input = File | NativeFile
export type JobProgress = Omit<Progress, "stats"> & { stats?: Stats }
export type InputError = ErrorCode | "MULTIPLE" | "EMPTY"
export interface Events {
  onProgress(p: JobProgress): void
  onTrace(t: TraceEvent): void
}
export type Publication =
  | { data: Execution; blob: Blob; stats: Stats }
  | { data: Execution; saved: string; stats?: never }

export interface JobSession {
  capabilities(): Promise<Capabilities>
  analyze(): Promise<{ data: Analysis; stats?: Stats }>
  preview(options: Options): Promise<Plan>
  // A cancelled native save dialog has no output and leaves the preview intact.
  execute(plan: Plan, confirmed: string[]): Promise<Publication | null>
  cancel(): void
  dispose(): void
}

export interface DesktopEvents {
  present(): void
  selected(input: NativeFile): void
  rejected(code: InputError): void
  help(): void
  theme(dark: boolean): void
  revealFailed(): void
}

export interface Desktop {
  mount(events: DesktopEvents): () => void
  pick(): void
  drop(file: File): void
  reveal(): void
  reviewReady(): void
  home(): void
}

export interface ClientHost {
  readonly available: boolean
  readonly inputBytes: number
  readonly desktop?: Desktop
  open(source: Input, events: Events): JobSession
}

declare const __XLFIX_BUILD__: { version: string; sdk: string; engine: string; id: string; excel?: string }
export const build = __XLFIX_BUILD__
export const productName = build.excel ? "xlfix Excel " + build.excel : "xlfix Web " + build.version
