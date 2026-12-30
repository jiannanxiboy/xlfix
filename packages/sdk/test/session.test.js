import assert from "node:assert/strict";
import test from "node:test";
import {capabilities, openSession} from "../dist/index.js";

const version = {protocol_version:"0.2", engine_version:"0.1.0"};

function fixture(options = {}) {
  const sent = [], progress = [];
  const worker = {
    stops: 0,
    postMessage(data) { sent.push(data); },
    terminate() { this.stops++; },
    reply(data) {
      if (data.data) data.data = {...version, ...data.data};
      this.onmessage?.({data:{...version, ...data}});
    }
  };
  const session = openSession({
    createWorker: () => worker,
    encoded: "wasm",
    onProgress: event => progress.push(event),
    ...options
  });
  return {session, worker, sent, progress};
}

test("a single reactor serves catalog, analysis, multiple selections and one execution", async () => {
  const {session, worker, sent, progress} = fixture();
  assert.equal(capabilities().inputBytes, 1 << 30);
  await assert.rejects(session.execute({}), {code: "INVALID_STATE"});
  const rules = session.rules();
  worker.reply({type: "catalog", data: {rules: [{id: "formula"}]}});
  assert.equal((await rules)[0].id, "formula");
  const scan = session.analyze(new File(["bytes"], "book.xls"));
  await assert.rejects(session.rules(), {code: "BUSY"});
  worker.reply({type: "progress", stage: "hash"});
  worker.reply({type: "analysis", data: {}});
  await scan;
  assert.equal(progress[0].stage, "hash");
  await assert.rejects(session.analyze(null), {code: "INVALID_STATE"});
  const denied = session.preview({scope: "repair", include: ["dead-names"]});
  worker.reply({type: "error", code: "SELECTION", stage:"preview", recovery:"revise_options"});
  await assert.rejects(denied, {code: "SELECTION", stage:"preview", recovery:"revise_options"});
  const request = session.preview({scope: "optimize"});
  worker.reply({type: "plan", data: {actions: []}});
  const result = session.execute(await request);
  worker.reply({type: "result", data: {size_fallback: false}});
  assert.equal((await result).data.size_fallback, false);
  assert.deepEqual(sent.map(m => m.type), ["catalog", "inspect", "plan", "plan", "execute"]);
  assert.deepEqual(sent.filter(m => m.encoded).map(m => m.type), ["catalog"]);
  assert.ok(sent.every(m => !("trace" in m) && !("requestId" in m)));
  assert.equal(worker.stops, 1);
  await assert.rejects(session.rules(), {code: "DISPOSED"});
});

for (const [action, code] of [["cancel", "CANCELLED"], ["dispose", "DISPOSED"], ["error", "RUNTIME"]]) {
  test(action + " rejects the active job exactly once", async () => {
    const {session, worker} = fixture();
    const active = session.analyze(new File([], "book.xlsx"));
    if (action === "error") worker.onerror();
    else session[action]();
    worker.reply({type: "analysis"});
    await assert.rejects(active, {code});
    session.dispose();
    assert.equal(worker.stops, 1);
    await assert.rejects(session.preview({scope: "repair"}), {code: "DISPOSED"});
  });
}

test("an unexpected reply terminates the worker", async () => {
  const {session, worker} = fixture();
  const pending = session.rules();
  worker.reply({type: "analysis"});
  await assert.rejects(pending, {code: "PROTOCOL"});
  assert.equal(worker.stops, 1);
});

test("performance evidence is opt-in, inspect-only, and optional on older engines", async () => {
  for (const [enabled, supported] of [[false, true], [true, false], [true, true]]) {
    const {session, worker, sent} = fixture(enabled ? {collectPerformance: true} : {});
    const inspect = session.analyze(new File([], "book.xlsx"));
    assert.equal(sent[0].collectPerformance, enabled ? true : undefined);
    const performance = enabled && supported ? {sheets: []} : undefined;
    worker.reply({type: "analysis", data: performance ? {performance} : {}});
    assert.deepEqual((await inspect).data.performance, performance);
    const pending = session.preview({scope: "repair"});
    worker.reply({type: "plan", data: {actions: []}});
    const output = session.execute(await pending);
    worker.reply({type: "result", data: {size_fallback: false}});
    await output;
    assert.deepEqual(sent.map(m => m.type), ["inspect", "plan", "execute"]);
    for (const request of sent.slice(1)) {
      assert.doesNotMatch(JSON.stringify(request), /performance/i);
    }
    session.dispose();
  }
});

test("confirmation is explicit and a refusal keeps the same session ready", async () => {
  const {session, worker, sent} = fixture();
  const scan = session.analyze(new File([], "book.xls"));
  worker.reply({type:"analysis", data:{}});
  await scan;
  const plan = {actions:[{id:"act_x", requires_confirmation:true}]};
  const denied = session.execute(plan);
  assert.deepEqual(sent.at(-1).payload.confirmed_action_ids, []);
  worker.reply({type:"error", code:"CONFIRMATION_REQUIRED", stage:"validate", recovery:"confirm"});
  await assert.rejects(denied, {code:"CONFIRMATION_REQUIRED", stage:"validate", recovery:"confirm"});
  const result = session.execute(plan, ["act_x"]);
  assert.deepEqual(sent.at(-1).payload, {plan, protocol_version:"0.2", confirmed_action_ids:["act_x"]});
  worker.reply({type:"result", data:{status:"applied"}});
  assert.equal((await result).data.status, "applied");
  assert.equal(worker.stops, 1);
});

test("incompatible versions fail closed", async () => {
  const {session,worker} = fixture();
  const pending = session.capabilities();
  worker.reply({type:"catalog", data:{protocol_version:"0.3"}});
  await assert.rejects(pending, {code:"PROTOCOL", recovery:"upgrade"});
  assert.equal(worker.stops, 1);
});

test("trace is opt-in, request-scoped and independent of the progress protocol", async () => {
  const steps = [];
  const {session, worker, sent, progress} = fixture({onTrace(e) {
    steps.push(e.step);
    throw new Error("broken diagnostics consumer");
  }});
  const caps = session.capabilities();
  assert.equal(sent[0].trace, 1);
  worker.reply({type:"trace", step:"wasm_init", requestId:1, trace:1, protocol_version:null});
  worker.reply({type:"catalog", data:{}, requestId:1});
  await caps;
  const analysis = session.analyze(new File(["X"], "book.xls"));
  worker.reply({type:"trace", step:"catalog", requestId:1, trace:1});
  worker.reply({type:"error", code:"READ", requestId:1});
  worker.reply({type:"progress", stage:"ready", requestId:1});
  worker.reply({type:"trace", step:"format", requestId:2, trace:9});
  worker.reply({type:"trace", step:"biff", requestId:2, trace:1});
  worker.reply({type:"progress", stage:"analyze", requestId:2});
  worker.reply({type:"analysis", data:{}, requestId:2});
  await analysis;
  assert.deepEqual(sent.map(m => m.requestId), [1,2]);
  assert.deepEqual(steps, ["wasm_init", "biff"]);
  assert.deepEqual(progress.map(p => p.stage), ["analyze"]);
  session.dispose();
});

test("runtime failures retain safe transport origins without the original exception", async () => {
  assert.throws(() => openSession({createWorker(){ throw Error("private path"); }}),
    {code:"RUNTIME", origin:"create_worker", message:"RUNTIME"});
  for (const origin of ["message_error", "worker_error", "post_message"]) {
    const {session, worker} = fixture();
    if (origin === "post_message") worker.postMessage = () => { throw Error("private path"); };
    const pending = session.capabilities();
    if (origin === "message_error") worker.onmessageerror();
    if (origin === "worker_error") worker.onerror();
    await assert.rejects(pending, {code:"RUNTIME", origin, message:"RUNTIME"});
    assert.equal(worker.stops, 1);
  }
});
