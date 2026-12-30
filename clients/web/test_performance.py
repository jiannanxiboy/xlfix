"""Exercise the production repair and performance views offline. No sample leaves the machine."""
import argparse
import csv
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

from test_web import (ROOT, HTML as PAGE, run, wait, download, clean, sha, fixture, narrow_review,
                      check_report_layout, follow_action)


# Regression expectations only. Never read by either page or the builder.
NAMES = {"dead-names", "unused-names"}
FORMATS = {"blank-styles", "compact-links"}
BROKEN = {"name-ref", "formula"}
ORIGINALS = [
    BROKEN | {"link-title"}, BROKEN, BROKEN | {"copies"}, BROKEN | {"link-title"},
    {"rebuild-biff"}, {"control"}, NAMES, FORMATS, {"query-range"}, set(),
    NAMES | {"compact-links"}, {"sst-runs"}, set(), FORMATS, {"blank-styles"},
]


def counts(p):
    return p.evaluate("[audit.jobs, audit.previews, audit.executions]")


def choices(p):
    return p.locator(".decision-row").evaluate_all("""xs=>Object.fromEntries(xs.map(x=>[
        x.dataset.rule,[x.querySelector('[role=checkbox]').getAttribute('aria-checked'),
                        x.querySelector('.decision-count')?.innerText]]))""")


def shape(p, index, copy):
    rules = NAMES if copy and index in (7, 11) else set() if copy else ORIGINALS[index-1]
    state = p.locator(".performance").get_attribute("data-state")
    assert p.locator(".perf-projects h3 button:not(#perf-size)[aria-expanded=false]").count() == 0
    assert not p.locator("#execute,.quiet [data-rule],.summary-top,.overview,.phases").count()
    found = p.locator(".perf-actions button").evaluate_all("xs=>xs.map(e=>e.dataset.rule)")
    assert set(found) == rules and len(found) == len(rules), (index, copy, state, found, rules)
    if not copy:
        assert state == ("clear" if index == 10 else "high" if index in (7, 8, 11, 13, 14, 15)
                         else "blocked"), (index, state)
    assert p.evaluate("""() => {
        const nav = [...document.querySelectorAll('.perf-side [data-jump]')];
        const items = [...document.querySelectorAll('.perf-projects article')];
        const grade = ['blocked','high','watch','info','unknown','clear'];
        return items.length===nav.length && nav.length>0 && nav.every((n,i)=>{
            const item=items[i], state=item.dataset.grade;
            return n.dataset.jump===item.dataset.project && n.dataset.grade===state &&
              n.hash==='#'+item.querySelector('h3 button').id &&
              n.querySelector('svg') && n.getAttribute('aria-label').startsWith(n.textContent.trim()+'，') &&
              grade.indexOf(state)>=grade.indexOf(items[i-1]?.dataset.grade);
        });
    }""")
    return found


def fits(p, width, height=720):
    p.set_viewport_size({"width":width,"height":height})
    check_report_layout(p)
    issues = p.evaluate("""() => {
      const doc=document.documentElement;
      const bad=doc.scrollWidth>doc.clientWidth+1?['page']:[];
      for(const el of document.querySelectorAll('.review-switch, .performance, .performance article, .perf-bar, .perf-bar span, .perf-path, .performance button, .performance .perf-finding, .perf-side, .perf-links, .perf-side a')){
        if(el.offsetWidth && el.scrollWidth>el.clientWidth+2)bad.push(el.className);
      }
      return bad;
    }""")
    assert not issues, (width, issues)


def navigation(p):
    for width in (320, 375, 850, 1000, 1240, 1280):
        fits(p, width)
        if width == 375:
            p.get_by_role("button", name="切换深色模式").click()
            assert p.locator(".app.dark").count()
        last = p.locator(".perf-projects h3 button:not(#perf-size)").last
        last.click()
        assert last.get_attribute("aria-expanded") == "false"
        if not p.locator(".perf-side").is_visible():
            assert not p.locator(".perf-menu, dialog:modal").count()
            last.click()
            assert last.get_attribute("aria-expanded") == "true"
            continue
        link = p.locator(".perf-side a[data-jump]:not([data-jump=size])").last
        link.focus()
        p.keyboard.press("Enter")
        assert last.get_attribute("aria-expanded") == "true"
        assert last.evaluate("e=>document.activeElement===e && e.getBoundingClientRect().top>=0")
        assert link.get_attribute("aria-current") == "location"
        assert not p.locator("dialog:modal").count()
        if width == 1280:
            p.get_by_role("button", name="切换浅色模式").click()
    p.evaluate("window.scrollTo(0,0)")


def floating_sidebar(p):
    """Resize around the actual margin threshold and scroll a long report in a short window."""
    bar = p.locator(".perf-side")
    links = bar.locator("a")
    titles = p.locator(".perf-projects h3 button")
    scrollbar = p.evaluate("innerWidth-document.querySelector('.app').clientWidth")
    threshold = 800 + 2 * (176 + 2 * 24) + scrollbar
    for width in (threshold, threshold-1, threshold, 1440):
        fits(p, width, 400)
        assert bar.is_visible() == (width >= threshold)
    links.nth(1).click()
    assert titles.nth(1).evaluate("""e => document.activeElement===e &&
        Math.abs(e.getBoundingClientRect().top-parseFloat(getComputedStyle(e).scrollMarginTop))<=1""")
    offset = bar.bounding_box()["y"]
    p.evaluate("window.scrollTo(0,document.documentElement.scrollHeight)")
    p.wait_for_selector(".perf-side a:last-child[aria-current=location]")
    assert bar.bounding_box()["y"] == offset
    assert links.last.evaluate("""a => {
        const list=a.parentElement.getBoundingClientRect(), r=a.getBoundingClientRect();
        return r.top>=list.top && r.bottom<=list.bottom+1 && r.bottom<=innerHeight;
    }""")
    fits(p, 1000, 400)
    p.evaluate("window.scrollTo(0,0)")
    fits(p, 1440, 400)
    p.wait_for_selector(".perf-side a:first-child[aria-current=location]")
    assert links.first.evaluate("e=>e.parentElement.scrollTop===0 && !location.hash")


def storage(p, index, copy, total):
    """Both rankings must partition exactly the input size, even for repaired workbooks."""
    available = index not in (5, 12)
    assert p.locator("#view-size").count() == p.locator("#perf-size").count() == int(available)
    if not available:
        return
    assert p.get_attribute("#perf-size", "aria-expanded") == str(total >= 10 * 1024**2).lower()
    assert p.locator("[data-project=size]").get_attribute("data-grade") == "info"
    p.click("#view-size")
    assert p.evaluate("document.activeElement.id === 'perf-size'")
    for dimension in range(2):
        p.locator(".storage .modes button").nth(dimension).click()
        first = p.locator(".storage .entry").first
        if not copy and not dimension and index in (7, 10):
            assert float(first.get_attribute("data-bytes")) > total * .8
            p.locator("#allocation .item").first.click()
            if index == 10:
                assert "A224" in p.inner_text("#evidence-0") and "图片" in p.inner_text("#allocation")
                for width in (320, 375, 641, 1280):
                    fits(p, width)
            else:
                assert "嵌入对象" in p.inner_text("#allocation")
        if dimension and not copy and index in (7, 10):
            assert int(first.get_attribute("data-bytes")) == {7: 59268700, 10: 15261761}[index]
        values = p.evaluate("""async () => {
          const bytes = [];
          for (let i=0;i<700;i++) {
            bytes.push(...Array.from(document.querySelectorAll('.storage .entry'),e=>+e.dataset.bytes));
            const next=document.querySelector('.storage .paging button:last-child');
            if (!next || next.disabled) return bytes;
            next.click();
            await Promise.resolve();
          }
        }""")
        assert values and sum(values) == total and values == sorted(values, reverse=True), (index, dimension)
    p.click(".storage .toolbar .link")
    assert p.locator("#size-details").is_visible()
    if not copy and index == 10:
        p.locator(".size-bar").nth(1).click()
        assert p.locator(".storage .entry").nth(1).get_attribute("aria-pressed") == "true"
        p.click(".storage .toolbar .link")
    if not copy and index == 15:
        p.click("#size-details")
        p.locator("#allocation .item").first.click()
        p.locator("#allocation [data-rule=blank-styles]").press("Enter")
        assert p.evaluate("document.activeElement.matches('.decision-row[data-rule=blank-styles]')")
        assert not p.locator("dialog:modal").count()
        p.click("#diagnosis-tab")


def exercise(p, index, copy, total):
    defaults = choices(p)
    events = counts(p)
    p.click("#diagnosis-tab")
    rules = shape(p, index, copy)
    storage(p, index, copy, total)
    if not copy and index in (1, 7, 8, 10, 11, 13, 15):
        navigation(p)
    if not copy and index == 8:
        floating_sidebar(p)
    fits(p, 1280)
    for rule in rules:
        assert rule in defaults
        row = follow_action(p, rule)
        assert choices(p) == defaults
        row.locator(".decision-detail").click()
        dialog = p.locator("#action-detail:modal")
        assert dialog.count() and dialog.get_attribute("aria-label") == row.locator(".decision-name").inner_text().strip()
        assert dialog.locator(".detail-row").count() > 0
        if rule in ("rebuild-biff", "control"):
            assert dialog.locator(".detail-warning").count()
        if rule == "dead-names":
            assert dialog.locator("#singles").count()
            dialog.locator("#singles").click()
        # A draft edit followed by Escape must not alter the current plan.
        dialog.locator(".detail-row [role=checkbox]").first.click()
        p.keyboard.press("Escape")
        assert not dialog.count() and choices(p) == defaults
        p.click("#diagnosis-tab")
    p.click(".perf-back")
    assert p.evaluate("document.activeElement.id === 'plan-tab'")
    assert choices(p) == defaults
    if not copy and index in (7, 8, 15):
        rule = "dead-names" if index == 7 else "blank-styles"
        for step in range(2):
            previous = choices(p)
            p.click("#diagnosis-tab")
            fits(p, 320 if step == 0 else 1440, 620)
            row = follow_action(p, rule, keyboard=True)
            assert choices(p) == previous
            row.locator(".decision-detail").click()
            p.locator(".detail-row [role=checkbox]").first.click()
            p.click("#apply-details")
            changed = choices(p)
            if step == 0:
                assert changed[rule][0] == ("true" if index == 7 else "mixed"), changed[rule]
                assert {k for k in defaults if defaults[k] != changed[k]} == {rule}
        assert choices(p) == defaults
    assert counts(p) == events, "Viewing/changing a draft caused extra inspection, preview or execution"
    return len(rules)


def changed_output(p, folder, index, rec):
    """Exercise a real nondefault choice, independent of the byte-for-byte controls."""
    src = ROOT / "sample" / rec["file"]
    rule = "dead-names" if index == 7 else "blank-styles"
    p.set_default_timeout(120000)
    p.set_input_files("#file", src)
    wait(p, "review")
    events = counts(p)
    p.set_default_timeout(5000)
    p.click("#diagnosis-tab")
    follow_action(p, rule).locator(".decision-detail").click()
    modal = p.locator("#action-detail")
    selected = modal.locator(".detail-row [role=checkbox]")
    selected.first.click()
    # Keep identifiers inside the test page and assert the exact execute payload.
    modal.evaluate("""(d,rule)=>{
        const wanted=[...d.querySelectorAll('.detail-row [aria-checked=true]')].map(x=>x.id);
        const post=Worker.prototype.postMessage;
        Worker.prototype.postMessage=function(m,...args){
            if(m.type==='execute'){
                const a=m.payload.plan.actions.filter(x=>x.rule===rule);
                window.matches=a.length===wanted.length&&wanted.length>0&&a.every(x=>wanted.includes(x.id));
                Worker.prototype.postMessage=post;
            }
            return post.call(this,m,...args);
        };
    }""", rule)
    p.click("#apply-details")
    if index == 7:
        assert p.locator("#confirm-note").is_visible()
    assert counts(p) == events
    p.set_default_timeout(120000)
    dest = Path(folder) / ("changed" + src.suffix)
    download(p, dest)
    assert p.evaluate("window.matches") and counts(p)[2] == events[2]+1
    assert sha(src) == rec["sample_sha256"] and sha(dest) != rec["output_sha256"]
    print("changed selection verified", index, rule, flush=True)


def verify(pw, copies, only, changes):
    manifest = json.loads(PAGE.with_suffix(".json").read_bytes())
    assert sha(PAGE) == manifest["sha256"] and PAGE.name == manifest["file"]
    with (ROOT / "docs/repaired.csv").open(encoding="utf-8-sig") as file:
        cases = {int(r["file"].split(".")[0][8:]): r for r in csv.DictReader(file)}
    with TemporaryDirectory(dir=ROOT/"target") as folder, run(pw, PAGE, "") as p:
        for copy in ([False, True] if copies else [False]):
            for index in only or sorted(cases):
                rec = cases[index]
                src = ROOT / ("repaired" if copy else "sample") / rec["file"]
                digest = rec["output_sha256" if copy else "sample_sha256"]
                assert sha(src) == digest
                before = counts(p)
                p.set_default_timeout(90000)
                p.set_input_files("#file", src)
                wait(p, "review")
                p.set_default_timeout(5000)
                n = exercise(p, index, copy, src.stat().st_size)
                jobs, previews, executions = counts(p)
                assert (jobs, executions) == (before[0]+1, before[2])
                # The same choice must produce the existing byte-identical output.
                generate = not copy
                if generate:
                    p.set_default_timeout(120000)
                    dest = Path(folder) / ("output" + src.suffix)
                    download(p, dest)
                    assert sha(dest) == rec["output_sha256"]
                    assert counts(p)[2] == executions+1
                else:
                    p.click("#home")
                    clean(p)
                assert sha(src) == digest
                print("copy" if copy else "original", index, "links", n, "previews", previews-before[1],
                      "output verified" if generate else "", flush=True)
        print("inspect / plan / execute", counts(p), flush=True)
        if changes:
            for i in (7, 15):
                changed_output(p, folder, i, cases[i])
            narrow_review(p, fixture(Path(folder)))
            print("file name, review switch, footer and download at 320 / 1440 px", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--copies", action="store_true")
    parser.add_argument("--changes", action="store_true", help="also execute two modified drafts in temporary storage")
    parser.add_argument("--only", nargs="+", type=int)
    args = parser.parse_args()
    with sync_playwright() as pw:
        verify(pw, args.copies, args.only, args.changes)
