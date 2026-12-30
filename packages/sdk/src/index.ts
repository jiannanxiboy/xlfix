/** TypeScript bindings for the xlfix client protocol. */
export type Scope = "repair" | "optimize";
export type Goal = "recovery" | "startup" | "style" | "runtime" | "size";
export type DeadNames = "default" | "small" | "single" | "all";
export const PROTOCOL_VERSION = "0.2" as const;
export interface Version { protocol_version: typeof PROTOCOL_VERSION; engine_version: string }
export type Risk = "low" | "review" | "lossy";
export interface Rule {
  id: string; scope: Scope; goals: Goal[]; optional: boolean;
  format: "xls" | "xlsx"; granularity: "workbook" | "sheet" | "part";
  risk: Risk; requires_confirmation: boolean;
}
export interface Capabilities extends Version {
  platform: "native" | "wasm32-wasip1";
  formats: ("xls" | "xlsx")[];
  offline: boolean;
  workers: number;
  durable_sync: boolean;
  publication: "blob" | "new_file";
  cancellation: "none" | "terminate_worker";
  limits: {
    input_bytes: number; request_bytes: number; parts: number; directory_bytes: number;
    expanded_bytes: number; part_bytes: number; xml_bytes: number; ratio: number;
    workbook_depth: number; metadata_bytes: number;
    wasm_bytes: number | null; staging_bytes: number | null;
  };
  rules: Rule[];
  scopes: Scope[];
  goals: Goal[];
  accepts_v01_plans: boolean;
}
export interface Finding {
  rule: string;
  scope: Scope;
  goals: Goal[];
  object: string;
  count: number;
  effect: string;
}
export interface Diagnosis {
  blake3: string;
  format: "xlsx" | "xls";
  findings: Finding[];
  optional?: Finding[];
  metrics: Record<string, number>;
}
export interface Options { scope: Scope; goals?: Goal[]; include?: string[]; dead_names?: DeadNames }
export interface LegacyPlan {
  blake3: string;
  policy: {scope: Scope; goals: Goal[]; dead_names?: DeadNames};
  actions: Finding[];
}
export interface Action extends Finding { id: string; risk: Risk; requires_confirmation: boolean }
export interface Plan extends LegacyPlan, Version { actions: Action[] }
export interface ExecuteRequest {
  protocol_version: typeof PROTOCOL_VERSION;
  plan: Plan | LegacyPlan;
  confirmed_action_ids: string[];
}
/** Optional, local display hints indexed by the original object identifier. */
export interface ObjectInfo {
  label?: string;
  /** Bounding rectangle, not a list of changed cells. */
  blank_range?: string;
  formats_reset?: number;
}
export type Display = Record<string, ObjectInfo>;
/** Local inspection evidence. Counts are observations, not estimates of Excel times. */
export interface PerformanceSheet {
  index: number;
  path: string;
  title: string;
  coverage: "full" | "sampled" | "partial" | "budget";
  bytes: number;
  examined: number;
  rows: number;
  cells: number;
  formulas: number;
  bodies: number;
  shared_children: number;
  styled_empty: number;
  content_end?: number;
  content_right?: number;
  formatted?: {start: number; end: number};
  band_dense?: boolean;
  band_left?: number;
  band_right?: number;
  [key: string]: unknown;
}
/** One XLSX member. Sheet 0 means workbook-wide, shared or unresolved.
 * An optional image anchor is a one-based [column, row] location. */
export interface StoragePart {
  sheet: number;
  kind: "cells" | "image" | "media" | "embedded" | "strings" | "styles" | "chain" | "links"
    | "workbook" | "cache" | "pivot" | "drawing" | "comments" | "other";
  compressed: number;
  anchor?: [number, number];
}
export interface PerformanceProfile {
  manual: boolean;
  saved_calculation: boolean;
  force_full: boolean;
  links: number;
  directories: number;
  frequent: Record<string, [string, number]>;
  sheets: PerformanceSheet[];
  storage?: StoragePart[];
}
export interface Analysis extends Version {
  report: Diagnosis;
  repair: Plan;
  optimize: Plan;
  display?: Display;
  /** Absent with older workers or when collectPerformance is off. */
  performance?: PerformanceProfile;
}

export interface ActionGroup {
  key: string;
  rule: string;
  scope: Scope;
  risk: Risk;
  requires_confirmation: boolean;
  optional: boolean;
  granularity: Rule["granularity"];
  actions: Action[];
  count: number;
}

/** Build a view over canonical actions without rewriting, merging or reordering the plan. */
export function groupActions(actions: readonly Action[], rules: readonly Rule[]): ActionGroup[] {
  const catalog = new Map(rules.map(rule => [rule.id, rule]));
  const groups = new Map<string, ActionGroup>();
  for (const action of actions) {
    const {rule, scope, risk, requires_confirmation} = action;
    const meta = catalog.get(rule);
    const key = JSON.stringify([rule, scope, risk, requires_confirmation]);
    let group = groups.get(key);
    if (!group) {
      group = {key, rule, scope, risk, requires_confirmation, optional: meta?.optional ?? true,
        granularity: meta?.granularity ?? "part", actions: [], count: 0};
      groups.set(key, group);
    }
    group.actions.push(action);
    group.count += action.count;
  }
  return [...groups.values()];
}
export interface Execution extends Version {
  status: "no_findings" | "not_executed" | "applied" | "partial" | "size_fallback" | "repair_growth";
  partial: boolean;
  repair_growth: boolean;
  copied_original: boolean;
  applied: Plan;
  size_fallback: boolean;
  input_bytes: number;
  output_bytes: number;
}
export interface Stats { wasmBytes: number; stagingPeak: number; beforeFallback: number | null; ms: number }
/** Optional Web diagnostics, independent of the stable v0.2 progress stream. */
export type TraceStep =
  | "worker_received" | "wasm_init" | "catalog" | "read_source" | "reread_source" | "prepare_window"
  | "reset_window" | "encode_request" | "inspect" | "preview" | "execute" | "make_blob"
  | "reply_analysis" | "reply_plan" | "reply_result"
  | "format" | "zip_directory" | "zip_crc" | "zip_metadata" | "biff_container" | "hash" | "workbook"
  | "styles" | "blank_scan" | "blank_refs" | "blank_plan" | "link_titles" | "references" | "open_scan"
  | "open_xml" | "names" | "link_cache" | "biff" | "strings" | "display" | "plans" | "validate"
  | "recheck" | "write" | "copy" | "rewrite" | "blank_write" | "link_write" | "styles_write" | "workbook_write"
  | "compress" | "append" | "seal" | "biff_rebuild"
  | "sort" | "sheet_write" | "patch" | "views" | "size_fallback" | "publish";
export interface TraceEvent {
  requestId: number;
  step: TraceStep;
  /** Anonymous work unit. Compare counters only within one request, step and ordinal. */
  ordinal: number;
  completed: number;
  total: number;
  stats?: Stats;
}
export type Stage = "inspect" | "hash" | "analyze" | "ready" | "preview" | "validate" |
  "recheck" | "write" | "sync" | "publish" | "done";
export interface Progress extends Version {
  stage: Stage;
  completed: number | null;
  total: number | null;
  unit: "parts" | "bytes" | "files" | null;
  wait_ms?: number;
  stats: Stats;
}
export interface Result { data: Execution; blob: Blob; stats: Stats }
export interface Session {
  capabilities(): Promise<Capabilities>;
  rules(): Promise<Rule[]>;
  analyze(file: File): Promise<{data: Analysis; stats: Stats}>;
  preview(options: Options): Promise<Plan>;
  execute(plan: Plan | LegacyPlan, confirmedActionIds?: readonly string[]): Promise<Result>;
  cancel(): void;
  dispose(): void;
}

export function capabilities() {
  return {
    platform: "wasm32-wasip1", formats: ["xlsx", "xls"], offline: true, workers: 1,
    inputBytes: 1 << 30, stagingBytes: 192 << 20, wasmBytes: 256 << 20,
    requestBytes: 8 << 20, publication: "blob", durableSync: false,
    available: typeof Worker !== "undefined" && typeof WebAssembly !== "undefined"
      && typeof File !== "undefined" && typeof File.prototype.stream === "function"
  } as const;
}

export type ErrorCode =
  | "PROTOCOL" | "INVALID_STATE" | "INVALID_REQUEST" | "SELECTION" | "INVALID_PLAN"
  | "DUPLICATE_ACTION" | "INPUT_CHANGED" | "CONFIRMATION_REQUIRED" | "FORMAT_MISMATCH"
  | "UNSUPPORTED_FORMAT" | "UNSUPPORTED_BIFF" | "MACRO_ENABLED" | "BINARY_WORKBOOK"
  | "ENCRYPTED" | "SIGNED" | "CORRUPT" | "TOO_LARGE" | "ZIP_LIMIT" | "READ" | "WRITE"
  | "OUTPUT_EXISTS" | "PUBLISH" | "CAPACITY" | "RUNTIME" | "BUSY" | "CANCELLED" | "DISPOSED";
export type Recovery = "upgrade" | "restart" | "revise_options" | "replan" | "reanalyze" |
  "confirm" | "choose_file" | "use_native" | "choose_destination" | "reduce_file";
export type ErrorOrigin = "client" | "create_worker" | "post_message" | "worker_error" |
  "message_error" | "worker" | "engine" | "protocol";
export interface Failure {
  code: ErrorCode;
  stage: Stage;
  recovery: Recovery;
  protocol_version: string;
  engine_version: string | null;
}

export class EngineError extends Error implements Failure {
  readonly protocol_version = PROTOCOL_VERSION;
  constructor(readonly code: ErrorCode, readonly stage: Stage = "inspect",
              readonly recovery: Recovery = code === "PROTOCOL" ? "upgrade" : "restart",
              readonly engine_version: string | null = null,
              readonly origin: ErrorOrigin = "client", readonly stats?: Stats) {
    super(code);
    this.name = "EngineError";
  }
}

export interface WorkerOptions {
  /** Return a fresh, dedicated worker per session. */
  createWorker: () => Worker;
  /** Embedded WASM, base64 encoded. No URL is fetched by the SDK. */
  encoded: string;
  onProgress?: (event: Progress) => void;
  /** Opt in to safe worker and engine checkpoints. No file names or workbook objects. */
  onTrace?: (event: TraceEvent) => void;
  /** Read-only observations from the existing validation stream. Off by default. */
  collectPerformance?: boolean;
  /** Compression comparison only. This option can change the output. */
  experimentalFast?: boolean;
}

type Response =
  | { type: "catalog"; data: Capabilities }
  | { type: "analysis"; data: Analysis; stats: Stats }
  | { type: "plan"; data: Plan }
  | ({ type: "result" } & Result);
type Message = (Response | ({type: "error"; origin?: ErrorOrigin; stats?: Stats} & Failure) |
  ({type: "progress"} & Progress) | ({type: "trace"; trace: number} & TraceEvent)) & {requestId?: number};

/** One job at a time. Execution is terminal, previews reuse the Rust analysis. */
export function openSession(options: WorkerOptions): Session {
  let worker: Worker;
  try { worker = options.createWorker(); }
  catch { throw new EngineError("RUNTIME", "inspect", "restart", null, "create_worker"); }
  let stage: Stage = "inspect";
  let engine: string | null = null;
  let state: "new" | "ready" | "closed" = "new";
  let initialized = false;
  let requestId = 0;
  let pending: {
    expected: Response["type"];
    resolve: (value: Response) => void;
    reject: (error: unknown) => void;
  } | undefined;

  function close(code: ErrorCode, failure?: Failure & {stats?: Stats},
                 origin: ErrorOrigin = code === "PROTOCOL" ? "protocol" : "client") {
    if (state === "closed") return;
    state = "closed";
    worker.onmessage = worker.onerror = worker.onmessageerror = null;
    worker.terminate();
    pending?.reject(new EngineError(code, failure?.stage ?? stage, failure?.recovery,
      failure?.engine_version ?? engine, origin, failure?.stats));
    pending = undefined;
  }

  worker.onerror = () => close("RUNTIME", undefined, "worker_error");
  worker.onmessageerror = () => close("RUNTIME", undefined, "message_error");
  worker.onmessage = ({data}: MessageEvent<Message>) => {
    if (!pending) return;
    if (data.requestId !== undefined && data.requestId !== requestId) return;
    if (data.type === "trace") {
      if (data.trace === 1 && data.requestId === requestId && options.onTrace) {
        // A diagnostics consumer must never interrupt a repair.
        try { options.onTrace(data); } catch { /* best effort */ }
      }
      return;
    }
    const version = data.type === "progress" || data.type === "error" ? data : data.data;
    if (version?.protocol_version !== PROTOCOL_VERSION) return close("PROTOCOL");
    if (version.engine_version) engine = version.engine_version;
    if (data.type === "progress") {
      stage = data.stage;
      options.onProgress?.(data);
      return;
    }
    if (data.type === "error") {
      // No write has started. Confirmation and preview retries reuse the same diagnosis.
      if (data.stage === "preview" || data.code === "CONFIRMATION_REQUIRED") {
        pending.reject(new EngineError(data.code, data.stage, data.recovery, engine, data.origin ?? "engine", data.stats));
        pending = undefined;
      } else close(data.code, data, data.origin ?? "engine");
      return;
    }
    if (data.type !== pending.expected) return close("PROTOCOL");
    if (data.type === "analysis") state = "ready";
    pending.resolve(data);
    pending = undefined;
    if (data.type === "result") close("DISPOSED");
  };

  function request<K extends Response["type"]>(expected: K, body: object) {
    return new Promise<Extract<Response, {type: K}>>((resolve, reject) => {
      if (state === "closed") throw new EngineError("DISPOSED");
      if (pending) throw new EngineError("BUSY");
      if (expected !== "catalog" && (expected === "analysis") !== (state === "new"))
        throw new EngineError("INVALID_STATE");
      stage = expected === "result" ? "validate" : expected === "plan" ? "preview" : "inspect";
      pending = {expected, reject, resolve: value => resolve(value as Extract<Response, {type: K}>)};
      try {
        requestId++;
        const message = options.onTrace ? {...body, trace: 1, requestId} : body;
        worker.postMessage(initialized ? message : {...message, encoded: options.encoded});
        initialized = true;
      } catch {
        close("RUNTIME", undefined, "post_message");
      }
    });
  }

  return {
    async capabilities() { return (await request("catalog", {type: "catalog"})).data; },
    async rules() { return (await request("catalog", {type: "catalog"})).data.rules; },
    analyze(file) {
      return request("analysis", {
        type: "inspect", file, fast: !!options.experimentalFast,
        ...(options.collectPerformance ? {collectPerformance: true} : {})
      });
    },
    async preview(selection) { return (await request("plan", {type: "plan", selection: {protocol_version: PROTOCOL_VERSION, options: selection}})).data; },
    execute(plan, confirmedActionIds = []) {
      const payload: ExecuteRequest = {protocol_version: PROTOCOL_VERSION, plan,
        confirmed_action_ids: [...confirmedActionIds]};
      return request("result", {type: "execute", payload});
    },
    cancel() { close("CANCELLED"); },
    dispose() { close("DISPOSED"); }
  };
}
