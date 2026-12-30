"use strict";
// Only handles 0 and 1 survive for the whole job. Other handles are compressed
// member spools. All pages belong to this worker and die on termination.
const MiB = 1 << 20, PAGE = 64 << 10;
let source, wasm, budget, catalog, phase, started;
let reader, inputBlock, inputStart, largeOutput;
let snapshot, id = 2, pages = 0, peak = 0, sealed = false, failure;
let originalOnly = false, stage = "inspect";
let beforeFallback = null, done;
let requestId, lastRead;
function reply(message) {
  if (requestId) message.requestId = requestId;
  postMessage(message);
}

// Only opted-in SDKs receive these messages. Never forward raw exceptions,
// file metadata, the engine's internal object identifiers or request payloads.
function checkpoint(step, completed = 0, total = 0, ordinal = 0) {
  if (!requestId) return;
  try {
    reply({type: "trace", trace: 1, step, ordinal, completed, total, stats: wasm && stats()});
  } catch { /* Diagnostics are best effort. */ }
}
const decode = new TextDecoder();
const store = new Map([[1, {size: 0, blocks: []}]]);
const bytes = (p, n) => new Uint8Array(wasm.memory.buffer, p, n);
const view = () => new DataView(wasm.memory.buffer);
const wasi = {
  random_get(p, n) {
    for (let at = 0; at < n; at += 65536)
      crypto.getRandomValues(bytes(p + at, Math.min(65536, n - at)));
    return 0;
  },
  environ_sizes_get(a, b) {
    view().setUint32(a, 0, true);
    view().setUint32(b, 0, true);
    return 0;
  },
  environ_get: () => 0,
  clock_time_get(clock, precision, dest) {
    const time = clock === 0 ? Date.now() : performance.now();
    view().setBigUint64(dest, BigInt(Math.floor(time * 1e6)), true);
    return 0;
  },
  sched_yield: () => 0,
  fd_write: () => 8, // no inherited file descriptors, including stderr
  proc_exit() { throw new Error("WASI exit"); }
};

// The WASI adapter needs synchronous seeks. Large inputs use one window over
// the immutable File, forgotten before the independent BLAKE3 recheck.
function readWindow(pos, dst) {
  try {
    for (let n = 0; n < dst.length;) {
      const start = Math.floor(pos / MiB) * MiB;
      if (inputStart !== start) {
        inputBlock?.buffer.transfer?.(0);
        inputBlock = new Uint8Array(reader.readAsArrayBuffer(source.slice(start, start + MiB)));
        if (inputBlock.length !== Math.min(MiB, source.size - start)) throw new Error("Short read");
        inputStart = start;
      }
      const part = inputBlock.subarray(pos - start, pos - start + dst.length - n);
      dst.set(part, n);
      n += part.length;
      pos += part.length;
    }
  } catch {
    failure = phase === "write" ? "INPUT_CHANGED" : "READ";
    throw new Error("Input unavailable");
  }
}

// Keep only one mutable output window. ZIP appends sequentially, but BIFF
// can seek back into an earlier block. No origin storage or path is used.
class BlobStage {
  chunks = [];
  index = -1;
  page = new Uint8Array(MiB);
  dirty = false;
  flush() {
    if (this.dirty) this.chunks[this.index] = new Blob([this.page]);
    this.dirty = false;
  }
  copy(pos, data, write) {
    let n = 0;
    while (n < data.length) {
      const i = Math.floor(pos / MiB), start = pos % MiB;
      if (i !== this.index) {
        this.flush();
        if (this.chunks[i]) {
          this.page.set(new Uint8Array(reader.readAsArrayBuffer(this.chunks[i])));
        } else this.page.fill(0);
        this.index = i;
      }
      const count = Math.min(MiB - start, data.length - n);
      if (write) {
        this.page.set(data.subarray(n, n + count), start);
        this.dirty = true;
      } else data.set(this.page.subarray(start, start + count), n);
      n += count;
      pos += count;
    }
    return n;
  }
  finish(size) {
    this.flush();
    // Sparse gaps in a seekable file are zero-filled.
    const parts = Array.from({length: Math.ceil(size / MiB)},
      (_, i) => this.chunks[i] ?? new Uint8Array(MiB));
    return new Blob(parts).slice(0, size, "application/octet-stream");
  }
}

// For smaller files keep one bounded compressed snapshot and refill it.
async function readSource() {
  if (source.size > 128 * MiB) {
    checkpoint(phase === "write" ? "reset_window" : "prepare_window");
    reader ??= new FileReaderSync();
    inputStart = undefined;
    return;
  }
  const step = phase === "write" ? "reread_source" : "read_source";
  checkpoint(step, 0, source.size);
  lastRead = performance.now();
  snapshot ??= new Uint8Array(source.size);
  let stream, block;
  try {
    stream = source.stream().getReader({mode: "byob"});
    block = new Uint8Array(MiB);
  } catch {
    stream = source.stream().getReader();
  }
  let pos = 0;
  try {
    for (;;) {
      const {value, done} = await stream.read(block);
      if (done) break;
      snapshot.set(value, pos);
      pos += value.byteLength;
      if (requestId && performance.now() - lastRead >= 120) {
        checkpoint(step, pos, source.size);
        lastRead = performance.now();
      }
      if (block) block = new Uint8Array(value.buffer);
    }
    if (pos !== source.size) throw new Error("Incomplete read");
  } catch (err) {
    failure = phase === "write" ? "INPUT_CHANGED" : "READ";
    throw err;
  } finally {
    stream.releaseLock();
  }
}

function copyBlocks(file, pos, data, write) {
  let n = 0;
  while (n < data.length) {
    const block = file.blocks[Math.floor(pos / PAGE)], start = pos % PAGE;
    const count = Math.min(PAGE - start, data.length - n);
    if (write) block.set(data.subarray(n, n + count), start);
    else data.set(block.subarray(start, start + count), n);
    pos += count;
    n += count;
  }
  return n;
}

function stats() {
  return {
    wasmBytes: wasm.memory.buffer.byteLength,
    stagingPeak: peak,
    beforeFallback,
    ms: Math.round(performance.now() - started)
  };
}

const lab = {
  length: h => h === 0 ? source.size : store.get(h).size,
  read_at(h, pos, p, n) {
    pos >>>= 0;
    const size = Math.max(0, Math.min(lab.length(h) - pos, n));
    if (!size) return 0;
    const dst = bytes(p, size);
    if (h === 1 && largeOutput) return largeOutput.copy(pos, dst, false);
    if (h) return copyBlocks(store.get(h), pos, dst, false);
    if (reader) {
      readWindow(pos, dst);
      return size;
    }
    dst.set(snapshot.subarray(pos, pos + size));
    return size;
  },
  write_at(h, pos, p, n) {
    pos >>>= 0;
    if (!h || sealed) throw new Error("Read only");
    if (!n) return 0;
    const file = store.get(h), required = Math.ceil((pos + n) / PAGE);
    // The unmodified bytes already live in the immutable File. The engine
    // still rechecks BLAKE3 and reads through EOF on every copy.
    if (h === 1 && originalOnly) {
      if (pos !== file.size || pos + n > source.size) throw new Error("Nonlinear copy");
      file.size += n;
      return n;
    }
    if (h === 1 && reader) {
      if (pos + n > source.size + budget || budget < MiB) {
        failure = "CAPACITY";
        return -1;
      }
      if (!largeOutput) {
        if ((pages * PAGE) + MiB > budget) {
          failure = "CAPACITY";
          return -1;
        }
        largeOutput = new BlobStage();
        pages += MiB / PAGE;
        peak = Math.max(peak, pages * PAGE);
      }
      file.size = Math.max(file.size, pos + n);
      return largeOutput.copy(pos, bytes(p, n), true);
    }
    if ((pages + Math.max(0, required - file.blocks.length)) * PAGE > budget) {
      failure = "CAPACITY";
      return -1;
    }
    while (file.blocks.length < required) {
      file.blocks.push(new Uint8Array(PAGE));
      pages++;
    }
    peak = Math.max(peak, pages * PAGE);
    file.size = Math.max(file.size, pos + n);
    return copyBlocks(file, pos, bytes(p, n), true);
  },
  scratch_new() {
    store.set(id, {size: 0, blocks: []});
    return id++;
  },
  release(h) {
    const blocks = store.get(h).blocks;
    pages -= blocks.length;
    for (const block of blocks) block.buffer.transfer?.(0);
    store.delete(h);
  },
  truncate(h) {
    if (h === 1) beforeFallback = store.get(h).size;
    if (h === 1 && largeOutput) {
      largeOutput = undefined;
      pages -= MiB / PAGE;
    }
    lab.release(h);
    store.set(h, {size: 0, blocks: []});
    if (h === 1) originalOnly = true; // size-fallback
  },
  publish() {
    if (sealed) throw new Error("Already published");
    sealed = true;
  },
  message(kind, p, n) {
    const data = JSON.parse(decode.decode(bytes(p, n)));
    if (kind === 0) {
      stage = data.stage;
      if (stage === "done") done = data;
      else reply({type: "progress", ...data, stats: stats()});
    } else if (kind === 1) {
      phase = "ready";
      checkpoint("reply_analysis");
      reply({type: "analysis", data, stats: stats()});
    } else if (kind === 2) {
      checkpoint("make_blob");
      const output = store.get(1);
      if (failure || !sealed || output.size !== data.output_bytes) throw new Error("Incomplete");
      if (originalOnly && (data.applied.actions.length || output.size !== source.size))
        throw new Error("Invalid copy");
      const chunks = output.blocks.map((page, i) => page.subarray(0, output.size - i * PAGE));
      const blob = originalOnly ? source.slice(0, source.size, "application/octet-stream")
        : largeOutput ? largeOutput.finish(output.size)
        : new Blob(chunks, {type: "application/octet-stream"});
      if (blob.size !== output.size) throw new Error("Incomplete Blob");
      if (done) reply({type: "progress", ...done, stats: stats()});
      checkpoint("reply_result");
      reply({type: "result", data, blob, stats: stats()});
    } else if (kind === 4) {
      checkpoint("reply_plan");
      reply({type: "plan", data});
    } else if (kind === 5) {
      catalog = data;
    } else if (kind === 6) {
      checkpoint(data.step, data.completed, data.total, data.ordinal);
    } else if (!failure) {
      if (data.code === "CONFIRMATION_REQUIRED") phase = "ready";
      reply({type: "error", ...data, ...(requestId && {origin: "engine", stats: stats()})});
    }
  }
};

function request(payload) {
  checkpoint("encode_request");
  const data = new TextEncoder().encode(JSON.stringify(payload));
  const p = wasm.reserve(data.length);
  if (!p) {
    failure = "TOO_LARGE";
    throw new Error("Request too large");
  }
  bytes(p, data.length).set(data);
}

onmessage = async ({data}) => {
  try {
    started = performance.now();
    requestId = data.trace === 1 && Number.isSafeInteger(data.requestId) && data.requestId > 0 ? data.requestId : 0;
    checkpoint("worker_received");
    if (!wasm) {
      checkpoint("wasm_init");
      const binary = Uint8Array.fromBase64 ? Uint8Array.fromBase64(data.encoded)
        : Uint8Array.from(atob(data.encoded), c => c.charCodeAt(0));
      const built = await WebAssembly.instantiate(binary, {lab, wasi_snapshot_preview1: wasi});
      wasm = built.instance.exports;
      wasm._initialize();
      if (requestId) wasm.enable_trace?.();
      checkpoint("catalog");
      wasm.catalog();
    }
    if (data.type === "catalog") {
      reply({type:"catalog", data: catalog});
    } else if (data.type === "inspect" && !source) {
      source = data.file;
      budget = Math.min(catalog.limits.staging_bytes, data.budget ?? Infinity);
      if (source.size > catalog.limits.input_bytes) failure = "TOO_LARGE";
      else if (!source.size) failure = "CORRUPT";
      else {
        await readSource();
        phase = "scan";
        checkpoint("inspect");
        const inspect = data.collectPerformance === true && typeof wasm.inspect_with_performance === "function"
          ? wasm.inspect_with_performance : wasm.inspect;
        inspect(data.fast, /\.xls$/i.test(source.name) ? 1 : /\.xlsx$/i.test(source.name) ? 0 : 2);
      }
    } else if (data.type === "plan" && phase === "ready") {
      phase = stage = "preview";
      request(data.selection);
      checkpoint("preview");
      wasm.plan();
      phase = "ready";
    } else if (data.type === "execute" && phase === "ready") {
      phase = "write";
      stage = "validate";
      originalOnly = data.payload.plan?.actions?.length === 0;
      request(data.payload);
      stage = "recheck";
      await readSource();
      checkpoint("execute");
      wasm.execute();
    } else throw new Error("Invalid job");
  } catch (err) {
    failure ||= "RUNTIME";
  }
  if (failure) {
    const recovery = {CAPACITY:"use_native", TOO_LARGE:"reduce_file", READ:"reanalyze",
      INPUT_CHANGED:"reanalyze", CORRUPT:"choose_file"}[failure] || "restart";
    reply({type:"error", code:failure, stage, recovery, ...(requestId && {origin: "worker", stats: wasm && stats()}),
      protocol_version:catalog?.protocol_version ?? "0.2", engine_version:catalog?.engine_version ?? null});
  }
};
