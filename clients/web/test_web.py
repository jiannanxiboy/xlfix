"""Exercise the actual single-file application. Only synthetic files enter hosted tests."""
import argparse
import csv
import json
import shutil
import subprocess
import sys
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

from playwright.sync_api import sync_playwright
from test_logs import check_logs, check_watchdog, check_text, snapshot

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/experiments/wasm"))
from controls import tiny
from verify import BASE, MIB, native, require, sha

HTML = ROOT / "dist/xlfix-web.html"
URL = "https://xlfix.test/"
MONITOR = """
window.audit = {urls:new Set(), violations:0, jobs:0, previews:0, clicks:0, executions:0, valid:true};
addEventListener('securitypolicyviolation', () => audit.violations++);
addEventListener('click', e => {
    if (e.isTrusted && e.target.closest('#execute')) audit.clicks++;
}, true);
const make = URL.createObjectURL.bind(URL), revoke = URL.revokeObjectURL.bind(URL);
URL.createObjectURL = obj => {const u = make(obj); audit.urls.add(u); return u;};
URL.revokeObjectURL = u => {audit.urls.delete(u); revoke(u);};
window.Worker = class extends Worker {
    constructor(...args) {
        super(...args);
        this.addEventListener('message', ({data}) => {
            if (data.type === 'catalog')
                audit.rules = Object.fromEntries(data.data.rules.map(r => [r.id, r]));
            if (data.type === 'analysis' && audit.evidence) {
                const profile = data.data.performance;
                audit.valid &&= Boolean(profile) === (audit.evidence !== 'legacy');
                if (audit.evidence === 'malformed') profile.sheets = [null];
                if (audit.evidence === 'limited') profile.sheets = [];
                if (audit.evidence === 'no-storage') delete profile.storage;
                if (audit.evidence === 'invalid-storage') profile.storage = [{sheet:1,kind:'cells',compressed:-1}];
            }
        });
    }
    postMessage(m, ...args) {
        if (m.type === 'inspect') {
            audit.jobs++;
            audit.valid &&= m.collectPerformance === true;
            if (audit.evidence === 'legacy') {
                m = {...m};
                delete m.collectPerformance;
            }
        }
        if (m.type === 'plan' || m.type === 'execute')
            audit.valid &&= !('performance' in m || 'collectPerformance' in m);
        if (m.type === 'plan') {
            audit.previews++;
            audit.valid &&= !('goals' in m.selection.options);
        }
        if (m.type === 'execute') {
            audit.executions++;
            const {plan, confirmed_action_ids: ids} = m.payload;
            const needed = plan.actions.filter(a => a.requires_confirmation);
            const actual = new Set(ids);
            audit.valid &&= audit.executions === audit.clicks && ids.length === needed.length &&
                actual.size === ids.length && needed.every(a => actual.has(a.id));
            audit.confirmed = needed.map(a => a.rule).sort();
            // Simulate losing confirmation in transit after checking the real Web request.
            if (audit.refuseOnce) {
                audit.refuseOnce = false;
                m = {...m, payload: {...m.payload, confirmed_action_ids: []}};
            }
        }
        super.postMessage(m, ...args);
    }
};
"""


def fixture(folder, names=("LostName", "Q")):
    original = folder / "fixture.xlsx"
    tiny(original)
    source = folder / "canary-本机.xlsx"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    with ZipFile(original) as src, ZipFile(source, "x") as dest:
        for part in src.namelist():
            data = src.read(part)
            if part.endswith("sheet1.xml"):
                data = data.replace(b"<worksheet ", f'<worksheet xmlns:r="{rel}" '.encode(), 1)
                data = data.replace(b"<v>1</v>", b"<f>=3+4</f><v>1</v>", 1)
                data = data.replace(b"</worksheet>", b"<pageSetup copies='0'/>"
                                    b"<controls><control r:id='c'/></controls></worksheet>")
            if part == "xl/workbook.xml":
                definitions = "".join(f"<definedName name='{n}'>#REF!</definedName>" for n in names)
                data = data.replace(b"<definedNames>", b"<definedNames>" + definitions.encode())
            dest.writestr(part, data)
        # Inert placeholder from tests/rule_safety.rs, alongside an optional name deletion.
        dest.writestr("xl/worksheets/_rels/sheet1.xml.rels",
                      f'<Relationships><Relationship Id="c" Type="{rel}/control" '
                      'Target="../activeX/activeX1.xml"/></Relationships>')
        dest.writestr("xl/activeX/activeX1.bin", b"binary")
        dest.writestr("xl/activeX/activeX1.xml", f'<ocx xmlns:r="{rel}" r:id="o"/>')
        dest.writestr("xl/activeX/_rels/activeX1.xml.rels",
                      f'<Relationships><Relationship Id="o" Type="{rel}/oleObject" '
                      r'TargetMode="External" Target="C:\temp\mock.ocx"/></Relationships>')
    return source


def check_goals(page):
    require(page.evaluate("""() => [...document.querySelectorAll('.decision-row')].every(row => {
        const rule = audit.rules[row.dataset.rule];
        const button = row.querySelector('button.decision-detail[aria-haspopup=dialog]');
        const goals = row.querySelector('.decision-name + .goal-labels');
        const tags = [...row.querySelectorAll('.goal-hint [data-goal]')];
        const names = {recovery: "Recovery", startup: "Startup", style: "Style", runtime: "Runtime", size: "Size"};
        const descriptions = {recovery: "恢复打开", startup: "加快打开", style: "修复样式", runtime: "提升运行速度", size: "减小体积"};
        const colors = [...row.querySelectorAll('.goal-hint [data-goal] svg')].map(icon => getComputedStyle(icon).color);
        const info = row.querySelector('.decision-info').getBoundingClientRect();
        return button && goals && !goals.querySelector('[title]') &&
            button.getAttribute('aria-describedby') === row.querySelector('.decision-detail + [role=tooltip]')?.id &&
            button.querySelector('.decision-count') && !button.querySelector('.decision-name, .goal-labels') &&
            colors.length === tags.length && new Set(colors).size === tags.length &&
            colors.every(color => color !== getComputedStyle(button).color) &&
            tags.length === rule.goals.length && tags.every((tag, i) => {
                const style = getComputedStyle(tag), rect = tag.getBoundingClientRect();
                const goal = rule.goals[i], hint = tag.closest('.goal-hint');
                const tip = document.getElementById(hint.getAttribute('aria-describedby'));
                return tag.dataset.goal === goal && tag.textContent.trim() === names[goal] &&
                    hint.tabIndex === 0 && hint.getAttribute('aria-label') === names[goal] &&
                    tip === hint.nextElementSibling && tip?.matches('[role=tooltip]:lang(zh-CN)') &&
                    tip.textContent.trim() === descriptions[goal] && tip.childElementCount === 0 &&
                    (!row.getClientRects().length || (rect.width > 0 && rect.right <= info.left)) &&
                    parseFloat(style.borderRadius) > 0 && style.backgroundColor !== 'rgba(0, 0, 0, 0)' &&
                    parseFloat(style.fontSize) < parseFloat(getComputedStyle(row).fontSize);
            });
    })"""), "Expected compact English goal tags with individual text-only Chinese tooltips and a separate detail count")


def wait(page, state):
    page.wait_for_function("s => [s,'error'].includes(document.querySelector('.app')?.dataset.phase)", arg=state)
    require(page.locator(".app").get_attribute("data-phase") == state, "Unexpected state, expected " + state)
    require(page.locator(".privacy-note").count() == int(state in ("idle", "error")),
            "Privacy notice belongs on the start screen only")
    if state == "idle":
        require(page.inner_text(".privacy-note").strip() == "仅在本机处理，原件保持不变", "Missing privacy notice")
    if state == "review":
        page.wait_for_selector("#execute")
        require(not page.locator("#clear, #selection-summary").count(), "Redundant review controls")
        require(page.evaluate("""() => [...document.querySelectorAll('.decision-row')].every(row => {
            const rule = audit.rules[row.dataset.rule];
            return rule && row.querySelector('[role=checkbox]').getAttribute('aria-checked') === String(!rule.optional)
                && row.closest('[data-section]').dataset.section.startsWith(rule.optional ? '可选' : '建议')
                && !!row.querySelector('.risk-hint .risk-icon') === (rule.risk === 'lossy');
        })"""), "Default selection, section or warning differs from the engine catalog")
        require(not page.locator('[id^="goal-"], .goal-options, #reset-options').count(), "Goal filters remain")
    if state in ("review", "done"):
        require(not page.locator("#advanced, #settings, #singles").count() and
                "高级选项" not in page.inner_text("main"), "Unexpected options outside the detail dialog")
        check_goals(page)
        require("仅在本机处理" not in page.inner_text("main"), "Repeated privacy notice")
    if state in ("idle", "review"):
        require(not page.locator(".mode, [role=radiogroup]").count(), "Unexpected mode selector")


def clean(page):
    wait(page, "idle")
    require(page.evaluate("""() => !audit.urls.size && !document.querySelector('[download]') &&
        !document.getElementById('file').files.length && !document.getElementById('app').innerHTML.includes('canary')"""),
        "Residual name, input or object URL")


@contextmanager
def run(pw, entry, channel, hosted=False):
    browser = pw.chromium.launch(channel=channel or None)
    try:
        ctx = browser.new_context(offline=not hosted, accept_downloads=True, color_scheme="light",
                                  has_touch=hosted)
        ctx.add_init_script(MONITOR)
        events = []

        def route(r):
            if hosted and r.request.url == URL and r.request.is_navigation_request():
                r.fulfill(path=entry, content_type="text/html; charset=utf-8",
                          headers={"Content-Security-Policy": "frame-ancestors 'none'"})
            elif r.request.url.startswith(("http:", "https:")):
                r.abort()
            else:
                r.continue_()

        ctx.route("**/*", route)
        ctx.on("request", lambda r: events.append((r.method, r.url == URL, r.resource_type))
               if r.url.startswith(("http:", "https:")) else None)
        ctx.on("serviceworker", lambda _: events.append("serviceworker"))
        ctx.on("page", lambda p: p.on("websocket", lambda _: events.append("socket")))
        def on_console(msg):
            # Edge opens its own downloads hub for a long download. Its unused
            # CSS preloads report warnings on the context, outside our page.
            if (msg.type == "warning" and msg.location["url"].startswith("edge://downloads-hub/")
                    and msg.text.startswith("The resource edge://downloads-hub/") and ".css was preloaded" in msg.text):
                return
            events.append("console")

        ctx.on("console", on_console)
        p = ctx.new_page()
        p.on("pageerror", lambda _: events.append("pageerror"))
        p.set_default_timeout(90000)
        p.goto(URL if hosted else entry.as_uri())
        wait(p, "idle")
        require(p.evaluate("navigator.onLine") == hosted, "Network state")
        require(events == ([("GET", True, "document")] if hosted else []), "Extra boot requests")
        events.clear()
        yield p
        require(not p.evaluate("audit.violations"), "CSP violation")
        require(p.evaluate("audit.valid && audit.executions === audit.clicks"), "Unexpected goal filter or confirmation")
        if hosted:
            require(not ctx.cookies() and p.evaluate("""async () => !localStorage.length && !sessionStorage.length &&
                !(await indexedDB.databases()).length && !(await caches.keys()).length &&
                !(await navigator.serviceWorker.getRegistrations()).length"""), "Unexpected origin storage")
        p.close()
        ctx.close()
        require(not events, f"Unexpected network, log or page error: {events[:3]}")
        print("Passed", "simulated HTTPS" if hosted else "offline", browser.version, flush=True)
    finally:
        browser.close()


def download(p, dest, *, check_log=False, windowed=False):
    p.click("#execute")
    require(not p.locator("dialog:modal").count(), "Unexpected confirmation step")
    wait(p, "done")
    require(p.evaluate("audit.urls.size") == 1, "Expected only download URL")
    if check_log or windowed:
        text = snapshot(p, "#help-log")
        check_text(text)
        require("state=done" in text and "download.ready" in text, "Missing final state")
        if windowed:
            require("io=windowed" in text and "step=reset_window" in text and "step=make_blob" in text,
                    "Large-file trace")
        if dest.suffix == ".xls":
            require("step=biff_container" in text and "step=biff " in text, "Missing XLS analysis checkpoints")
            if "rebuild-biff:" in text:
                require("step=biff_rebuild" in text and "step=sheet_write" in text, "Missing XLS rewrite steps")
        p.keyboard.press("Escape")
    with p.expect_download() as pending:
        p.click("#download")
    pending.value.save_as(dest)
    p.click("#clear")
    clean(p)
    return pending.value.suggested_filename


def replace_by_drop(p, src, other):
    jobs = p.evaluate("audit.jobs")
    p.locator("#drop").drop({"files": src})
    wait(p, "review")
    choice = p.locator("[data-rule=dead-names] [role=checkbox]")
    choice.click()
    p.click("[data-rule=dead-names] .decision-detail")
    p.locator(".modal-head").drop({"files": other})
    require(p.is_visible("dialog:modal#action-detail"), "Drop dismissed an open detail dialog")
    p.keyboard.press("Escape")
    transfer = p.evaluate_handle("""() => {
        const d = new DataTransfer();
        d.items.add(new File(["x"], "test.xlsx"));
        return d;
    }""")
    p.dispatch_event(".file-row", "dragover", {"dataTransfer": transfer})
    require(p.is_visible(".drop-overlay"), "Missing drop hint")
    p.dispatch_event(".file-row", "dragleave", {"dataTransfer": transfer})
    transfer.dispose()
    require(not p.locator(".drop-overlay").count(), "Drop hint remained after leaving the page")
    p.locator(".file-row").drop({"files": [src, other]})
    require("一个工作簿" in p.inner_text("[role=alert]") and choice.get_attribute("aria-checked") == "true",
            "Rejected drop cleared the current choices")

    p.locator(".top").drop({"files": other})
    wait(p, "review")
    require(p.inner_text("#page-title") == other.name and not choice.count()
            and not p.locator(".drop-overlay, [role=alert]").count() and p.evaluate("audit.urls.size") == 1,
            "Review drop retained the previous workbook")
    p.click("#execute")
    wait(p, "done")
    url = p.get_attribute("#download", "href")
    p.click("#help")
    p.locator("#help-title").drop({"files": src})
    require(p.is_visible("dialog:modal #help-title"), "Drop dismissed help")
    p.keyboard.press("Escape")
    p.locator(".outcome").drop({"files": {"name": "wrong.txt", "mimeType": "text/plain", "buffer": b"x"}})
    require("XLSX" in p.inner_text("[role=alert]") and p.get_attribute("#download", "href") == url
            and p.evaluate("u => audit.urls.has(u)", url), "Rejected drop lost the pending download")

    p.locator("#download").drop({"files": src})
    wait(p, "review")
    require(p.inner_text("#page-title") == src.name and not p.locator("#download, .drop-overlay, [role=alert]").count()
            and p.evaluate("u => !audit.urls.has(u) && audit.urls.size === 1", url)
            and p.evaluate("audit.jobs") == jobs + 3, "Result drop retained the old download or repeated analysis")


def wrapped_goals(p, src):
    p.set_viewport_size({"width": 320, "height": 680})
    p.set_input_files("#file", src)
    wait(p, "review")
    row = p.locator("[data-rule=blank-styles]")
    for name in ("Size", "Startup", "Runtime"):
        trigger = f".goal-hint[aria-label={name}]"
        row.locator(trigger).hover(timeout=3000)
        tip = row.locator(trigger + " + [role=tooltip]")
        tip.wait_for(state="visible", timeout=3000)
        require(tip.evaluate("""el => {
            const box = el.getBoundingClientRect(), group = el.closest('.goal-labels').getBoundingClientRect();
            return box.bottom <= group.top || box.top >= group.bottom;
        }"""), "A tooltip covered another goal on a narrow screen")
    p.click("#home")
    clean(p)


def check_action_button(p, selector, desktop_height):
    """Check the same action with compact pointer controls and larger touch targets."""
    button = p.locator(selector)
    height, touch, fits = button.evaluate("""el => [
        el.offsetHeight, matchMedia('(pointer: coarse)').matches,
        el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight
    ]""")
    require(height >= 44 if touch else height == desktop_height, f"Unexpected {selector} height: {height}")
    require(fits, f"Clipped button content: {selector}")
    ratio = button.evaluate("""el => {
        const style = getComputedStyle(el);
        const ctx = document.createElement("canvas").getContext("2d", {willReadFrequently: true});
        function luminance(color) {
            ctx.fillStyle = color;
            ctx.fillRect(0, 0, 1, 1);
            const [r, g, b] = Array.from(ctx.getImageData(0, 0, 1, 1).data, v => v / 255)
                .map(x => x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
            return 0.2126 * r + 0.7152 * g + 0.0722 * b;
        }
        const fg = luminance(style.color), bg = luminance(style.backgroundColor);
        return (Math.max(fg, bg) + 0.05) / (Math.min(fg, bg) + 0.05);
    }""")
    require(ratio >= 4.5, f"Insufficient button contrast for {selector}: {ratio:.2f}")


def check_report_layout(p):
    """The floating directory only gets the space outside the full report column."""
    problem = p.evaluate("""() => {
        const header = document.querySelector('.file-row').getBoundingClientRect();
        const rail = document.querySelector('.perf-side').getBoundingClientRect();
        const gutter = parseFloat(getComputedStyle(document.querySelector('.app')).getPropertyValue('--gutter'));
        if ((rail.width > 0) !== (header.left >= 176 + 2 * gutter)) return 'incorrect sidebar visibility';
        if (rail.width && (rail.left < gutter || rail.right > header.left - gutter)) return 'sidebar outside margin';
        for (const el of document.querySelectorAll('.perf-projects, .performance article')) {
            const r = el.getBoundingClientRect();
            if (r.left !== header.left || r.right !== header.right) return 'report shifted or narrowed';
        }
    }""")
    require(not problem, f"Report layout at {p.viewport_size}: {problem}")


def follow_action(p, rule, *, keyboard=False):
    """A diagnostic shortcut only navigates. Opening details is a separate plan action."""
    link = p.locator(f'.perf-actions button[data-rule="{rule}"]')
    title = link.inner_text().strip()
    require(not link.get_attribute("aria-haspopup") and "处理方案" in link.get_attribute("aria-label"),
            "Shortcut should announce the plan, not a dialog")
    if keyboard:
        link.press("Enter")
    elif p.evaluate("navigator.maxTouchPoints"):
        link.tap()
    else:
        link.click()
    require(p.get_attribute("#plan-tab", "aria-pressed") == "true" and
            p.get_attribute("#diagnosis-tab", "aria-pressed") == "false" and
            not p.locator(".performance, dialog:modal, #action-detail").count(), "Expected plan without a dialog")
    row = p.locator(f'.decision-row[data-rule="{rule}"]')
    require(row.locator(".decision-name").inner_text().strip() == title and row.evaluate("""el => {
        const r = el.getBoundingClientRect(), footer = document.querySelector('.review-footer');
        return document.activeElement === el && r.top >= 0 &&
            r.bottom <= Math.min(innerHeight, footer.getBoundingClientRect().top) + 1;
    }"""), f"Expected visible, focused plan row for {rule}")
    return row


def check_review_switch(p):
    """The plan defines the header geometry, even if only the report needs a scrollbar."""
    def positions():
        return p.evaluate("""async () => {
            // Let the filename's ResizeObserver finish clamping after a viewport change.
            await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
            return ['.file-row', '#page-title', '.file-meta', '#plan-tab', '#diagnosis-tab'].map(s => {
                const r = document.querySelector(s).getBoundingClientRect();
                return [r.x, r.y, r.width, r.height];
            });
        }""")

    plan = positions()
    for tab in ("diagnosis", "plan"):
        button = p.locator("#" + tab + "-tab")
        button.click()
        current = positions()
        require(button.get_attribute("aria-pressed") == "true" and
                p.locator(".performance").count() == int(tab == "diagnosis") and
                p.locator("#execute").count() == int(tab == "plan"), "Expected separate review views")
        require(current == plan, f"Review header moved on {tab} at {p.viewport_size}: {plan} -> {current}")
        require(p.evaluate("document.documentElement.scrollWidth <= innerWidth"), "Review overflow")
        if tab == "diagnosis":
            check_report_layout(p)


def narrow_review(p, src):
    """A long workbook name must not hide the controls or change the download name."""
    p.set_viewport_size({"width": 320, "height": 620})
    name = "年度预算汇总-" + "QuarterlyForecast" * 5 + ".xlsx"
    p.set_input_files("#file", {"name": name, "mimeType": "", "buffer": src.read_bytes()})
    wait(p, "review")
    for width in (1280, 1000, 851, 850, 641, 640, 375, 320):
        p.set_viewport_size({"width": width, "height": 620})
        check_review_switch(p)
        if width == 1280:
            require(p.locator("[data-rule=copies]").evaluate("row => row.offsetHeight === 42"),
                    "Expected a compact single-line repair row")
    for container, full_name in [("#page-title", name), (".output-file", name[:-5] + "-修复.xlsx")]:
        if container == ".output-file":
            p.click("#execute")
            wait(p, "done")
            require(p.get_attribute("#download", "download") == full_name, "Truncated download name")
        text = p.locator(container + " .workbook-name bdi")
        button = p.locator(container + " .workbook-name button")
        button.wait_for(timeout=3000)
        require(text.text_content() == full_name and text.evaluate("el => el.scrollHeight > el.clientHeight"),
                "Long filename should start collapsed")
        button.press("Enter")
        require(button.get_attribute("aria-expanded") == "true" and
                text.evaluate("el => el.scrollHeight <= el.clientHeight + 1") and
                p.evaluate("document.documentElement.scrollWidth <= innerWidth"), "Full name inaccessible")
        if container == "#page-title":
            check_review_switch(p)
            require(button.get_attribute("aria-expanded") == "true", "Switching collapsed the filename")
        button.press("Space")
        require(button.get_attribute("aria-expanded") == "false", "Filename did not collapse")
        if container == "#page-title":
            button.press("Enter")
            p.set_viewport_size({"width": 1440, "height": 850})
            button.wait_for(state="detached", timeout=3000)
            p.set_viewport_size({"width": 320, "height": 620})
            button.wait_for(timeout=3000)
            require(button.get_attribute("aria-expanded") == "false", "Stale filename state after resize")
            p.locator("[data-rule=dead-names] .decision-detail").focus()
            p.keyboard.press("Tab")
            require(p.evaluate("""() => {
                const el = document.activeElement, r = el.getBoundingClientRect();
                return el.closest('[data-rule=unused-names]') &&
                    el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
            }"""), "The sticky footer covered the focused checkbox")
    p.click("#home")
    clean(p)


def interactions(p, folder, src):
    p.set_viewport_size({"width": 375, "height": 760})
    check_action_button(p, "#choose", 32)
    require(not p.inner_text(".top").strip() and p.get_attribute("#help", "aria-label") == "使用帮助",
            "Expected accessible icon-only navigation")
    github = p.get_by_role("link", name="在 GitHub 查看源码（新标签页）")
    require(github.is_visible() and github.get_attribute("href") == "https://github.com/jiannanxiboy/xlfix"
            and github.get_attribute("target") == "_blank"
            and {"noopener", "noreferrer"} <= set(github.get_attribute("rel").split()), "GitHub link")
    p.click("#help")
    require(p.is_visible("dialog:modal #help-title"), "Help icon did not open help")
    p.locator(".help-content").evaluate("el => el.scrollTop = el.scrollHeight")
    require(p.get_by_role("button", name="关闭帮助").evaluate(
        "el => el.getBoundingClientRect().top >= 0"), "Scrolling help lost its close button")
    p.keyboard.press("Escape")
    p.locator(".nav nav button").last.click()
    require(p.locator(".app.dark").count() == 1, "Theme")
    p.set_input_files("#file", {"name": "broken.xlsx", "mimeType": "", "buffer": b"PK"})
    wait(p, "error")
    p.evaluate("""() => {
        const d = new DataTransfer();
        for (const n of ["a", "b"]) d.items.add(new File(["x"], n + ".xlsx"));
        window.dispatchEvent(new DragEvent("drop", {dataTransfer: d, cancelable: true}));
    }""")
    require("一个工作簿" in p.inner_text("[role=alert]"), "Multiple files")
    p.set_input_files("#file", src)
    wait(p, "review")
    require(not github.count(), "The GitHub link belongs on the home screen only")
    require(not p.locator(".workbook-name button").count(), "Unexpected short-name control")
    check_action_button(p, "#execute", 32)
    require(p.get_attribute("#execute", "aria-describedby") == "confirm-note" and
            p.is_visible("#confirm-note"), "Missing selected-risk notice")
    repair = p.locator('[data-section="建议修复"] .section-toggle [role=checkbox]')
    require(repair.get_attribute("aria-checked") == "true", "Repairs selected by default")
    copies = p.locator("[data-rule=copies]")
    copies.locator(".decision-name").click()
    require(repair.get_attribute("aria-checked") == "mixed" and
            copies.locator("[role=checkbox]").get_attribute("aria-checked") == "false"
            and not p.locator("dialog:modal").count(), "Rule name should only toggle its checkbox")
    before = p.evaluate("[audit.jobs, audit.previews, audit.executions]")
    p.click("#diagnosis-tab")
    follow_action(p, "copies", keyboard=not p.evaluate("navigator.maxTouchPoints"))
    p.keyboard.press("Tab")
    require(copies.locator("[role=checkbox]").evaluate(
        "el => document.activeElement === el && el.getAttribute('aria-checked') === 'false'") and
        repair.get_attribute("aria-checked") == "mixed" and
        p.evaluate("[audit.jobs, audit.previews, audit.executions]") == before, "Jump changed focus order or plan")
    copies.click(position={"x": 175, "y": 6})
    require(repair.get_attribute("aria-checked") == "true" and not p.locator("dialog:modal").count(),
            "Blank row space should toggle the rule")
    copies.locator(".decision-count").click()
    require(p.locator("dialog:modal#action-detail").count() == 1, "Native modal")
    check_action_button(p, "#apply-details", 28)
    require(p.locator(".detail-row bdi").inner_text() == "First", "Case-preserving worksheet name")
    p.click("#technical")
    require("sheet1.xml" in p.inner_text(".technical"), "Technical details")
    p.click(".detail-row [role=checkbox]")
    p.keyboard.press("Escape")
    require(p.evaluate("document.activeElement.matches('.decision-detail')"), "Restore focus")
    require(p.get_attribute('[data-rule=copies] [role=checkbox]', "aria-checked") == "true", "Discard draft")
    row = p.locator("[data-rule=dead-names]")
    tips = [
        (".goal-hint[aria-label=Startup]", ".goal-hint [data-goal=startup]", "加快打开"),
        (".goal-hint[aria-label=Size]", ".goal-hint [data-goal=size]", "减小体积"),
        (".risk-hint", ".risk-icon", "其他工作簿或手动导航\n可能仍在使用这些名称。"),
        (".decision-detail", ".decision-count", "查看明细"),
    ]
    box = row.locator("[role=checkbox]")
    previews = p.evaluate("audit.previews")
    touch = p.evaluate("navigator.maxTouchPoints")
    if not touch:
        for trigger, target, expected in tips:
            row.locator(target).first.hover()
            tip = row.locator(trigger + " + [role=tooltip]")
            tip.wait_for(state="visible", timeout=3000)
            require(row.locator("[role=tooltip]:visible").all_inner_texts() == [expected],
                    "Unexpected tooltip content for " + target)
            require(tip.evaluate("""el => el.getBoundingClientRect().left >= 0 &&
                el.getBoundingClientRect().right <= document.body.clientWidth"""), "Clipped tooltip")
            if trigger == ".decision-detail":
                require(tip.evaluate("""el => {
                    const r = el.getBoundingClientRect()
                    return !el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))
                }"""), "Detail hint must allow clicking the adjacent rule")
        row.locator(".decision-name").hover()
        row.locator("[role=tooltip]:visible").wait_for(state="hidden", timeout=3000)
    box.focus()
    for trigger, _, expected in tips:
        p.keyboard.press("Tab")
        require(row.locator(trigger).evaluate("el => el === document.activeElement") and
                row.locator("[role=tooltip]:visible").all_inner_texts() == [expected],
                "Wrong keyboard tooltip for " + trigger)
        p.keyboard.press("Escape")
        require(not row.locator("[role=tooltip]:visible").count() and not p.locator("dialog:modal").count(),
                "Dismiss tooltip")
    for selector in (".risk-icon", ".detail-arrow"):
        icon = row.locator(selector).first
        if touch:
            icon.tap()
        else:
            icon.click()
        require(p.is_visible("dialog:modal#action-detail") and "其他工作簿" in p.inner_text(".detail-warning")
                and p.locator(".modal-head .goal-hint").all_inner_texts() == ["Startup", "Size"],
                "Missing goals or touch-accessible explanation")
        if selector == ".detail-arrow":
            p.locator(".modal-head").get_by_role("button", name="关闭", exact=True).focus()
            for expected in ("加快打开", "减小体积"):
                p.keyboard.press("Tab")
                require(p.locator(".modal-head [role=tooltip]:visible").all_inner_texts() == [expected],
                        "Detail goals should have separate Chinese tooltips")
            p.keyboard.press("Escape")
            require(p.is_visible("dialog:modal#action-detail"), "Dismissing a goal tooltip closed the dialog")
        p.keyboard.press("Escape")
    require(box.get_attribute("aria-checked") == "false" and p.evaluate("audit.previews") == previews,
            "Opening details changed the plan")
    goal = row.locator(".goal-hint [data-goal]").first
    if touch:
        goal.tap()
    else:
        goal.click()
    require(box.get_attribute("aria-checked") == "true" and not p.locator("dialog:modal").count(),
            "Goal tag should toggle the rule like its name")
    require(p.inner_text("#execute").strip() == "生成副本", "Direct copy")
    p.locator('[data-rule="copies"] [role=checkbox]').click()
    require(repair.get_attribute("aria-checked") == "mixed", "Partial repair selection")
    repair.press("Space")
    require(repair.get_attribute("aria-checked") == "true", "Select all repairs by keyboard")
    repair.click()
    require(repair.get_attribute("aria-checked") == "false" and box.get_attribute("aria-checked") == "true",
            "Clearing a section affected another section")
    detail = "[data-rule=dead-names] .decision-detail"
    count = "[data-rule=dead-names] .decision-count"
    p.click(detail)
    require(p.get_attribute("#action-detail #singles", "aria-checked") == "false", "Expected standard scope")
    require(p.get_attribute(".detail-row [role=checkbox]", "aria-checked") == "true", "Expected original choice")
    p.click("#singles")
    require("2 个名称" in p.inner_text(".modal-list") and p.inner_text(count) == "1 个名称", "Scope draft leaked")
    require(p.get_attribute(".detail-row [role=checkbox]", "aria-checked") == "false", "New scope pre-selected")
    p.keyboard.press("Escape")
    require(p.inner_text(count) == "1 个名称" and box.get_attribute("aria-checked") == "true", "Lost choice on Esc")
    p.click(detail)
    require(p.get_attribute("#singles", "aria-checked") == "false", "Esc retained draft")
    p.click("#singles")
    p.click("#apply-details")
    require(p.inner_text(count) == "2 个名称" and not p.locator("#singles").count(), "Scope did not commit")
    require(box.get_attribute("aria-checked") == "false", "Expanded name scope reused the old selection")
    require(p.get_attribute('[data-rule=copies] [role=checkbox]', "aria-checked") == "false", "Keep valid choices")
    require(p.is_enabled("#execute") and "生成原样副本" in p.inner_text("#execute"), "Empty plan copy")
    require(not p.locator("#confirm-note").count() and not p.get_attribute("#execute", "aria-describedby"),
            "Unselected risks should not trigger a notice")
    p.click(detail)
    require(p.get_attribute("#singles", "aria-checked") == "true", "Committed name scope lost")
    p.click("#singles")
    require(p.get_attribute(".detail-row [role=checkbox]", "aria-checked") == "true", "Prior choice was forgotten")
    p.get_by_role("button", name="取消", exact=True).click()
    require(p.inner_text(count) == "2 个名称", "Cancel changed the plan")
    require(p.evaluate("audit.jobs") == 2, "Changing name scope repeated the analysis")
    require(p.evaluate("document.documentElement.scrollWidth <= innerWidth"), "Narrow layout overflow")
    unchanged = folder / "unchanged.xlsx"
    require(download(p, unchanged).endswith("-副本.xlsx"), "Unmodified output name")
    require(sha(unchanged) == sha(src), "Excluded changes must not run")
    require(p.evaluate("audit.confirmed") == [], "Excluded actions were confirmed")
    p.set_input_files("#file", src)
    wait(p, "review")
    require(box.get_attribute("aria-checked") == "false", "Optional selection carried over")
    p.click("[data-rule=dead-names] .decision-detail")
    require(p.get_attribute("#singles", "aria-checked") == "false", "New job retained single-character scope")
    p.click(".detail-row [role=checkbox]")
    p.click("#apply-details")
    selected = folder / "selected.xlsx"
    require(download(p, selected).endswith("-修复与优化.xlsx"), "Combined output name")
    require(p.evaluate("audit.confirmed") == ["control", "dead-names"], "Missing mixed confirmations")
    with ZipFile(selected) as z:
        names = z.read("xl/workbook.xml")
        require(b"LostName" not in names and b"name='Q'" in names, "Incorrect default name removal")
    replace_by_drop(p, src, folder / "fixture.xlsx")
    dest = folder / "download.xlsx"
    require(download(p, dest).endswith("-修复.xlsx"), "Repair output name")
    require(p.evaluate("audit.confirmed") == ["control"], "Default repair confirmation")
    with ZipFile(dest) as z:
        require(b"<controls>" not in z.read("xl/worksheets/sheet1.xml"), "Default control repair missing")
        require(b"copies='1'" in z.read("xl/worksheets/sheet1.xml"), "Repair missing")
        require(b"<f>3+4</f>" in z.read("xl/worksheets/sheet1.xml"), "Formula not repaired")
        require(b"LostName" in z.read("xl/workbook.xml"), "Unselected optional change ran")
    return sha(dest)


def single_only(p, folder):
    case = folder / "single"
    case.mkdir()
    src = fixture(case, names=("Q",))
    p.set_input_files("#file", src)
    wait(p, "review")
    row = "[data-rule=dead-names]"
    require(p.is_disabled(row + " [role=checkbox]") and "仅含单字符" in p.inner_text(row),
            "Single-only candidate must be discoverable but initially inactive")
    p.click(row + " .decision-detail")
    require(not p.locator(".detail-row").count(), "Unexpected standard action")
    p.click("#singles")
    p.click(".detail-row [role=checkbox]")
    p.click("#apply-details")
    require(p.get_attribute(row + " [role=checkbox]", "aria-checked") == "true" and
            not p.locator("[data-rule=unused-names]").count(), "Duplicate or missing name action")
    p.click("#execute")
    wait(p, "done")
    require(p.evaluate("audit.confirmed") == ["control", "dead-names"], "Wrong confirmation for single name")
    p.click(".outcome summary")
    p.click(row + " .decision-detail")
    require(not p.locator("#singles, .detail-row [role=checkbox]").count(), "Editable result scope")
    p.keyboard.press("Escape")
    with p.expect_download() as pending:
        p.click("#download")
    dest = case / "out.xlsx"
    pending.value.save_as(dest)
    with ZipFile(dest) as z:
        require(b"name='Q'" not in z.read("xl/workbook.xml"), "Single-character name was not removed")
    p.click("#home")
    clean(p)
    print("Single-only name scope, applied action and read-only result OK", flush=True)


def many_links(p, folder):
    """Exercise the real ZIP, engine, SDK, filtered draft, result and downloaded XML."""
    original = folder / "source.xlsx"
    tiny(original)
    path = folder / "many.xlsx"
    ids = range(1, 1001)
    names = "".join(f'<sheetName val="Data{i}"/>' for i in range(500))
    records = "".join(f'<sheetData sheetId="{i}"/>' for i in range(500))
    cache = ('<externalLink xmlns:r="urn:relationships"><externalBook r:id="actual">'
             f'<sheetNames>{names}</sheetNames><sheetDataSet>{records}</sheetDataSet>'
             '</externalBook></externalLink>')
    refs = "".join(f'<externalReference r:id="e{i}"/>' for i in ids)
    rels = "".join(f'<Relationship Id="e{i}" Type="urn:/externalLink" '
                   f'Target="externalLinks/externalLink{i}.xml"/>' for i in ids)
    rows = "".join(f'<row r="{i}"><c r="A{i}"><f>[{i}]Data0!A1</f></c></row>' for i in ids)
    with ZipFile(original) as src, ZipFile(path, "x", compression=ZIP_DEFLATED) as z:
        for part in src.namelist():
            xml = src.read(part).decode()
            if part == "xl/workbook.xml":
                xml = xml.replace("</sheets>", f"</sheets><externalReferences>{refs}</externalReferences>")
            if part == "xl/_rels/workbook.xml.rels":
                xml = xml.replace("</Relationships>", rels + "</Relationships>")
            if part.endswith("sheet1.xml"):
                xml = f'<worksheet><sheetData>{rows}</sheetData></worksheet>'
            z.writestr(part, xml)
        for i in ids:
            name = f'externalLink{i}.xml'
            z.writestr("xl/externalLinks/" + name, cache)
            z.writestr("xl/externalLinks/_rels/" + name + ".rels",
                       '<Relationships><Relationship Id="other" Type="urn:/externalLinkPath" '
                       'TargetMode="External" Target="wrong.xlsx"/>'
                       '<Relationship Id="actual" Type="urn:/externalLinkPath" TargetMode="External" '
                       f'Target="https://never.test/private/%E8%A1%A8%20{i:04}.xlsx?token=hidden"/></Relationships>')
    before = p.evaluate("audit.jobs")
    p.set_input_files("#file", path)
    wait(p, "review")
    link = "[data-rule=compact-links]"
    p.wait_for_selector(link)
    require(p.locator(".decision-row").count() == 1 and "1,000" in p.inner_text(link), "Flat action list")
    require(not p.locator(".section-toggle").count(), "Duplicate select-all for a single rule")
    p.click(link + " .decision-detail")
    require(p.locator(".detail-row").count() == 24, "Unbounded detail rendering")
    viewport = p.viewport_size
    p.set_viewport_size({"width": 375, "height": 760})
    require(p.locator("#select-matches").evaluate("""button =>
        button.scrollWidth <= button.clientWidth &&
        button.getBoundingClientRect().right <= button.closest('dialog').getBoundingClientRect().right
    """), "Clipped bulk selection in the narrow detail dialog")
    p.set_viewport_size(viewport)
    require("499,000" in p.inner_text(".modal-footer"), "Wrong aggregate")
    require("表 0001.xlsx" in p.inner_text(".modal-list"), "Link relationship or URI decoding")
    require(not any(s in p.inner_text(".modal-list") for s in ("wrong", "private", "never.test", "token", ".xml")),
            "Sensitive/technical data visible")
    p.locator(".detail-row [role=checkbox]").first.click()
    p.click('[aria-label="下一页"]')
    p.locator(".detail-row [role=checkbox]").first.click()
    p.click("#excluded")
    require(p.locator(".detail-row").count() == 2, "Cross-page selection")
    p.click("#excluded")
    require(p.locator(".detail-row").count() == 24, "Clearing the exclusion filter should restore the page")
    p.click("#excluded")
    p.fill("input[type=search]", "no-such-link")
    p.get_by_role("button", name="清除筛选").click()
    require(p.locator(".detail-row").count() == 24 and p.get_attribute("#excluded", "aria-checked") == "false"
            and p.evaluate("document.activeElement.matches('input[type=search]') && !document.activeElement.value"),
            "Clear filters should restore the list and focus search")
    p.fill("input[type=search]", "表 1000.xlsx")
    require(p.locator(".detail-row").count() == 1, "Search by decoded name")
    p.click("#select-matches")
    p.click("#apply-details")
    require(p.get_attribute(link + " [role=checkbox]", "aria-checked") == "mixed", "Partial checkbox")
    require("997 / 1,000" in p.inner_text(link), "Filtered selection scope")
    p.click(link + " .decision-detail")
    require(not p.locator("#singles").count(), "Name option in link details")
    p.click("#select-matches")
    p.keyboard.press("Escape")
    require("997 / 1,000" in p.inner_text(link), "Lost choices on dismiss")
    require(p.evaluate("audit.jobs") == before + 1, "Re-analysis when editing details")
    p.click("#execute")
    wait(p, "done")
    p.click(".outcome summary")
    check_goals(p)
    require("997" in p.inner_text(link) and p.is_visible(link + " .goal-hint"), "Applied scope or goals")
    text = snapshot(p, "#help-log")
    check_text(text)
    require("compact-links:997" in text and not any(name in text for name in
            ("token=hidden", "never.test", "externalLink", "wrong.xlsx", "表 1000", "sheetName", "Data0")),
            "Link names or paths reached the processing log")
    p.keyboard.press("Escape")
    p.click(link + " .decision-detail")
    require(not p.locator(".detail-row [role=checkbox], .section-toggle").count(), "Editable applied actions")
    p.keyboard.press("Escape")
    with p.expect_download() as pending:
        p.click("#download")
    require(pending.value.suggested_filename.endswith("-优化.xlsx"), "Optimization output name")
    out = folder / "many-result.xlsx"
    pending.value.save_as(out)
    with ZipFile(out) as z:
        untouched = {i for i in ids if z.read(f"xl/externalLinks/externalLink{i}.xml") == cache.encode()}
        require(untouched == {1, 25, 1000}, "Wrong cache exclusions")
    p.click("#clear")
    clean(p)
    print("1,000 external links, scoped selection, 997 applied and 3 untouched OK", flush=True)


def performance_fallback(p, folder):
    """Even missing, malformed or partial evidence must leave a usable, identical plan."""
    results = set()
    modes = ("normal", "legacy", "malformed", "limited", "no-storage", "invalid-storage")
    for mode in modes:
        p.evaluate("mode => audit.evidence = mode", mode)
        p.set_input_files("#file", folder / "fixture.xlsx")
        wait(p, "review")
        available = mode not in ("legacy", "malformed")
        has_size = mode in ("normal", "limited")
        require(p.locator("#diagnosis-tab").count() == int(available), "Unexpected diagnostic switch")
        require(p.locator("#view-size").count() == int(has_size), "Unexpected size shortcut")
        if available:
            p.click("#diagnosis-tab")
            expected = "unknown" if mode == "limited" else "clear"
            require(p.locator(".performance").get_attribute("data-state") == expected, "Coverage or verdict")
            require(not p.locator(".perf-actions button").count(), "Unrelated action")
            require(p.locator("#perf-size").count() == int(has_size), "Unexpected size card")
            if has_size:
                require(p.get_attribute("#perf-size", "aria-expanded") == "false", "Small workbook expanded")
                p.click("#plan-tab")
                before = p.evaluate("[audit.jobs, audit.previews, audit.executions]")
                p.locator("#view-size").press("Enter")
                require(p.locator("#allocation").is_visible() and p.get_attribute("#perf-size", "aria-expanded") == "true",
                        "Shortcut should open size details directly")
                p.locator(".storage .modes button").last.click()
                with ZipFile(folder / "fixture.xlsx") as archive:
                    compressed = archive.getinfo("xl/worksheets/sheet1.xml").compress_size
                cells = p.locator(".storage .entry").filter(has_text="单元格与公式")
                require(int(cells.get_attribute("data-bytes")) == compressed, "Wrong compressed sheet size")
                cells.click()
                p.locator("#allocation .item").first.click()
                require(p.evaluate("[audit.jobs, audit.previews, audit.executions]") == before, "Size requested new work")
            p.click("#plan-tab")
        dest = folder / ("proof-" + mode + ".xlsx")
        download(p, dest)
        results.add(sha(dest))
    require(len(results) == 1 and p.evaluate("audit.valid && audit.jobs") == len(modes), "Evidence altered repair")
    print("Identical output with complete, absent, malformed and partial evidence OK")


def samples(p, folder):
    with (BASE / "logs/replay.csv").open(encoding="utf8") as f:
        rows = list(csv.DictReader(f))
    require(len(rows) == 30, "Incomplete sample set")
    visited = set()
    for i, row in enumerate(rows):
        src = BASE / "sample" / row["file"]
        p.set_input_files("#file", src)
        wait(p, "review")
        rules = p.locator(".decision-row").evaluate_all("rows => rows.map(el => el.dataset.rule)")
        require(len(rules) == len(set(rules)), "Duplicate rule in overview")
        for section in p.locator(".decision-block").all():
            name = section.get_attribute("data-section")
            expected = "true" if name.startswith("建议") else "false"
            selectable = section.locator(".decision-row [role=checkbox]:enabled").count()
            require(section.locator(".section-toggle").count() == int(selectable > 1),
                    "Missing or duplicate group checkbox")
            require(all(toggle.get_attribute("aria-checked") == expected
                        for toggle in section.locator("[role=checkbox]").all()), "Unexpected default in " + name)
        for rule in set(rules) - visited:
            row_selector = f'[data-rule="{rule}"]'
            require(not p.locator(row_selector + " .risk-tip").is_visible(), "Risk text should start hidden")
            require(p.inner_text(row_selector + " .decision-name") != rule, "Missing title")
            p.click(row_selector + " .decision-detail")
            require(p.locator("#singles").count() == int(rule == "dead-names"), "Name option outside its rule")
            if rule == "dead-names" and not p.locator(".detail-row").count():
                p.click("#singles")
            require(p.locator("dialog:modal .detail-row").count() in range(1, 25), "Expected bounded modal")
            require(not p.locator(".technical").count(), "Technical details should be opt-in")
            p.click("#technical")
            require(p.locator(".technical").first.inner_text().strip(), "Missing technical details")
            p.keyboard.press("Escape")
            visited.add(rule)
        # The default repair actions, including lossy ones, should already match the engine.
        optimization = p.locator('[data-section="建议优化"]')
        if row["scope"] == "repair" and optimization.count():
            # The group toggle comes first. For one rule use its own checkbox.
            optimization.locator("[role=checkbox]").first.click()
            require(not optimization.locator('[aria-checked=true]').count(), "Incomplete group deselection")
        if row["file"] == "workbook8.xlsx" and row["scope"] == "optimize":
            require(p.locator(".decision-row").count() == 4, "Expected four decisions")
            cleanup = p.locator('#all-可选清理')
            recommended = p.locator('#all-建议优化')
            cleanup.click()
            require(cleanup.get_attribute("aria-checked") == "true", "Optional group selection")
            cleanup.click()
            require(cleanup.get_attribute("aria-checked") == "false" and
                    recommended.get_attribute("aria-checked") == "true", "Independent group selections")
            p.click("[data-rule=blank-styles] .decision-detail")
            require("L2:XEQ1689" in p.inner_text(".modal-list"), "Missing range")
            p.keyboard.press("Escape")
            p.click("[data-rule=compact-links] .decision-detail")
            require("49,171" in p.inner_text(".modal-footer"), "Expected cache total")
            p.locator(".detail-row [role=checkbox]").first.click()
            p.click("#apply-details")
            require(recommended.get_attribute("aria-checked") == "mixed", "Detail not reflected in group")
            recommended.click()
            require(recommended.get_attribute("aria-checked") == "true", "Restore all recommended actions")
        if src.stem == "workbook15" and row["scope"] == "optimize":
            dead = "[data-rule=dead-names]"
            unused = "[data-rule=unused-names]"
            counts = [p.inner_text(rule + " .decision-count") for rule in (dead, unused)]
            require(counts == ["2,453 个名称", "558 个名称"], "Unexpected standard name scopes")
            p.click(dead + " .decision-detail")
            p.click("#singles")
            require("2,497 个名称" in p.inner_text(".modal-list") and counts[1] in p.inner_text(unused),
                    "Scope must update the draft only")
            p.click("#apply-details")
            require("2,497 个名称" in p.inner_text(dead) and "514 个名称" in p.inner_text(unused),
                    "Overlapping names were not reassigned")
            p.click(dead + " .decision-detail")
            p.click("#singles")
            p.click("#apply-details")
            require(counts == [p.inner_text(rule + " .decision-count") for rule in (dead, unused)],
                    "Name counts not restored")
        dest = folder / ("sample" + src.suffix)
        download(p, dest, check_log=True)
        require(sha(dest) == row["output_sha256"] and sha(src) == row["input_sha256"], "Sample mismatch")
        if src.stem in ("workbook5", "workbook6"):
            rule = "rebuild-biff" if src.stem == "workbook5" else "control"
            require(p.evaluate("audit.confirmed") == [rule], "Default repair not confirmed on Generate")
            if row["scope"] == "repair":
                p.set_input_files("#file", src)
                wait(p, "review")
                item = p.locator(f'[data-section="建议修复"] [data-rule="{rule}"]')
                require(item.locator("[role=checkbox]").get_attribute("aria-checked") == "true" and
                        item.locator(".risk-icon").count() == 1, "Expected checked repair with icon")
                item.locator("[role=checkbox]").click()
                require("生成原样副本" in p.inner_text("#execute"), "Repair not deselected")
                download(p, dest)
                require(p.evaluate("audit.confirmed") == [] and sha(dest) == row["input_sha256"],
                        "Deselected repair was confirmed or applied")
                print(rule, "default repair and deselected copy OK", flush=True)
        print("Sample", i + 1, "of 30 OK", flush=True)
    require(visited == set(p.evaluate("Object.keys(audit.rules)")), "Incomplete rule coverage")
    print("Overview and details covered all", len(visited), "rules", flush=True)


def history(pw, entry, channel, folder, src):
    """Real bfcache navigation without routing or serving files from the checkout."""
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path not in ("/", "/away"):
                self.send_error(404)
                return
            data = entry.read_bytes() if self.path == "/" else b"<title>away</title>"
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http:
        threading.Thread(target=http.serve_forever, daemon=True).start()
        origin = f"http://127.0.0.1:{http.server_port}/"
        browser = pw.chromium.launch(channel=channel or "chromium", ignore_default_args=["--disable-back-forward-cache"])
        try:
            p = browser.new_page(accept_downloads=True)
            p.add_init_script(MONITOR + "addEventListener('pageshow',e=>audit.restored=e.persisted)")
            p.goto(origin)
            for phase in ("review", "done"):
                p.set_input_files("#file", src)
                wait(p, "review")
                if phase == "done":
                    p.click("#execute")
                    wait(p, "done")
                    check_text(snapshot(p, "#help-log"))
                p.goto(origin + "away")
                p.evaluate("history.back()")
                p.wait_for_function("window.audit?.restored", timeout=7000)
                clean(p)
                require(not p.locator("#help-log,#task-log,#log-preview").count(), "Log survived back/forward cache")
            p.set_input_files("#file", src)
            wait(p, "review")
            download(p, folder / "history.xlsx")
            print("Back/forward cache restored from review and done, fresh download OK", flush=True)
        finally:
            browser.close()
            http.shutdown()


def large(p, folder, src, boundary):
    # A stored, non-XML member crosses both the original input and output limits.
    path = folder / "large.xlsx"
    shutil.copyfile(src, path)
    member = "customUI/extra.bin"
    # With no extra fields, this member adds one local and one directory header.
    payload = (1 << 30) - path.stat().st_size - 76 - 2 * len(member) if boundary else 200 * MIB
    with ZipFile(path, "a") as z, z.open(member, "w") as f:
        for i in range(0, payload, MIB):
            f.write(bytes([(i // MIB) % 251]) * min(MIB, payload - i))
    if boundary:
        require(path.stat().st_size == 1 << 30, "Bad boundary fixture")
        bigger = folder / "too-big.xlsx"
        with bigger.open("wb") as f:
            f.truncate((1 << 30) + 1)
        p.set_input_files("#file", bigger)
        wait(p, "error")
        require("1 GiB" in p.inner_text("[role=alert]"), "Input limit")
    before = sha(path)
    exe = ROOT / "target/release" / ("xlfix.exe" if sys.platform == "win32" else "xlfix")
    expected = folder / "native.xlsx"
    native(exe, "repair", path, expected)
    for stage in ("analyzing", "writing"):
        p.set_input_files("#file", path)
        if stage == "writing":
            wait(p, "review")
            p.click("#execute")
        wait(p, stage)
        p.click("#cancel")
        clean(p)
        require("state=cancelled" in snapshot(p, ".notice .view-log"), "Lost cancellation log")
        p.keyboard.press("Escape")
    p.set_input_files("#file", path)
    wait(p, "review")
    dest = folder / "large-out.xlsx"
    download(p, dest, windowed=True)
    require(sha(path) == before and sha(dest) == sha(expected) and dest.stat().st_size > 192 * MIB, "Large output")
    p.set_input_files("#file", path)
    wait(p, "review")
    path.write_bytes(src.read_bytes())
    p.click("#execute")
    wait(p, "error")
    require(not p.locator("#download").count(), "Stale input generated a download")
    require("code=INPUT_CHANGED" in snapshot(p, ".notice .view-log"), "Changed input log")
    p.keyboard.press("Escape")
    print("1 GiB" if boundary else "200 MiB", "input, cancellation, changed input and native byte comparison OK", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", choices=["msedge", "chromium"], default="")
    parser.add_argument("--samples", action="store_true")
    parser.add_argument("--large", action="store_true")
    parser.add_argument("--boundary", action="store_true")
    parser.add_argument("--history", action="store_true")
    args = parser.parse_args()
    require(json.loads(HTML.with_suffix(".json").read_text("utf8"))["sha256"] == sha(HTML), "Manifest")
    if args.samples:
        subprocess.run([sys.executable, "-B", BASE / "verify.py"], check=True)
    if args.large or args.boundary:
        subprocess.run(["cargo", "build", "--locked", "--release", "-p", "xlfix"], cwd=ROOT, check=True)
    with TemporaryDirectory(dir=ROOT / "target") as temp, sync_playwright() as pw:
        folder = Path(temp)
        entry = folder / "standalone/index.html"
        entry.parent.mkdir()
        shutil.copyfile(HTML, entry)
        src = fixture(folder)
        before = sha(src)
        if args.history:
            history(pw, entry, args.channel, folder, src)
        with run(pw, entry, args.channel, hosted=True) as p:
            output = interactions(p, folder, src)
        for hosted in (False, True):
            with run(pw, entry, args.channel, hosted=hosted) as p:
                check_logs(p, src, hosted)
                if not hosted:
                    check_watchdog(p, src)
        with run(pw, entry, args.channel) as p:
            require(interactions(p, folder, src) == output, "Online and offline output mismatch")
            p.set_viewport_size({"width": 1100, "height": 760})
            p.set_input_files("#file", src)
            wait(p, "review")
            p.click("[data-rule=dead-names] .decision-name")
            p.click("#home")
            clean(p)
            p.set_input_files("#file", src)
            wait(p, "review")
            p.reload()
            clean(p)
            wrapped_goals(p, folder / "fixture.xlsx")
            narrow_review(p, src)
        with run(pw, entry, args.channel) as p:
            performance_fallback(p, folder)
        with run(pw, entry, args.channel) as p:
            p.set_input_files("#file", src)
            wait(p, "review")
            dest = folder / "restart.xlsx"
            download(p, dest)
            require(sha(dest) == output and sha(src) == before, "Cold restart")
            single_only(p, folder)
            many_links(p, folder)
            if args.large or args.boundary:
                large(p, folder, src, args.boundary)
            if args.samples:
                samples(p, folder)


if __name__ == "__main__":
    main()
