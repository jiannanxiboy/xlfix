"""Web UI regression checks, called by test_web.py on synthetic workbooks only.

Pause delivery of real Worker replies at a named checkpoint. All processing,
UI, session and clipboard handling still run in the packaged application.
"""
import re


CONTROL = """
() => {
  const ctrl = window.ctrl = {
    pause: "", held: false, now: 0, timers: new Set(), count: 0,
    denied: false, copied: "", trace: [], delayed: [],
    hold(step, req) {
      this.pause = step;
      this.request = req;
      this.held = false;
      document.documentElement.removeAttribute("data-held");
    },
    resume() {
      this.hold("");
      for (const e of this.delayed.splice(0)) this.worker.onmessage?.(e);
    },
    tick(seconds, jump = false) {
      const n = jump ? 1 : seconds;
      for (let i = 0; i < n; i++) {
        this.now += (jump ? seconds : 1) * 1000;
        for (const callback of this.timers) callback();
      }
    },
    signal(fields = {}) {
      this.worker.onmessage({data:{...this.last, ...fields}});
    },
    hide(hidden) {
      Object.defineProperty(document, "hidden", {configurable:true, value:hidden});
      document.dispatchEvent(new Event("visibilitychange"));
    }
  };
  // Only advance the page watchdog. Worker processing and Playwright keep real clocks.
  performance.now = () => ctrl.now;
  const interval = window.setInterval, clear = window.clearInterval;
  window.setInterval = (callback, delay, ...args) => {
    if (delay !== 1000) return interval(callback, delay, ...args);
    ctrl.timers.add(callback);
    return callback;
  };
  window.clearInterval = id => { if (!ctrl.timers.delete(id)) clear(id); };
  Object.defineProperty(navigator, "clipboard", {configurable:true, value:{
    async writeText(text) {
      if (ctrl.denied) throw Error("canary-clipboard");
      ctrl.copied = text;
      ctrl.count++;
    }
  }});
  window.Worker = class extends Worker {
    constructor(...args) {
      if (ctrl.pause === "create_error") throw Error("canary-worker-path");
      super(...args);
      ctrl.worker = this;
      ctrl.delayed = [];
      this.addEventListener("message", e => {
        const m = e.data;
        if (m.type === "trace") ctrl.trace.push(m);
        if (ctrl.held) {
          e.stopImmediatePropagation();
          ctrl.delayed.push(e);
        } else if (ctrl.pause === m.step && (!ctrl.request || m.requestId === ctrl.request)) {
          ctrl.last = m;
          ctrl.held = true;
          document.documentElement.setAttribute("data-held", "");
        }
      });
    }
    postMessage(m, ...args) {
      if (ctrl.pause === "silent" && m.type === "catalog") {
        ctrl.held = true;
        document.documentElement.setAttribute("data-held", "");
        return;
      }
      if (ctrl.pause === "send_error") throw Error("canary-sending-data");
      super.postMessage(m, ...args);
    }
  };
}
"""


def hold(page, src, step, request=None):
    page.evaluate("([step,req]) => ctrl.hold(step, req)", [step, request])
    page.set_input_files("#file", src)
    if step in ("reread_source", "make_blob", "validate", "rewrite"):
        page.click("#execute")
    page.wait_for_selector("html[data-held]")
    page.wait_for_selector("#view-log")
    assert page.evaluate("ctrl.timers.size") == 1


def snapshot(page, trigger="#view-log"):
    if trigger == "#help-log":
        page.click("#help")
    if trigger:
        page.click(trigger)
    page.click("#log-toggle")
    return page.input_value("#log-preview")


def check_text(text):
    assert len(text.encode("utf8")) <= 16 * 1024
    assert re.search(r"log=1 task=[0-9a-f]{8} web=\d+(\.\d+){2} sdk=.* build=[0-9a-f]{12}", text)
    assert "snapshot state=" in text and "dropped=" in text
    assert not re.search(r"canary|\.xlsx?|\.xml|blob:|file:|https?:|\\|</|blake3|act_|LostName|=3\+4|mock\.ocx|[a-f0-9]{64}",
                         text, flags=re.I)


def check_logs(p, src, hosted):
    p.evaluate(CONTROL)
    p.set_default_timeout(9000)
    p.set_viewport_size({"width": 375 if hosted else 1080, "height": 750})

    # The initial catalog request can itself fail or never return.
    hold(p, src, "silent")
    p.evaluate("ctrl.tick(29)")
    assert not p.locator("#log-wait").count()
    y = p.locator("#cancel").bounding_box()["y"]
    p.evaluate("ctrl.tick(1)")
    p.wait_for_selector("#log-wait")
    assert p.locator("#cancel").bounding_box()["y"] == y
    p.click("#log-wait .copy-log")
    p.wait_for_selector(".log-toast")
    first = p.evaluate("ctrl.copied")
    check_text(first)
    assert "engine=unconfirmed" in first and "op=capabilities" in first and "wait=no_message" in first
    assert ("host=web_static" if hosted else "host=web_offline") in first
    p.click("#cancel")
    assert p.evaluate("ctrl.timers.size") == 0
    assert p.is_visible(".notice .copy-log")
    after = snapshot(p, ".notice .view-log")
    assert "state=cancelled" in after and "DISPOSED" not in after
    assert first.split("task=")[1][:8] == after.split("task=")[1][:8]
    p.keyboard.press("Escape")
    p.click('[aria-label="关闭提示"]')
    assert snapshot(p, "#help-log") == after
    p.keyboard.press("Escape")
    p.click("#home")
    assert not p.locator("#help-log, #task-log").count()

    # Real diagnostic steps, background suspension and automatic recovery.
    hold(p, src, "references")
    p.evaluate("ctrl.tick(25); ctrl.hide(true); ctrl.tick(60); ctrl.hide(false); ctrl.tick(29)")
    assert not p.locator("#log-wait").count()
    p.evaluate("ctrl.tick(600, true); ctrl.tick(29)")
    assert not p.locator("#log-wait").count()
    p.evaluate("ctrl.tick(7)")
    assert "36 秒" in p.inner_text("#log-wait")
    during = snapshot(p)
    check_text(during)
    assert "op=analyze" in during and "step=references" in during
    assert all("step=" + s in during for s in ("wasm_init", "zip_directory", "zip_crc", "hash", "workbook"))
    assert "observation.hidden" in during and "observation.clock_gap" in during
    assert "wait.begin reason=no_message step=references" in during and "state=running" in during
    assert "quiet_ms=30000" in during and "no_advance_ms=30000" in during
    assert not p.evaluate("document.documentElement.scrollWidth > innerWidth")
    p.locator("#log-preview").evaluate("el => {el.focus();el.setSelectionRange(5,28)}")
    # A slower worker can send another uncounted analyze heartbeat before it
    # moves on to inspection. That ends silence without claiming progress.
    p.wait_for_function("ctrl.delayed.length > 0")
    heartbeat = p.evaluate("""() => {
        const first = ctrl.delayed[0].data;
        return first.type === "progress" && first.stage === "analyze" && first.completed == null;
    }""")
    p.evaluate("ctrl.resume()")
    p.wait_for_selector('[data-phase="review"]')
    assert p.is_visible("#task-log:modal") and p.input_value("#log-preview") == during
    assert p.evaluate("document.activeElement.id === 'log-preview' && document.activeElement.selectionEnd === 28")
    p.click("#log-copy")
    assert p.evaluate("ctrl.copied") == during
    p.click("#log-refresh")
    latest = p.input_value("#log-preview")
    reason = "message" if heartbeat else "resumed"
    assert "state=review" in latest and f"wait.end reason={reason} kind=no_message duration_ms=6000" in latest
    assert "preview_single.ok" in latest and "review.ready" in latest
    assert p.evaluate("ctrl.timers.size") == 0
    p.keyboard.press("Escape")
    assert not p.locator("dialog:modal").count()

    # An invalid drop must not replace the diagnosis or the log.
    p.set_input_files("#file", {"name": "canary.xlsm", "mimeType": "", "buffer": b"broken"})
    assert snapshot(p, "#help-log") == latest
    p.keyboard.press("Escape")
    p.evaluate("ctrl.tick(50); ctrl.hold('make_blob')")
    p.click("#execute")
    p.wait_for_selector("html[data-held]")
    p.evaluate("ctrl.tick(30);ctrl.denied=true")
    p.click("#log-wait .copy-log")
    p.wait_for_selector("#log-manual")
    log = p.input_value("#log-preview")
    check_text(log)
    assert "op_ms=30000" in log and "step=make_blob" in log
    assert "confirmed=1" in log and "rules=" in log and "step=reread_source" in log
    assert all("step=" + s in log for s in ("recheck", "rewrite", "compress", "seal"))
    assert p.locator("#log-preview").evaluate("t => t.selectionStart === 0 && t.selectionEnd === t.value.length")
    assert not p.locator(".log-toast,.log-confirm").count()
    p.evaluate("ctrl.denied=false; ctrl.resume()")
    p.wait_for_selector('[data-phase="done"]')
    assert p.input_value("#log-preview") == log and p.is_visible("#task-log:modal")
    p.click("#log-refresh")
    result = p.input_value("#log-preview")
    assert "download.ready" in result and "download.requested" not in result and "status=applied" in result
    assert p.evaluate("audit.urls.size") == 1
    p.keyboard.press("Escape")
    with p.expect_download():
        p.click("#download")
    assert "download.requested" in snapshot(p, "#help-log")
    p.keyboard.press("Escape")
    p.click("#clear")
    assert not p.locator("#task-log, #help-log").count()
    assert p.evaluate("ctrl.trace.every(e => !('object' in e || 'data' in e || 'file' in e))")
    print("Log snapshots, privacy, background, cancellation, recovery and offline copy fallback OK", flush=True)


def check_watchdog(p, src):
    # Repeat equal counts and then advance by a single byte within the same rounded percentage.
    hold(p, src, "hash")
    p.evaluate("""() => {
      ctrl.signal({completed:2000,total:1000000});
      for(let i=0;i<3;i++){ctrl.tick(10);ctrl.signal({completed:2000,total:1000000})}
    }""")
    assert "没有新的进展" in p.inner_text("#log-wait")
    p.focus("#log-wait .copy-log")
    p.evaluate("ctrl.signal({completed:2001,total:1000000})")
    assert not p.locator("#log-wait").count()
    assert p.evaluate("document.activeElement.id") == "view-log"
    assert "进度已恢复" in p.inner_text(".processing [role=status]")
    p.evaluate("ctrl.tick(29);ctrl.signal({requestId:1,step:'canary'});ctrl.tick(1)")
    assert "未收到进度更新" in p.inner_text("#log-wait")
    p.click("#cancel")

    # The second preview has no reliable total. Repeated activity cannot show a fictitious percentage.
    hold(p, src, "preview", 4)
    p.evaluate("for(let i=0;i<6;i++){ctrl.tick(10);ctrl.signal()}")
    assert "用时较长" in p.inner_text("#log-wait")
    assert p.get_attribute("progress", "value") is None
    text = snapshot(p)
    assert "op=preview_single" in text and "wait=long_step" in text
    p.keyboard.press("Escape")
    p.click("#cancel")

    # Startup and generation have separate clocks. A queued reply after cancellation is inert.
    hold(p, src, "reread_source")
    p.evaluate("ctrl.tick(34)")
    p.click("#log-wait .copy-log")
    text = p.evaluate("ctrl.copied")
    assert "op=execute" in text and "step=reread_source" in text and "op_ms=34000" in text
    p.click("#cancel")
    p.evaluate("ctrl.resume()")
    text = snapshot(p, ".notice .view-log")
    assert "wait.end reason=cancelled" in text and "duration_ms=4000" in text and "download.ready" not in text
    p.keyboard.press("Escape")

    # A transport error while reviewing a live snapshot must preserve the selected text.
    hold(p, src, "validate")
    p.evaluate("ctrl.tick(30)")
    pending = snapshot(p)
    p.locator("#log-preview").evaluate("t => { t.focus(); t.setSelectionRange(3, 22) }")
    p.evaluate("ctrl.worker.onmessageerror(new MessageEvent('messageerror', {data:'canary-private'}))")
    p.wait_for_selector('[data-phase="error"]')
    assert p.is_visible("#task-log:modal") and p.input_value("#log-preview") == pending
    assert p.evaluate("document.activeElement.id === 'log-preview' && document.activeElement.selectionEnd === 22")
    assert p.evaluate("ctrl.timers.size === 0 && audit.urls.size === 0")
    p.click("#log-refresh")
    failed = p.input_value("#log-preview")
    check_text(failed)
    assert "wait.end reason=failed" in failed and "state=failed" in failed
    assert "origin=message_error code=RUNTIME" in failed and "last_step=validate" in failed
    p.keyboard.press("Escape")
    p.click(".notice .copy-log")
    assert p.evaluate("ctrl.copied") == failed

    # Flood the logger, including private/unrecognized payloads. Old samples are disposable.
    hold(p, src, "rewrite")
    p.evaluate("""() => {
        ctrl.signal({step:'canary-test'});
        for(let n=1;n<=900;n++) ctrl.signal({ordinal:500+n, step:n%2?'compress':'rewrite',
          object:'canary-worksheet',stats:{wasmBytes:20000000,stagingPeak:15000000,ms:n,hidden:'canary'}});
        ctrl.tick(36);
    }""")
    text = snapshot(p)
    check_text(text)
    assert "execute.begin" in text and "wait.begin" in text and "step=rewrite unit_no=1400" in text
    assert int(text.split("dropped=")[-1]) > 0 and text.count(" r=") <= 200
    p.keyboard.press("Escape")
    p.click("#cancel")
    assert p.evaluate("ctrl.timers.size") == 0
    assert "state=cancelled" in snapshot(p, ".notice .view-log")
    p.keyboard.press("Escape")

    # A recoverable, real engine refusal belongs to the same log as the subsequent successful attempt.
    p.evaluate("ctrl.hold('');audit.refuseOnce=true")
    p.set_input_files("#file", src)
    p.click("#execute")
    text = snapshot(p, ".review .view-log")
    check_text(text)
    assert "state=review" in text and "attempt=1" in text and "retry=1" in text
    assert "origin=engine code=CONFIRMATION_REQUIRED stage=validate recovery=confirm" in text
    assert p.evaluate("ctrl.timers.size") == 0
    p.keyboard.press("Escape")
    p.click("#execute")
    p.wait_for_selector('[data-phase="done"]')
    final = snapshot(p, "#help-log")
    assert final.split("task=")[1][:8] == text.split("task=")[1][:8]
    assert "attempt=2" in final and "code=CONFIRMATION_REQUIRED" in final and "state=done" in final
    assert "download.ready" in final and "result" in final
    p.keyboard.press("Escape")
    p.click("#clear")

    for kind, origin in [("create_error", "create_worker"), ("send_error", "post_message")]:
        p.evaluate("kind => ctrl.hold(kind)", kind)
        p.set_input_files("#file", src)
        p.wait_for_selector('[data-phase="error"]')
        text = snapshot(p, ".notice .view-log")
        check_text(text)
        assert "code=RUNTIME" in text and "origin=" + origin in text
        p.keyboard.press("Escape")
    p.evaluate("ctrl.hold('')")
    p.set_input_files("#file", {"name": "canary.xlsx", "mimeType": "", "buffer": b"PK"})
    p.wait_for_selector('[data-phase="error"]')
    p.click(".notice .copy-log")
    text = p.evaluate("ctrl.copied")
    check_text(text)
    assert "origin=engine code=CORRUPT stage=inspect" in text and "state=failed" in text
    p.click("#home")
    assert not p.locator("#task-log, #help-log").count()
    print("Stall detection, scope changes, log bounds and startup/engine failure OK", flush=True)
