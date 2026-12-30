"""Exercise both file:// demos in Chromium. The actual demo never issues an execute request."""
import argparse
import base64
import csv
import json
from statistics import median
from playwright.sync_api import sync_playwright

from build import LAB, ROOT
from measure import binary, run, sha, stable
from package import DEMO, LIVE, check_benchmarks

# Check that the *lab* overlay is a passive observer all the way to output.
# The independent worker test only produces an in-memory Blob, never a file.
EXECUTE = """async ({encoded, script}) => {
 const url = URL.createObjectURL(new Blob([script], {type:'text/javascript'}));
 const w = new Worker(url), file=document.querySelector('#file').files[0];
 try {
   return await new Promise((ok,fail) => {
     w.onerror=e=>fail(e.message);
     w.onmessage=async ({data:m})=>{
       if(m.type==='analysis'){
         const plan=m.data.optimize;
         if(plan.actions.some(a=>a.requires_confirmation))return fail('Do not confirm');
         w.postMessage({type:'execute',payload:{plan,protocol_version:m.data.protocol_version,confirmed_action_ids:[]}})
       }
       if(m.type==='error')fail(m.code);
       if(m.type==='result'){
         const digest=await crypto.subtle.digest('SHA-256',await m.blob.arrayBuffer());
         ok({hash:Array.from(new Uint8Array(digest)).map(x=>x.toString(16).padStart(2,'0')).join(""),out:m.data})
       }
     };
     w.postMessage({type:"inspect", file, encoded, fast:false});
   });
 }finally{w.terminate();URL.revokeObjectURL(url)}
}"""


def visible(page):
    # innerText includes options of transparent native selects and clipped live
    # regions. Count what the default screen actually places in the document.
    return page.evaluate(r"""() => {
      const skip=[...document.querySelectorAll("select,.sr,[aria-live]:empty")];
      const prev=skip.map(n=>n.style.display);
      for(const n of skip)n.style.display='none';
      const text=document.body.innerText;
      skip.forEach((n,i)=>n.style.display=prev[i]);
      return [text.replace(/\s/g,'').length,(text.match(/[\u3400-\u9fff]/g)||[]).length,document.body.scrollHeight];
    }""")


def fits(page):
    result=page.evaluate("""() => {
      const doc=document.documentElement;
      const bad=[...document.querySelectorAll('.hero,.primary-count,.bar,.position,.metric,.selection,.card,.headline,.ring,.spread.width,.copy,.fnrow')]
        .filter(e=>e.offsetWidth&&e.scrollWidth>e.clientWidth+2).map(e=>e.className);
      return [doc.scrollWidth-innerWidth,bad];
    }""")
    assert result[0]<=1 and not result[1],(page.viewport_size,result)
    view=page.locator("#view").inner_text()
    assert not any(k in view for k in ("NaN","undefined","Infinity","建议","处理方案","检测耗时")),view[:100]


def click(page,key):
    page.locator(f'[data-pick="{key}"]').first.click(timeout=3500)


def open_details(page):
    if not page.evaluate('drill'):
        click(page,'toggle')
    assert page.locator("#stats").is_visible()


def check_verdicts(page):
    # Regression expectations for the gallery. Never consumed by the page.
    assert page.evaluate("books.length===15 && copies.length===15")
    assert page.evaluate("book.id===13 && result.state==='high' && !drill")
    assert not page.locator('#stats').is_visible()
    assert not page.locator('#overview,.phases,.overview,.repair-entry').count()
    assert '19.95' not in page.locator('body').inner_text()
    assert '8.51' not in page.locator('body').inner_text()
    assert '74.8%' in page.locator('#verdict').inner_text()
    assert 'A、R' in page.locator('#body-load .where').inner_text()
    assert 'VLOOKUP' in page.locator('#body-load .reason').inner_text()
    assert page.evaluate("calculation.state==='high' && calculation.manual && phase==='open'")
    assert '跨工作簿公式' in page.locator('.project-name').first.inner_text()
    assert page.locator('.project[data-state=high] .project-body:visible').count()==2
    assert page.locator('.quiet .project-body:visible').count()==5
    assert page.locator('#body-data').is_visible()
    # Both findings are independently operable and keep their order.
    names=page.locator('.project-name').all_inner_texts()
    page.locator('#project-load').focus()
    page.keyboard.press('Space')
    assert not page.locator('#body-load').is_visible()
    assert page.locator('#body-ranges').is_visible()
    page.locator('#project-ranges').focus()
    page.keyboard.press('Enter')
    assert not page.locator('#body-ranges').is_visible()
    page.locator('.outline [data-jump="ranges"]').focus()
    page.keyboard.press("Enter")
    assert page.evaluate("document.activeElement.id==='project-ranges'")
    assert not page.locator('#body-load').is_visible()
    assert page.locator('#body-ranges').is_visible()
    assert page.locator('.project-name').all_inner_texts()==names
    assert page.locator('.probe-row').count()>=5 and not page.locator('.probe-row').first.is_visible()
    page.locator('.measurements summary').click()
    assert '19.95' in page.locator('.measurements').inner_text()
    assert '8.51' in page.locator('.measurements').inner_text()
    assert '3.61' in page.locator('.probe-row').first.inner_text()
    assert '手动重算' in page.locator('#verdict').inner_text()
    assert 'D、K、R' in page.locator('#body-ranges .reason').inner_text()
    click(page,'gallery')
    page.locator('dialog [data-pick="book-13-calc"]').click()
    assert page.evaluate("phase==='calc' && location.hash==='#sample-13-calc' && !drill")
    page.reload()
    assert page.evaluate("phase==='calc' && calculation.issues[0].index===1")
    click(page,'cause-calc-0')
    assert page.evaluate("active.id==='aggregates' && current.index===1 && drill")
    click(page,'cause-calc-1')
    assert page.evaluate("active.id==='cross' && current.index===10")
    page.evaluate("switchPhase('open')")
    assert page.evaluate("phase==='open' && !drill && location.hash==='#sample-13'")
    click(page,'cause-open-0-15')
    assert page.evaluate("drill && current.index===15 && active.id==='external'")
    click(page,'cause-open-1')
    assert page.evaluate("drill && active.id==='content' && current.index===10")
    assert page.locator('.project-name').all_inner_texts()==names
    click(page,'gallery')
    page.locator('dialog [data-pick="book-7-calc"]').click()
    assert page.evaluate("phase==='calc' && location.hash==='#sample-7-calc'")
    assert page.evaluate("document.activeElement.id==='project-lookup'")
    assert page.evaluate("calculation.issues[0].key==='search' && current.index===23")
    assert '42 表' in page.locator('#body-lookup .source-links').inner_text()
    assert page.locator('.probe-row').count()==3
    click(page,'cause-calc-0')
    assert page.evaluate("active.id==='columns' && current.index===23 && drill")
    assert '本工作簿的查找列' in page.locator('#stats').inner_text()
    click(page,'book-10')
    assert page.evaluate("!drill && result.state==='clear'")
    assert page.evaluate("location.hash==='#sample-10'")
    assert not page.locator('#verdict .diagram,.metric,.ring').count()
    assert '未见明显瓶颈' in page.locator('#identity').inner_text()
    assert not page.locator('.repair-entry').count()
    assert page.locator('#verdict[data-state=clear] .quiet').count()==8
    assert page.locator('#verdict .project-body:visible').count()==8
    click(page,'project-names')
    assert not page.locator('#body-names').is_visible()
    page.locator('.outline [data-jump="names"]').click()
    assert page.locator('#body-names').is_visible()
    assert '52,675' in page.locator('#body-names').inner_text()
    click(page,'inspect-meta')
    assert page.evaluate("active.id==='meta' && drill && plan.state==='clear'")
    assert page.locator('#body-names').is_visible()
    click(page,'book-10')
    assert page.locator('#body-names').is_visible()
    click(page,'gallery')
    assert page.locator('dialog[open] .sample-cell').count()==30
    assert page.locator('#basis span').count()==5
    assert page.locator('.sample-cell button.readout').count()==60
    assert page.locator('.sample-cell button[aria-pressed=true]').count()==1
    page.locator('dialog [data-pick="book-10-open"]').focus()
    for key,target in (('ArrowLeft','book-10-open'),('ArrowRight','book-10-calc'),
                       ('ArrowRight','copy-10-open'),('ArrowDown','copy-11-open'),
                       ('ArrowUp','copy-10-open'),('ArrowLeft','book-10-calc')):
        page.keyboard.press(key)
        assert page.evaluate("document.activeElement.dataset.pick")==target
    page.keyboard.press("Escape")
    assert not page.locator('#gallery').is_visible()
    page.locator('[data-pick="gallery"]').focus()
    page.keyboard.press("Enter")
    page.locator('dialog [data-pick="book-8-open"]').click()
    assert page.locator('.repair-entry').count()==2
    click(page,'repair-links')
    assert '精简外链缓存' in page.locator('#repairs').inner_text()
    assert '精简空白' not in page.locator('#repairs').inner_text()
    assert page.locator('#repairs .action-range').count()==10
    assert page.evaluate("""()=>{
        const bars=[...document.querySelectorAll('#repairs .track i')].map(i=>parseFloat(i.style.width));
        return bars.every((v,i)=>v>0&&(!i||v<=bars[i-1]))&&Math.abs(bars.reduce((n,v)=>n+v,0)-100)<.01;
    }""")
    page.keyboard.press("Escape")
    assert page.evaluate("document.activeElement.dataset.pick==='repair-links' && !drill")
    click(page,'repair-format')
    assert '精简空白' in page.locator('#repairs').inner_text()
    assert '第 8 表' in page.locator('#repairs').inner_text()
    page.locator('#repairs button').click()
    page.locator('.measurements summary').click()
    assert '46.23' in page.locator(".measurements").inner_text()
    click(page,'cause-open-0')
    assert page.evaluate("active.id==='links'")
    assert '8,633' in page.locator('.linkrow').first.inner_text()
    click(page,'cause-open-1')
    assert page.evaluate("active.id==='styled_empty' && current.index===8")
    click(page,'copy-8')
    assert page.evaluate("book.copy && result.state==='clear' && !drill")
    assert page.evaluate("location.hash==='#copy-8'")
    page.reload()
    assert page.evaluate("book.id===8 && book.copy && result.state==='clear' && !drill")
    assert not page.locator('.repair-entry').count()
    page.locator('.measurements summary').click()
    assert '2.57' in page.locator(".measurements").inner_text()
    assert page.evaluate("phase==='calc' && calculation.state==='watch' && current.index===12")
    assert page.locator('.probe-row').count()==3
    assert 'X、Y' in page.locator('.where').inner_text()
    click(page,'cause-calc-0')
    assert page.evaluate("active.id==='cross' && current.index===12 && drill")
    click(page,'gallery')
    page.locator('dialog [data-pick="copy-8-open"]').click()
    assert page.evaluate("!drill && location.hash==='#copy-8-open' && plan.state==='watch'")
    click(page,'gallery')
    page.locator('dialog [data-pick="copy-11-calc"]').click()
    assert page.evaluate("phase==='calc'&&calculation.state==='high'&&calculation.issues[0].index===37")
    page.evaluate("switchPhase('open')")
    click(page,'cause-open-1')
    assert page.evaluate("current.index===12&&active.id==='formulas'")
    click(page,'cause-open-2')
    assert page.evaluate("current.index===37&&active.id==='external'")
    click(page,'book-15')
    assert "A868:IS64690" in page.locator("#verdict").inner_text()
    assert page.evaluate("phase==='open' && calculation.state==='clear'")
    click(page,'gallery')
    page.locator('dialog [data-pick="book-15-calc"]').click()
    assert page.evaluate("phase==='calc'&&!drill&&currentVerdict().state==='clear'&&plan.state==='high'")
    page.evaluate("switchPhase('open')")
    click(page,'copy-15')
    assert page.evaluate("result.state==='watch' && result.issues[0].index===5")
    assert "WVV" in page.locator("#verdict").inner_text()
    click(page,'cause-open-0')
    assert page.evaluate("current.index===5 && active.id==='styled_empty'")
    click(page,'book-13')
    for width in (320,375,550,741,900,1001,1201,1360):
        page.set_viewport_size(dict(width=width,height=850))
        issues=page.evaluate("""()=>{
          const errors=[];
          for(const b of [...books,...copies,...(example?[example,spreadExample]:[])]){
            init(b);render();
            const check=()=>{
              const key=b.id+(b.copy?'+':'')+(drill?'d':'');
              if(document.documentElement.scrollWidth>innerWidth+1)errors.push([key,'doc']);
              for(const e of document.querySelectorAll('#verdict,.outline,.jump,.jump-menu,.repair-entry,.project,.project-toggle,.project-name,.grade,.scope,.quiet-link,.where,.hotbar,.diagram,.secondary,.factor,.sample-cell,.maincard,.metric,.probe-row,.readout,.linkrow,.position,.toggle'))
                if(e.offsetWidth && e.scrollWidth>e.clientWidth+2)errors.push([key,e.className]);
            };
            check();
            const ordered=[...document.querySelectorAll('.project')];
            const ids=[...document.querySelectorAll('[id]')].map(n=>n.id);
            if(ids.length!==new Set(ids).size)errors.push([b.id,'duplicate id']);
            if($('verdict').dataset.state!==plan.state||ordered.length!==plan.items.length)errors.push([b.id,'state']);
            const marks=ordered.map(e=>severity[e.dataset.state]);
            if(marks.some((n,j)=>j>0&&n>marks[j-1]))errors.push([b.id,'order']);
            if(document.querySelector('.overview,.phases,.measurements[open]'))errors.push([b.id,'banner']);
            const details=document.querySelector('.measurements');
            if(details){details.open=true;check();details.open=false}
            const links=[...document.querySelectorAll('#verdict .jump')];
            if(links.length!==ordered.length)errors.push([b.id,'outline size']);
            if($('verdict').innerText.includes('最可能'))errors.push([b.id,'redundant headline']);
            for(const [j,node] of ordered.entries()){
              const button=node.querySelector('button'),body=$(button.getAttribute('aria-controls'));
              if(plan.items[j].id!==node.dataset.project||!body||body.hidden)
                errors.push([b.id,'expanded']);
              const link=links[j];
              if(!link||link.getAttribute('aria-controls')!==node.id||!link.classList.contains('tone-'+node.dataset.state)||
                 link.querySelector('span').textContent!==node.querySelector('.project-name').textContent||
                 link.textContent.trim()!==node.querySelector('.project-name').textContent||!link.querySelector('svg')||
                 !link.getAttribute('aria-label')?.includes(gradeLabels[node.dataset.state]))
                errors.push([b.id,'outline order or grade']);
              if(body.hidden||button.getAttribute('aria-expanded')!=='true'||!body.innerText.trim())
                errors.push([b.id,'empty',node.dataset.project]);
            }
            check();
            if(document.querySelector('.quiet .repair-entry'))errors.push([b.id,'unrelated action']);
            for(const link of document.querySelectorAll('.repair-entry')){
              const id=link.closest('.project').dataset.project;
              const expected=bindings.get(id).map(g=>actionCopy[g.rule][0]);
              link.click();
              const preview=$('repairs');
              const names=[...preview.querySelectorAll('h3')].map(h=>h.innerText);
              if(!preview.open||preview.scrollWidth>preview.clientWidth+1||names.join()!==expected.join()||
                  preview.querySelector('input,[download],#execute')||!preview.innerText.includes('仅预览'))
                errors.push([b.id,'preview',id]);
              preview.close();
            }
            if(result.state!=='blocked'){
              for(const s of plan.items.flatMap(i=>i.signals)){
                const btn=document.querySelector('[data-pick="cause-'+s.phase+'-'+s.rank+'"]');
                if(!btn||!btn.offsetWidth)errors.push([b.id,'broken target',s.phase,s.rank]);
              }
            }
            init(b);render();
            for(const scene of ['open','calc']){
              switchPhase(scene,false);drill=false;render();check();
              if($('verdict').getBoundingClientRect().top>=innerHeight/2)errors.push([b.id,'below']);
              for(const e of document.querySelectorAll('.project:first-child .project-name'))
                if(e.getBoundingClientRect().bottom>=innerHeight)errors.push([b.id,'hidden']);
              const d=currentVerdict();
              if(d.state==='blocked')continue;
              for(let i=0;i<d.issues.length;i++){
                const q=d.issues[i];showCause(i);check();
                if(active.id!==q.metric || (q.index && q.index!==current?.index))errors.push([b.id,scene,'selection']);
              }
            }
          }
          gallery();
          if($('compare').scrollWidth>$('compare').clientWidth+1)errors.push('dialog');
          for(const item of $('compare').querySelectorAll('.readout'))
            if(item.scrollWidth>item.clientWidth+2)errors.push([item.dataset.pick,'cell']);
          $('gallery').close();
          return errors;
        }""")
        assert not issues,(width,issues[:10])
    page.set_viewport_size(dict(width=1360,height=940))
    page.evaluate("switchTo(original(13))")
    print("30 gallery results, two automatic contrasts, links to evidence, native dialog and mobile layout",flush=True)


def check_navigation(page):
    """A destination at the end of the report need not be at the top of the viewport."""
    page.evaluate("switchTo(original(13))")
    for width,height in ((1280,760),(1001,510),(900,650),(375,780),(320,540)):
        page.set_viewport_size(dict(width=width,height=height))
        narrow=width<=1000
        assert page.locator('.jump-menu').is_visible()==narrow
        assert page.locator('#verdict .outline').is_visible()!=narrow
        ids=page.evaluate("plan.items.map(i=>i.id)")
        where='#drawer' if narrow else '#verdict'
        if narrow:
            click(page,'outline')
            assert page.locator('dialog#drawer[open] .jump').count()==len(ids)
            page.keyboard.press('Escape')
            assert not page.locator('#drawer').is_visible()
            assert page.evaluate("document.activeElement.dataset.pick==='outline'")
        # Keyboard and pointer. End on a short row with clamped scroll.
        for i,key in enumerate(ids[1:]+[ids[0],ids[-1]]):
            if i==0:
                click(page,'project-'+key)
                assert not page.locator('#body-'+key).is_visible()
            if narrow:
                click(page,'outline')
            link=page.locator(f'{where} [data-jump="{key}"]')
            if i%2:
                link.focus()
                page.keyboard.press("Enter")
            else:
                link.click(timeout=3000)
            assert not page.locator('#drawer').is_visible()
            page.evaluate("new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))))")
            state=page.evaluate("""id=>{
              const target=$('topic-'+id),offset=target.getBoundingClientRect().top;
              const menu=document.querySelector('.jump-menu');
              const active=[...document.querySelectorAll('#verdict .jump[aria-current]')];
              return [active.length===1&&active[0].dataset.jump===id,
                $('jump-label').textContent===target.querySelector('.project-name').textContent,
                document.activeElement===$('project-'+id),!$('body-'+id).hidden,
                offset>=menu.offsetHeight-1&&offset+40<innerHeight,
                target.classList.contains('located'),document.documentElement.scrollWidth<=innerWidth+1];
            }""",key)
            assert all(state),(width,key,state)
        if narrow:
            click(page,'outline')
        page.locator(f'{where} [data-jump="top"]').click()
        assert page.evaluate("scrollY===0 && document.activeElement.id==='fileRow'")
        page.evaluate("window.scrollTo(0,$('topic-ranges').getBoundingClientRect().top-12)")
        page.wait_for_function("() => currentProject==='ranges' && !document.querySelector('.located')",timeout=2000)
        page.evaluate("window.scrollTo(0,0)")
    click(page,'outline')
    page.set_viewport_size(dict(width=1360,height=940))
    page.wait_for_function("() => !$('drawer').open")
    page.evaluate("switchTo(original(13))")
    print("sticky navigation, drawer, focus, scroll tracking and re-expansion",flush=True)


def metric(page,key):
    open_details(page)
    if page.locator(f'[data-pick="metric-{key}"]').count():
        click(page,'metric-'+key)
    else:
        page.locator("#metrics").select_option(key)
    assert page.evaluate("active.id")==key


def all_panels(page):
    open_details(page)
    panels=page.evaluate("list.map(x=>x.id)")
    for name in panels:
        page.evaluate("id=>{choose(id);render()}",name)
        fits(page)
        assert page.locator(".maincard").count()==1
        if name in ("meta","links"):
            continue
        assert page.locator('.bar[aria-pressed="true"]').count()==1
        assert page.locator('.card').count()==2
        assert page.evaluate("active.n>0&&active.n<=active.den"),name
        assert page.evaluate("active.ranked.every(s=>amount(s,active.id)>0&&amount(s,active.id)<=s[active.base])"),name
        assert page.evaluate("""[...document.querySelectorAll('.track i')].every(i=>parseFloat(i.style.width)<=100)""")
    return panels


def check_view(page, rich):
    assert page.locator("#load").is_visible()==rich
    assert page.locator("h1").inner_text().startswith("workbook13.xlsx")
    assert page.evaluate("!book.copy&&phase==='open'&&result.state==='high'&&calculation.state==='high'")
    if page.evaluate("!!example"):
        click(page,'gallery')
        click(page,'auto')
        assert page.evaluate("book===example && calculation.state==='high' && phase==='calc'")
        assert page.evaluate("result.state==='clear' && !calculation.manual && location.hash==='#auto'")
        assert page.locator('.probe-row').count()==2
        assert '合成示例' in page.locator('#identity').inner_text()
        assert '编辑与重算' in page.locator('.scope').first.inner_text()
        page.locator('.measurements summary').click()
        assert '6.46' in page.locator('.probe-row').first.inner_text()
        peak=page.locator(".probe-row .track i").first.evaluate("el=>parseFloat(el.style.width)")
        click(page,'spread-ten')
        assert page.evaluate("book===spreadExample && calculation.state==='high' && !calculation.editRisk")
        assert page.evaluate("location.hash==='#spread' && result.state==='clear' && phase==='calc'")
        assert page.locator('.scope').first.inner_text()=='重算'
        page.locator('.measurements summary').click()
        assert '746' in page.locator('.probe-row').first.inner_text()
        ratio=peak/page.locator(".probe-row .track i").first.evaluate("el=>parseFloat(el.style.width)")
        assert 8.5<ratio<8.9,ratio
        assert '12,500' in page.locator('.reason').inner_text()
        assert page.locator('[data-pick="spread-ten"]').get_attribute('aria-pressed')=='true'
        page.evaluate("location.hash='#spread-open'")
        page.wait_for_function("() => phase==='open'")
        assert page.evaluate("location.hash==='#spread-open'")
        page.reload()
        assert page.evaluate("book===spreadExample && phase==='open'")
        click(page,'spread-one')
        assert page.evaluate("phase==='open'&&location.hash==='#auto-open'")
        page.evaluate("switchPhase('calc')")
        assert page.evaluate("location.hash==='#auto'")
        page.reload()
        assert page.evaluate("book===example && current.index===1")
        click(page,'cause-calc-0')
        assert page.evaluate("active.id==='large_areas' && drill")
    click(page,'book-13')
    check_verdicts(page)
    check_navigation(page)
    print("visible chars, Han, height",13,visible(page),flush=True)
    open_details(page)
    assert "1,218,131" in page.locator(".primary-count").inner_text()
    assert "74.8%" in page.locator(".headline").inner_text()
    assert "99.0%" in page.locator(".ring").inner_text()
    assert "1,213,063" in page.locator(".hero").inner_text()
    assert page.locator('[data-ref="A3:A267363"]').count()==1
    # Exercise copying without touching the user's actual system clipboard.
    page.evaluate("""Object.defineProperty(navigator, 'clipboard', {configurable:true,
       value:{writeText:async text=>window.captured=text}})""")
    page.locator('[data-ref="A3:A267363"]').click()
    assert page.evaluate("window.captured")=="A3:A267363"
    page.evaluate("delete navigator.clipboard")
    click(page,'sheet-8')
    assert page.evaluate("current.index")==8
    click(page,'expand')
    assert page.locator(".bar").count()==9
    click(page,"sheet-16")
    assert "195" in page.locator(".selection").inner_text()
    assert page.locator(".bar").count()==4
    assert page.locator('.bar[aria-pressed="true"]').get_attribute("data-pick")=="sheet-16"
    metric(page,"columns")
    assert "1,224,050" in page.locator(".primary-count").inner_text()
    metric(page,"other")
    assert "10,991" in page.locator(".primary-count").inner_text()
    assert "10,448" in page.locator(".selection").inner_text()
    assert page.locator(".position").count()>=2
    metric(page,"na")
    assert "629,302" in page.locator(".primary-count").inner_text()
    metric(page,"formula")
    assert page.locator(".fnrow").count() and "VLOOKUP" in page.locator(".fnrow").first.inner_text()
    metric(page,"shared_children")
    assert "11,065" in page.locator(".primary-count").inner_text()
    page.locator("#raw summary").click()
    click(page,"sort-external")
    assert page.locator("#grid tbody tr").count()==16
    assert "534,679" in page.locator("#grid tbody tr").first.inner_text()
    assert page.locator("#raw").evaluate("(e)=>e.open")
    click(page,"book-15")
    assert not page.locator("#raw").count()
    print("visible chars, Han, height",15,visible(page),flush=True)
    open_details(page)
    assert "18,538,183" in page.locator(".primary-count").inner_text()
    assert "98.4%" in page.locator(".ring").inner_text()
    assert "63,823" in page.locator(".big").inner_text()
    assert page.locator('[data-ref="A868:IS64690"]').count()==1
    click(page,"sheet-12")
    assert "2,093,327" in page.locator(".selection").inner_text()
    metric(page,"meta")
    for value in ("2,638","3,030"):
        assert value in page.locator(".maincard").inner_text()
    metric(page,"links")
    assert "4,105" in page.locator(".maincard").inner_text()
    metric(page,"external")
    assert "13,257" in page.locator(".primary-count").inner_text()
    page.locator('#picker [data-pick="book-13"]').focus()
    page.keyboard.press('Enter')
    assert page.evaluate("book.id===13&&document.activeElement.dataset.pick==='book-13'")
    open_details(page)
    page.locator('[data-pick="sheet-15"]').focus()
    page.keyboard.press('Space')
    assert page.evaluate("current.index===15&&document.activeElement.dataset.pick==='sheet-15'")
    for width in (320,375,390,550,600,741,768,840,860,900,1030,1120,1360,1440):
        page.set_viewport_size(dict(width=width,height=850))
        for i in (13,15):
            click(page,'book-'+str(i))
            fits(page)
            if width in (320,390,768,900,1360):
                panels=all_panels(page)
                assert 'rows' not in panels and 'other' in panels
                page.locator('#raw summary').click()
                fits(page)
    page.set_viewport_size(dict(width=1360,height=940))
    click(page,"book-13")


def cost_of_decision(page):
    """Time only extracting the signals and making a decision. No DOM, file I/O or engine calls."""
    measures=page.evaluate("""() => {
      const suite=[...books,...copies];
      const large=structuredClone(original(11));
      // Maximum sheet count tracked by the observer, with a different set of
      // objects per sheet to avoid timing a cache of the same object.
      large.profile.sheets=Array.from({length:128},(_,k)=>({
         ...structuredClone(large.profile.sheets[k%large.profile.sheets.length]),index:k+1}));
      large.metrics.sheets=128;
      suite.push(large);
      const inputs=suite.map(b=>{
         const report={profile:b.profile,findings:b.findings.map(f=>({
           ...f,object:'xl/externalLinks/externalLink'+f.part+'.xml',
           scope:f.recovery?'repair':'optimize',goals:f.recovery?['recovery']:['startup']
         }))};
         return {report,b};
      });
      let checksum=0;
      const data=inputs.map(()=>[]);
      for(let r=-4;r<25;r++)for(let k=0;k<inputs.length;k++){
        const i=(r+k+inputs.length)%inputs.length;
        const {report,b}=inputs[i];
        const start=performance.now();
        for(let j=0;j<250;j++){
           const input={metrics:b.metrics,profile:report.profile,xls:b.xls,findings:signals(report)};
           const v=diagnose(input),c=diagnoseCalculation(input,v);
           const plan=diagnosticPlan(v,c);
           checksum+=v.state.length+v.issues.length+c.state.length+c.issues.length+plan.items.length+plan.state.length;
        }
        if(r>=0)data[i].push(1000*(performance.now()-start)/250);
      }
      if(checksum===0)throw Error('no decisions');
      return data;
    }""")
    medians=[median(v) for v in measures]
    print("decision us (250/batch, 25 batches), 30 medians",
          round(min(medians[:-1]),2), round(max(medians[:-1]),2),
          "13/15/10/11", [round(medians[i-1],2) for i in (13,15,10,11)],
          "128 sheets", round(medians[-1],2),flush=True)

    # Isolate only the new, workbook-level summarisation. Fixed-size batches
    # amortise the browser clock resolution. The earlier decisions are inputs.
    results=page.evaluate("""() => {
      const suite=[...books,...copies,example,spreadExample].map(b=>{
        const o=diagnose(b); return [o,diagnoseCalculation(b,o)];
      });
      const times=suite.map(()=>[]);
      let check=0;
      for(let r=-4;r<25;r++)for(let k=0;k<suite.length;k++){
        const i=(r+k+suite.length)%suite.length;
        const [o,c]=suite[i],start=performance.now();
        for(let j=0;j<2000;j++){
          const p=diagnosticPlan(o,c);
          check+=p.items[0].signals.length+p.state.length+p.items.length;
        }
        if(r>=0)times[i].push(1000*(performance.now()-start)/2000);
      }
      if(check===0)throw Error('no projects');
      return times;
    }""")
    print("projects only, us (2000/batch, 25 batches), slowest median / batch mean",
          round(max(map(median,results)),2),round(max(map(max,results)),2),flush=True)


def check_layout(page):
    times=page.evaluate("""async()=>{
      await document.fonts.ready;
      const target=[original(13),original(15),original(10),original(11)];
      const ms=target.map(()=>[]);
      for(let round=-2;round<30;round++)for(const [i,b] of target.entries()){
        const input=structuredClone(b),start=performance.now();
        init(input);render();
        if(!$('view').getBoundingClientRect().height)throw Error('empty view');
        if(round>=0)ms[i].push(performance.now()-start);
        await new Promise(requestAnimationFrame);
      }
      return ms;
    }""")
    for rows in times:
        print("view layout n, median ms, max ms",len(rows),round(median(rows),2),round(max(rows),2))
    page.set_viewport_size(dict(width=715,height=990))
    for num in (13,15):
        click(page,'book-'+str(num))
        page.emulate_media(media="print")
        assert page.evaluate("document.documentElement.scrollWidth<=innerWidth+1")
        assert page.locator("#verdict").is_visible() and not page.locator(".switch").is_visible()
        assert not page.locator('#verdict .outline:visible,.jump-menu:visible').count()
        page.evaluate("drill=true;render()")
        assert page.locator(".hero").is_visible()
        assert len(page.pdf(format='A4',print_background=True))>8000
        page.emulate_media(media="screen")
    page.set_viewport_size(dict(width=1360,height=940))



def inspect_demo(page,path,wait):
    page.locator("#file").set_input_files(path)
    page.wait_for_function(wait,timeout=60000)
    assert not page.locator("#status").inner_text(),(path.name,page.locator("#status").inner_text())
    assert page.evaluate("book.id===0") and page.evaluate("book.name")==path.name
    assert not page.locator('.reference').count()
    assert not page.locator('.phases,.overview,.measurements').count()
    assert not page.locator('#repairs[open],.quiet .repair-entry').count()
    assert not page.locator('.probe-row,.phase .time').count()
    open_details(page)
    return page.evaluate("book")


def check_without_times(page):
    """The local report cannot depend on the demonstration's known edit times."""
    for width in (320,770,1260):
        page.set_viewport_size(dict(width=width,height=860))
        for key in (7,13,-8,99):
            page.evaluate("""i=>{
                const b=structuredClone(i===99?example:i>0?original(i):saved(-i));
                b.id=0;b.name="未知文件.xlsx";b.ms=7;
                b.profile.sheets.forEach(s=>s.title="表"+s.index);
                init(b);switchPhase("calc",false);render();
            }""",key)
            assert not page.locator('.phase .time,.probe-row,.reference').count()
            if key==-8:
                assert '跨簿整列查找' in page.locator('.project-name').first.inner_text()
                assert '2,506' in page.locator('.hotbar').first.inner_text()
            else:
                panel='#body-lookup' if key==7 else '#body-ranges'
                assert page.locator(panel+' .source-links .path:visible').count()==(2 if key==7 else 1)
                if key==7:
                    assert '表42 · A 列' in page.locator('#body-lookup .source-links').inner_text()
                if key==99:
                    assert '表3 · A1' in page.locator('.source-links').inner_text()
            fits(page)
        page.evaluate("""()=>{
            const weird=structuredClone(book);
            weird.profile.sheets[0].title='<img src=x>'+('郊区仓库'.repeat(5));
            weird.profile.sheets[2].title='B'.repeat(31);
            init(weird);switchPhase("calc",false);render();
        }""")
        assert not page.locator('#verdict img').count()
        fits(page)
    page.set_viewport_size(dict(width=1360,height=940))
    page.evaluate("switchTo(original(13))")
    print("unmeasured reports, per-input examples, no workbook-specific times",flush=True)


def check_windows(page, variant="windows-recheck"):
    """How much of the diagnosis survives the short direct-repair probe?"""
    root=LAB/"runs"
    name=f"repair-{variant}"
    source=root/(name+"-pairs.json")
    if not source.exists():
        return
    pairs=json.loads(source.read_bytes())
    assert set(pairs)=={f"workbook{i}" for i in range(1,16)}
    hashes={k:sha(binary("repair",k).read_bytes()) for k in ("base","previous","trial")}
    if variant in ("adaptive","bounded"):
        hashes["windows"]=hashes["trial"]
        hashes["trial"]=sha(binary("repair",variant).read_bytes())
    diagnoses=[]
    for i in range(1,16):
        key=f"workbook{i}"
        f=next((ROOT/"sample").glob(key+".xls*"))
        rec=pairs[key]
        assert rec['builds']==hashes and rec['sha']==sha(f.read_bytes()) and len(rec['rows'])>=12
        saved=json.loads((root/f"{name}-{key}.json").read_bytes())
        assert sha(stable(saved['profile']))==rec['report']
        assert sha(stable(saved['original']))==rec['original']
        summary=page.evaluate("""([i,item])=>{
            const model=item.original[0], profile=item.profile;
            const lite={profile,metrics:model.metrics,xls:model.format==='xls',
                        findings:signals({...model,profile})};
            function both(b){
                const o=diagnose(b), c=diagnoseCalculation(b,o);
                return [o,c].map(x=>[x.state,x.issues[0]?.key,x.issues[0]?.index,x.gap]);
            }
            init({...lite,id:0,name:'CLI.xlsx',bytes:1,ms:0});
            switchPhase('calc',false);
            render();
            return [both(original(i)),both(lite)];
        }""",[i,saved])
        full,quick=summary
        diagnoses.append((quick,page.evaluate("calculation.issues.map(x=>[x.key,x.index,x.input?.id])")))
        if any(s["coverage"]!="full" for s in saved["profile"]["sheets"]):
            assert all(x[0]!="clear" for x in quick)
            note=page.locator("#identity .file-status")
            assert note.is_visible() and note.inner_text()==page.evaluate("gaps[plan.gap]")
        if i==7:
            assert quick[1][1:3]==['search',23]
        if i==13:
            if not page.locator('#body-ranges').is_visible():
                click(page,'project-ranges')
            assert 'D、K、R' in page.locator("#body-ranges").inner_text()
            assert page.evaluate("calculation.issues.some(q=>q.key==='conditional' && q.index===1 && q.input?.id===10)")
            assert '仅分析了部分数据' in page.locator("#identity").inner_text()
        fits(page)
        print("CLI coverage",name,i,rec["rows"][0]["observed"],full,quick,flush=True)
    return diagnoses


def check_limited(page):
    """Replay the actual timed partial profiles. A time limit must not turn a risk into an all-clear."""
    from collections import Counter
    for mode in ("client","web"):
        pairs=json.loads((LAB/"runs"/f"{mode}-trial-pairs.json").read_bytes())
        changed=Counter()
        limited=0
        for name, rec in pairs.items():
            count=Counter(x["limited"] for x in rec["rows"] if "limited" in x)
            for digest,n in count.items():
                profile=json.loads((LAB/"runs"/"limited"/(digest+".json")).read_bytes())
                sample=int(name.removeprefix("workbook"))
                original, observed=page.evaluate("""([i,p])=>{
                    const b=original(i);
                    function verdicts(book){
                        const o=diagnose(book), c=diagnoseCalculation(book,o);
                        const p=diagnosticPlan(o,c),q=p.items[0].signals[0]?.q;
                        const cards=projectCards(book,p,o,c);
                        const matches=relatedActions(book,cards,previewGroups(book.findings));
                        if(cards.some(k=>k.state==='unknown'&&matches.get(k.id)?.length))
                            throw Error('A limited category offered an action without evidence');
                        if(/undefined|NaN|Infinity/.test(JSON.stringify(cards)))
                            throw Error('Invalid display model for partial profile');
                        return [...[o,c].map(v=>[v.state,v.issues[0]?.key,v.issues[0]?.index]),
                                [p.state,q?.key,q?.index]];
                    }
                    return [verdicts(b), verdicts({...b,profile:p})];
                }""",[sample,profile])
                limited+=n
                for stage,a,b in zip(("open","calculate","projects"),original,observed,strict=True):
                    assert b[0]!="clear",(mode,name,stage,digest)
                    if a!=b:
                        changed[name,stage,tuple(a),tuple(b)]+=n
        print("limited profiles",mode,limited,"changes to leading risk or location",dict(changed),flush=True)


def assert_live_verdicts(page,source):
    if page.evaluate("partial && !book.xls"):
        assert page.evaluate("result.state!=='clear' && calculation.state!=='clear' && plan.state!=='clear'")
        return
    equal=page.evaluate("""copy=>{
        const b=(copy?copies:books).find(x=>x.name===book.name);
        const o=diagnose(b),c=diagnoseCalculation(b,o);
        return [[result,calculation,plan],[o,c,diagnosticPlan(o,c)]];
    }""",source=="copies")
    assert equal[0]==equal[1],(page.evaluate("book.name"),equal)


def check_live(page,others):
    from cases import CASES, SHAPES, check
    element=page.locator("#file")
    wait="() => !document.getElementById('load').disabled"
    element.set_input_files(ROOT/"sample/workbook13.xlsx")
    page.locator("#cancel").click(timeout=3000)
    assert page.locator("#load").is_enabled()
    assert page.locator("#verdict").is_visible()
    for name in ("invalid.xlsx","invalid.tsv"):
        element.set_input_files(dict(name=name,mimeType="application/octet-stream",buffer=b"bad"))
        page.wait_for_function(wait,timeout=10000)
        assert page.locator(".err").is_visible()
        assert not page.locator("#verdict").is_visible()
        page.locator("#back").click()
        assert page.locator("#verdict").is_visible()
    assert page.evaluate("book.id===15")
    if (CASES/"syntax.xlsx").exists():
        import openpyxl
        from io import BytesIO
        foreign=openpyxl.Workbook()
        foreign.active.title="预算 '27"
        foreign.active["B4"]=14
        sheet=foreign.create_sheet("明细 & 校验")
        for i in range(1,151):
            sheet.cell(i,3,"=Unseen_Fx42('预算 ''27'!B4,B"+str(i)+")")
        mem=BytesIO()
        foreign.save(mem)
        element.set_input_files(dict(name="中文 & 空格.xlsx",mimeType="application/octet-stream",buffer=mem.getvalue()))
        page.wait_for_function(wait,timeout=10000)
        assert page.evaluate("active.id==='other' && active.n===150 && book.profile.frequent.other[0]==='UNSEEN_FX42'")
        assert page.evaluate("location.hash===''")
        open_details(page)
        assert "预算 '27" in page.locator(".cards").inner_text()
        assert page.locator('[data-ref="C1:C150"]').count()==1
        metric(page,"formula")
        assert "UNSEEN_FX42" in page.locator(".fnrow").first.inner_text()
        print("generic unknown function, quoted Unicode sheet, positions",flush=True)
        data=inspect_demo(page,CASES/"syntax.xlsx",wait)
        check("syntax",data["profile"]["sheets"])
        assert page.evaluate("active.id==='other'&&active.n===7")
        assert page.locator('[data-ref="A1:A3"]').is_visible()
        assert page.evaluate("book.profile.sheets[0].refs.targets.reduce((n,x)=>n+x.n,0)")>7
        panels=all_panels(page)
        assert {'rows','area','columns','other','external','dynamic','structured','spill'}<=set(panels)
        metric(page,"area")
        assert "996" in page.locator(".cards").inner_text()
        assert "FILTER" in [f[0] for f in data['profile']['sheets'][0]['refs']['groups']['area']['common']]
        # Stress the escaping, long labels and limits without storing workbook data.
        page.set_viewport_size(dict(width=320,height=880))
        page.evaluate("""()=>{
          const b=structuredClone(book);
          b.name='<img src=x onerror=alert(1)>'+('W'.repeat(150))+'.xlsx';
          b.profile.sheets[0].title='<svg onload=bad()>'+('X'.repeat(20));
          b.profile.sheets[0].refs.groups.area.common=[['<b>text</b>',1]];
          b.profile.sheets[0].refs.clipped=true;
          init(b);render();
        }""")
        assert page.locator("h1 img, .headline svg, .bar svg[onload]").count()==0
        assert page.evaluate("result.state==='unknown'")
        open_details(page)
        assert page.locator(".warning").is_visible()
        fits(page)
        page.evaluate("""()=>{
           const b=structuredClone(book);b.profile.sheets=[];b.metrics.sheets=400;
           init(b);render()
        }""")
        assert page.evaluate("result.state==='unknown'")
        open_details(page)
        assert page.locator(".warning").is_visible() and not page.locator(".bar").count()
        page.set_viewport_size(dict(width=1360,height=940))
        click(page,"book-13")
        if others:
            for name in SHAPES:
                data=inspect_demo(page,CASES/f"{name}.xlsx",wait)
                check(name,data["profile"]["sheets"])
                fits(page)
                if name=="running":
                    assert page.evaluate("result.state==='high'&&active.id==='large_areas'")
                    assert '400,010' in page.locator('.maincard').inner_text()
                if name in ("values","ledger"):
                    assert page.evaluate("result.state==='clear' || partial")
                if page.evaluate("partial"):
                    assert page.evaluate("result.state!=='clear' && result.gap==='partial' && calculation.state!=='clear'")
                    assert page.locator('.warning').count()
                    assert page.locator('.bar .track, .bar[aria-pressed=true] .track').count()==0
                    assert page.locator('[data-pick^="sort-"]').count()==0
                    assert not page.locator('.bar small').first.inner_text()
                    assert '全簿' in page.locator('.warning').first.inner_text()
                else:
                    assert data["profile"]["sheets"][0]["rows"]==50000
                    if name=="running":
                        metric(page,'area')
                        assert "50,000" in page.locator(".cards").inner_text()
                print("generated",name,data["profile"]["sheets"][0]["coverage"],
                      page.evaluate("[result.state,result.issues[0]?.key]"),flush=True)
            twin=CASES/"outlier.xlsx"
            if twin.exists():
                data=inspect_demo(page,twin,wait)
                assert data["profile"]["sheets"][0]["large_areas"]==1
                assert page.evaluate("result.state==='watch'&&active.id==='other'")
                print("single large area is not a recurring hotspot",flush=True)
            if (CASES/'fixed-large-data.xlsx').exists():
                for key,state,signal in (
                    ('fixed-small','clear',None), ('fixed-mid','clear',None),
                    ('fixed-large','watch','other'), ('fixed-small-data','clear',None),
                    ('fixed-mid-data','watch','large_areas'),('fixed-large-data','high','large_areas')
                ):
                    data=inspect_demo(page,CASES/f'{key}.xlsx',wait)
                    s=data["profile"]["sheets"][0]
                    assert s["refs"]["large_bounds"]==10
                    verdict=page.evaluate("result")
                    assert verdict["state"]==state,(key,verdict)
                    if signal:
                        assert verdict["issues"][0]["key"]==signal
                    if signal=='large_areas':
                        page.evaluate("switchPhase('open')")
                        assert verdict["issues"][0]["target"]==3
                        assert 'Summary → Data' in page.locator('#body-ranges').inner_text()
                        click(page,'cause-open-0')
                        assert page.evaluate("current.index===1 && active.id==='large_areas'")
                    fits(page)
                print("fixed references and target data density",flush=True)
                from controls import PROBES
                if (CASES/"average.xlsx").exists():
                    for key in PROBES:
                        data=inspect_demo(page,CASES/f'{key}.xlsx',wait)
                        d=page.evaluate("result")
                        expected='clear' if key in ('right','below') else 'high' if key=='average' else 'watch'
                        assert d['state']==expected,(key,d)
                        if expected!='clear':
                            q=d['issues'][0]
                            assert q['key']=='large_areas' and q['target']==(1 if key=='local' else 3)
                            assert (q['aggregate']>0)==(key not in ('index','rows'))
                        fits(page)
                    print('target location, same-sheet, reductions and indexed reads',flush=True)
    for i in (13,15):
        path=ROOT/"sample"/f"workbook{i}.xlsx"
        a=inspect_demo(page,path,wait)
        b=page.evaluate("books.find(b=>b.name===book.name)")
        assert_live_verdicts(page,"books")
        assert a["findings"]==b["findings"]
        for key in ("links","directories","manual","saved_calculation","force_full"):
            assert a["profile"][key]==b["profile"][key]
        if page.evaluate("partial"):
            assert not a["profile"]["frequent"]
        else:
            assert a["profile"]["frequent"]==b["profile"]["frequent"]
        for s,t in zip(a["profile"]["sheets"],b["profile"]["sheets"],strict=True):
            if s["coverage"]=="full":
                assert all(s[k]==v for k,v in t.items()),(i,t['index'])
            else:
                assert s["coverage"] in ("budget","sampled") and s["formulas"]<=t["formulas"]
        assert all(a["metrics"][k]==v for k,v in b["metrics"].items())
        print("live profile",i,round(a['ms'],2),flush=True)
    if not others:
        return
    total=complete=0
    for path in sorted((ROOT/"sample").glob("workbook*.xls*")):
        if path.stem in ("workbook13","workbook15"):
            continue
        base,_=run(path,"client","base",None)
        current,_=run(path,"client","trial",None)
        expected=current["report"].pop("profile")
        assert base==current
        data=inspect_demo(page,path,wait)
        fixture=page.evaluate("books.find(b=>b.name===book.name)")
        assert data["findings"]==fixture["findings"]
        assert_live_verdicts(page,"books")
        if path.suffix=='.xls':
            assert data['xls'] and data['metrics']==base['report']['metrics']
            assert page.locator(".warning").is_visible() and not page.locator(".bar").count()
            print("additional XLS",path.stem,flush=True)
            continue
        got=data["profile"]
        for s,t in zip(expected["sheets"],got["sheets"],strict=True):
            total+=1
            if t["coverage"]=="full" and s["coverage"]=="full":
                assert s==t,(path.name,s["index"])
                complete+=1
        fits(page)
        panels=all_panels(page)
        print("additional XLSX",path.stem,len(got["sheets"]),panels[:3],flush=True)
    print("compared full sheets",complete,"/",total,flush=True)
    for path in sorted((ROOT/"repaired").glob("workbook*.xls*")):
        data=inspect_demo(page,path,wait)
        expected=page.evaluate("copies.find(b=>b.name===book.name)")
        assert data['findings']==expected['findings']
        for s,t in zip(data['profile']['sheets'],expected['profile']['sheets'],strict=True):
            if s['coverage']=='full':
                assert all(s[k]==v for k,v in t.items()),(path.name,t['index'])
        assert_live_verdicts(page,"copies")
        fits(page)
    print("15 matching copy reports",flush=True)


def check_control_uploads(page,directory):
    """Give the live worker identically named inputs, with no case IDs or Excel timings."""
    from measure import cached_files, cached_shapes
    controls=cached_shapes()
    wait="() => !document.getElementById('load').disabled"
    for path in cached_files(directory):
        raw=path.read_bytes()
        case=controls[sha(raw)]
        page.locator("#file").set_input_files(dict(name="同名测试.xlsx",mimeType="application/octet-stream",buffer=raw))
        page.wait_for_function(wait,timeout=60000)
        assert page.evaluate("book.id===0 && book.name==='同名测试.xlsx' && location.hash===''")
        assert not page.locator('.phase .time,.probe-row,.reference').count()
        assert not page.locator("#status").inner_text()
        actual,want=page.evaluate("""ref=>{
            const opening=diagnose(ref);
            return [[result,calculation],[opening,diagnoseCalculation(ref,opening)]];
        }""",{"metrics":case['metrics'],"profile":case['profile']})
        if page.evaluate("partial"):
            assert all(v['state']!='clear' for v in actual)
        else:
            assert actual==want,case['name']
        if case['name'] in ('fixed-mid-data','sum'):
            assert page.evaluate("phase==='calc' && calculation.state==='high' && !calculation.editRisk")
            assert page.locator('.scope').first.inner_text()=='重算'
            assert "12,500" in page.locator(".reason").inner_text()
        if case['name']=='single-input':
            assert page.evaluate("phase==='calc' && result.state==='clear' && calculation.editRisk")
            assert "Data · A1" in page.locator(".source-links").inner_text()
            assert "125,000" in page.locator(".reason").inner_text()
            click(page,"cause-calc-0")
            assert page.evaluate("drill && current.index===1 && active.id==='large_areas'")
        fits(page)
        print("same name",case['name'],actual[0]['state'],actual[1]['state'],flush=True)


def verify(outputs=False, quick=False, others=False, cached=None):
    if outputs:
        check_benchmarks()
    with sync_playwright() as p:
        browser=p.chromium.launch()
        print("Chromium",browser.version,flush=True)
        page=browser.new_page(locale="zh-CN")
        errors=[]
        page.on("pageerror",lambda e:errors.append(str(e)))
        page.on("request",lambda r:errors.append("network") if r.url.startswith(("http:","https:")) else None)
        for src in (DEMO,LIVE):
            page.goto(src.as_uri())
            assert not errors and page.locator('#verdict').is_visible(), (src.name,errors)
            check_view(page,src==LIVE)
            check_without_times(page)
            print("layout and interactions",src.name,flush=True)
        check_layout(page)
        cost_of_decision(page)
        if not quick:
            check_live(page,others)
            if cached:
                check_control_uploads(page,cached)
        assert not errors,errors
        if outputs:
            # A clean navigation retires the local report's event listeners and timers.
            page.goto(DEMO.as_uri())
            check_limited(page)
            fixed=check_windows(page)
            for variant in ("adaptive","bounded"):
                observed=check_windows(page,variant)
                if observed and fixed:
                    assert fixed==observed
                    print(variant,"unchanged quick grades, main locations and calculation candidates",flush=True)
            page.set_content('<input type="file" id="file">')
            script=(ROOT/"packages/sdk/src/worker.js").read_text("utf-8")
            with (ROOT/"docs/repaired.csv").open(encoding="utf-8-sig") as f:
                manifest={r["file"]:r for r in csv.DictReader(f)}
            for n in (13,15):
                path=ROOT/"sample"/f"workbook{n}.xlsx"
                page.locator("#file").set_input_files(path)
                results=[page.evaluate(EXECUTE,dict(script=script,encoded=base64.b64encode(
                    binary("web",variant).read_bytes()).decode())) for variant in ["base","trial"]]
                assert results[0]==results[1]
                assert sha(path.read_bytes())==manifest[path.name]["sample_sha256"]
                assert results[0]["hash"]==manifest[path.name]["output_sha256"]
                print("identical result and Blob hash", n, results[0]["hash"],flush=True)
        assert not errors,errors
        browser.close()


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--outputs",action="store_true")
    parser.add_argument("--others",action="store_true",help="also check the other 13 original workbooks and dense fixtures")
    parser.add_argument("--quick",action="store_true")
    parser.add_argument("--cached",metavar="LAB_DIR",help="read the generated controls using identical filenames")
    args=parser.parse_args()
    if (args.others or args.cached) and args.quick:
        parser.error("--others and --cached require live inspections")
    verify(args.outputs,args.quick,args.others,args.cached)
