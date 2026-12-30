import { diagnose, diagnoseCalculation, diagnosticPlan } from "./verdict.js"
'use strict';

// The read-only gallery keeps only counts and object ordinals. The Web
// integration passes live Decision objects from the current preview instead.
const previewRules=['compact-links','blank-styles','dead-names','unused-names'];
function reportSignals(report,profile,keepObjects=false){
  const byPath=new Map(profile.sheets.filter(s=>s.path).map(s=>[s.path,s.index]));
  const relevant=a=>a.scope==='repair'&&a.goals.includes('recovery');
  return [...report.findings,...(report.optional||[])]
    .filter(a=>relevant(a)||previewRules.includes(a.rule))
    .map(a=>({rule:a.rule,count:a.count,index:byPath.get(a.object)||0,...(keepObjects?{object:a.object}:{}),
      part:+(/^xl\/externalLinks\/externalLink(\d+)\.xml$/.exec(a.object)?.[1]||0),recovery:relevant(a)}));
}

// Read exactly the analysis snapshot already retained by Review. Older
// engines do not provide sheet evidence and must not show a green result.
function inspectPerformance(report,profile){
  if(!report||!Array.isArray(profile?.sheets))return;
  const input={metrics:report.metrics,profile,findings:reportSignals(report,profile,true),
    xls:report.format==='xls'||report.metrics.xf!=null};
  const open=diagnose(input),calc=diagnoseCalculation(input,open),plan=diagnosticPlan(open,calc);
  // Ordinarily the user stays in the repair view and only the icon is needed.
  let cards;
  return {input,state:plan.state,gap:plan.gap,get cards(){
    return cards??=projectCards(input,plan,open,calc);
  }};
}

// A binding is just a reference to the existing group. Never fabricate IDs,
// derive a plan from a diagnosis, change selection, or imply full coverage.
function relatedActions(input,cards,groups){
  const out=new Map(),owners=new Map(),recoveryObjects=new Set(),formats=new Set();
  const watch=cards.filter(c=>c.state==='high'||c.state==='watch'||c.state==='blocked');
  for(const card of watch){
    out.set(card.id,[]);
    if(card.id==='structure'){
      for(const f of input.findings)if(f.recovery){
        owners.set(f.rule,card);
        recoveryObjects.add(f.rule+'/'+(f.object??f.index));
      }
    }else if(card.id==='links')owners.set('compact-links',card);
    else if(card.id==='format'&&card.key==='styles'){
      owners.set('blank-styles',card);
      for(const index of card.affected)formats.add(index);
    }else if(card.id==='names'){
      owners.set('dead-names',card);
      owners.set('unused-names',card);
    }
  }
  if(!owners.size)return out;
  const sheet=new Map(input.profile.sheets.filter(s=>s.path&&s.index).map(s=>[s.path,s.index]));
  const caches=new Set(input.findings.filter(f=>f.rule==='compact-links'&&f.count>0&&(f.object||f.part))
    .map(f=>f.object??f.part));
  for(const g of groups){
    const card=owners.get(g.rule);
    if(!card)continue;
    const applies=g.actions.some(a=>{
      if(a.rule!==g.rule||!(a.count>0))return false;
      if(card.id==='structure'){
        const recovery=a.recovery??(a.scope==='repair'&&a.goals?.includes('recovery'));
        return recovery&&recoveryObjects.has(a.rule+'/'+(a.object??a.index));
      }
      if(a.scope&&a.scope!=='optimize')return false;
      if(card.id==='links')return caches.has(a.object??a.part);
      if(card.id==='format')return formats.has(a.index??sheet.get(a.object));
      return card.id==='names';
    });
    if(applies)out.get(card.id).push(g);
  }
  return out;
}

const projectLabels={
  links:'外链目录', names:'定义名称', format:'空白格式与布局', load:'公式加载',
  lookup:'整列查找', ranges:'大范围计算', repeat:'动态与易失公式', data:'数据量与空记录', structure:'文件结构'
};
const gradeLabels={blocked:'打开异常',high:'严重',watch:'留意',clear:'正常',unknown:'未评估'};
const gaps={
  opaque:'部分公式无法解析',area:'大区域统计不全',xls:'XLS 缺少逐表数据',
  partial:'仅分析了部分数据',clipped:'引用跟踪不完整',shared:'共享公式正文不足',
  inputs:'部分输入未跟踪',blocked:'打开异常，暂不评估速度'
};
const faults={'name-ref':'定义名称','link-title':'外链表名','copies':'打印份数','formula':'公式写法',
 'query-range':'查询区域名称','control':'控件声明','rebuild-biff':'工作簿结构','sst-runs':'共享字符串'};
const issueNames={
  links:'外链目录',names:'定义名称',styles:'空白格式',layout:'行列布局',external:'跨工作簿公式',other:'跨表公式',
  formulas:'公式量',content:'数据量',cells:'单元格记录',conditional:'整列条件汇总',lookups:'跨簿整列查找',
  search:'整列精确查找',large_areas:'大区域引用',dynamic:'动态引用',volatile:'易失函数',input:'集中引用',broad:'整行整列计算'
};
function scopeOf(item,calculation){
  const lead=item.signals.filter(s=>s.q.high===(item.state==='high'));
  const open=lead.some(s=>s.phase==='open'),calc=lead.some(s=>s.phase==='calc');
  const recalc=calculation.manual?'手动重算':calculation.editRisk&&lead.some(s=>s.phase==='calc'&&!s.rank)?'编辑与重算':'重算';
  return [open?'打开':'',calc?recalc:''].filter(Boolean).join(' · ');
}

// One text-only model for the Vue review and the independent HTML report.
// No HTML from workbook data. Renderers escape labels at the final boundary.
function projectCards(book,plan,opening,calc){
  const {metrics,profile}=book;
  const rows=profile.sheets.filter(s=>s.index&&s.refs?.groups&&
    (s.coverage==='full'||(s.rows&&['budget','sampled'].includes(s.coverage))));
  const sheet=new Map(rows.map(s=>[s.index,s]));
  const partial=opening.gap==='partial'||rows.some(s=>s.coverage!=='full');
  const fmt=n=>n.toLocaleString('zh-CN');
  const num=n=>n>=1e8?+(n/1e8).toFixed(1)+' 亿':n>=1e4?+(n/1e4).toFixed(n<1e6?2:1)+' 万':fmt(n);
  const quantity=(n,unit)=>num(n)+(n>=1e4?'':' ')+unit;
  const pct=(n,t)=>!t?'':n===t?'100%':n>0&&n/t<.001?'<0.1%':n<t&&n/t>=.9995?'>99.9%':(n*100/t).toFixed(1)+'%';
  const total=(a,f)=>a.reduce((v,s)=>v+f(s),0);
  const count=(s,k)=>s.refs.groups[k]?.n??(k==='other'?s.refs.other:s[k])??0;
  const sum=k=>total(rows,s=>count(s,k));
  const label=s=>s.title||'第 '+s.index+' 表';
  const dest=i=>sheet.has(i)?label(sheet.get(i)):'第 '+i+' 表';
  function col(n){
    let str='';
    for(;n>0;n=Math.floor((n-1)/26))str=String.fromCharCode(65+(n-1)%26)+str;
    return str;
  }
  const coord=a=>col(a[0])+a[1];
  const source=a=>dest(a.id)+' · '+(!a.row?(a.cols||[a.col]).map(col).join('、')+' 列':
    !a.col?'第 '+fmt(a.row)+' 行':col(a.col)+a.row);
  const caption=a=>a.every(s=>!s.title)?'第 '+a.map(s=>s.index).join('、')+' 表':a.map(label).join('、');
  function cols(s,k){
    const g=s.refs.groups[k],pos=g?.positions?.slice(0,2)||[];
    if(!g?.n||!pos.length||total(pos,p=>p.n)<.65*g.n)return '';
    const top=pos[0].n>=.9*g.n?pos.slice(0,1):pos;
    return top.map(x=>x.col).sort((x,y)=>x-y).map(col).join('、')+' 列';
  }
  function location(signal,focus,ranked){
    const {q,phase}=signal,k=q.key;
    if(k==='links')return q.parts?fmt(q.parts)+' 个外链缓存':'工作簿 · 外部链接';
    if(k==='names')return '名称管理器';
    if(!focus.length)return partial&&ranked.length===1?label(ranked[0]):
      (partial?'已读部分':'分布在')+(ranked.length?' '+fmt(ranked.length)+' 张表':'');
    const s=focus[0],h=s.formatted,name=caption(focus);
    if(k==='large_areas'){
      if(phase==='open'&&q.target&&q.target!==s.index)return name+' → '+dest(q.target);
      if(s.refs.largest)return name+' · '+col(s.refs.largest[1])+s.refs.largest[2];
    }
    if(phase==='calc'){
      if(k==='search')return name+' · '+q.refs.map(a=>coord(a.at)).join('、');
      const seq=k==='conditional'?s.groups:k==='lookups'?s.locations:null;
      if(q.exact&&seq?.length)return name+' · '+seq.slice(0,2).map(p=>col(p.col)).join('、')+
        (seq.length>2||s.truncated?' 等列':' 列');
      if(q.input&&(q.input.n>=1000||k==='input'))return name+' · '+coord(q.input.at);
      return name;
    }
    if(k==='layout')return name+' · 第 '+fmt(h.start)+'–'+fmt(h.end)+' 行';
    if(k==='styles'&&focus.length===1&&s.band_dense&&h?.n&&h.end-h.start>=999)
      return name+' · '+col(s.band_left)+h.start+':'+col(s.band_right)+h.end;
    const c=focus.map(v=>cols(v,q.metric));
    return name+(c[0]&&c.every(v=>v===c[0])?' · '+c[0]:'');
  }
  function summarize({q,phase},focus){
    const k=q.key,a=q.input,n=q.here||q.n,s=focus[0],v=sheet.get(q.layout);
    if(k==='links')return q.dirs?quantity(q.dirs,'条外部表名记录'):quantity(q.compact,'条空缓存记录');
    if(k==='names')return quantity(q.names,'个名称')+(q.local?' · 局部至少 '+quantity(q.local,'个'):'');
    if(k==='layout')return fmt(v.formatted.end-v.formatted.start+1)+' 行仅有格式';
    if(k==='styles')return quantity(q.n,'个带格式空白格')+(v&&v===s?' · 列设置至 '+col(v.last_start):'');
    if(phase==='calc'){
      if(k==='conditional'&&a?.n>=1000)return source(a)+' · '+(a.cols?.length>1?'每列':'')+'至少关联 '+fmt(a.n)+' 个公式';
      if(k==='large_areas'&&a?.n>=1000)return '同一输入至少关联 '+fmt(a.n)+' 个公式';
      if(k==='input')return '至少关联 '+fmt(q.n)+' 个公式'+(q.sheets>1?' · '+fmt(q.sheets)+' 张表':'');
      if(k==='search')return '至少 '+fmt(n)+' 个公式 · 未命中时可能较慢';
      if(k==='conditional')return '至少 '+fmt(n)+' 次整列汇总';
      if(k==='lookups')return (partial?'已读 ':'')+quantity(n,'个公式')+(!partial&&q.here!==q.n?' · 占 '+pct(q.here,q.n):'');
      if(k==='broad')return '至少 '+fmt(n)+' 个整行或整列计算公式';
      if(k==='volatile'||k==='dynamic')return quantity(n,'个公式');
    }
    if(k==='large_areas'){
      if(q.target)return '至少 '+fmt(q.aggregate>=10000?q.aggregate:q.overlap)+' 个'+
        (q.aggregate>=10000?'汇总':'')+'公式引用上万格区域';
      return fmt(q.n)+' 个公式 · 引用范围随公式变化';
    }
    const unit={external:'个公式',other:'个公式',formulas:'个公式格',content:'个非空格',cells:'条单元格记录'}[k];
    const fn=profile.frequent?.[k];
    const suffix=!partial&&fn&&fn[1]>=.8*q.n&&fn[0].length<=24?' · 多数含 '+fn[0]:
      k==='formulas'&&q.bytes>=8*1024**2?' · 正文 '+(q.bytes/1024**2).toFixed(1)+' MiB':'';
    return (partial?'已读 ':'')+quantity(q.n,unit)+suffix;
  }
  function describe(signal){
    const {q,phase}=signal,k=q.key,a=q.input;
    const value=s=>k==='lookups'?s.whole:k==='conditional'?Math.max(0,s.col_calls-s.external_calls):count(s,q.metric);
    const ranked=['names','links'].includes(k)?[]:rows.filter(s=>value(s)>0);
    if(!partial)ranked.sort((a,b)=>value(b)-value(a)||a.index-b.index);
    const n=total(ranked,value);
    let focus=[];
    if(q.index&&sheet.has(q.index))focus=[sheet.get(q.index)];
    else if(!partial&&ranked.length){
      if(value(ranked[0])>=.65*n)focus=ranked.slice(0,1);
      else if(total(ranked.slice(0,2),value)>=.55*n)focus=ranked.slice(0,2);
    }
    const info={key:k,title:issueNames[k],location:location(signal,focus,ranked),text:summarize(signal,focus),
      affected:(focus.length?focus:ranked).map(s=>s.index)};
    const s=focus[0];
    if(k==='links'||k==='names'){
      const total=k==='names'?q.names:q.dirs,part=k==='names'?metrics.ref_errors||0:q.compact;
      if(part&&part<=total)info.split={total,part,label:k==='names'?'含失效引用':'空缓存且未见直接引用'};
    }else if(k==='layout'&&s){
      info.layout={left:col(s.content_right),right:col(s.last_start),start:s.content_right,end:s.last_start};
    }else if(phase==='calc'&&a&&(k==='input'||k==='search'||a.n>=1000)&&s){
      // A sample address is evidence for one pair, even if several columns tie.
      info.paths=(q.refs||[a]).map(t=>({from:source({...t,cols:null}),to:label(s)+' · '+coord(t.at)}));
    }else if(k==='large_areas'&&s?.refs.largest){
      const [area,x,y]=s.refs.largest;
      info.paths=[{from:col(x)+y,to:coord(area.start)+':'+coord(area.end)}];
      info.range=true;
    }else if(n){
      const show=q.byText||partial&&q.index?focus:ranked.slice(0,3);
      info.bars=show.map(s=>({index:s.index,label:label(s),value:value(s),total:partial?0:n}));
      if(!partial&&phase==='open'&&!q.byText&&focus.length&&ranked.length>focus.length)
        info.share=(focus.length===2?'前两表占 ':label(focus[0])+' 占 ')+pct(total(focus,value),n);
      if(partial)info.share='已读部分';
    }
    return info;
  }
  function quiet(id){
    const data={
      links:()=>['links',profile.directories,'条表名记录'],names:()=>['meta',metrics.defined_names,'个名称'],
      format:()=>['styled_empty',sum('styled_empty'),'格'],data:()=>['content',sum('content'),'个非空格'],
      load:()=>['formulas',sum('formulas'),'个公式格'],
      lookup:()=>['cross',plan.localOnly?0:sum('whole'),'个跨簿整列查找'],
      ranges:()=>sum('large_areas')?['large_areas',sum('large_areas'),'个大区域引用公式']:['aggregates',sum('aggregates'),'个条件汇总公式'],
      repeat:()=>sum('dynamic')?['dynamic',sum('dynamic'),'个动态引用公式']:['volatile',sum('volatile'),'个易失公式']
    };
    const [metric,n,unit]=data[id]();
    return n?{metric,text:fmt(n)+' '+unit}:{text:'未见异常'};
  }
  return plan.items.map(item=>{
    const {id,state,signals}=item;
    const card={id,state,title:projectLabels[id],scope:scopeOf(item,calc),affected:[]};
    if(state==='blocked'){
      card.title='打开异常';
      card.faults=[...new Set(opening.recoveries.map(f=>(f.index?dest(f.index)+' · ':'')+(faults[f.rule]||'文件结构')))];
    }else if(signals.length){
      Object.assign(card,describe(signals[0]));
      card.related=signals.slice(1).map(signal=>{
        const other=describe(signal);
        return {title:other.title,text:signal.q.key==='lookups'?quantity(signal.q.n,'个公式'):other.location};
      });
    }else{
      if(id==='lookup'&&plan.localOnly)card.title='本簿整列查找';
      if(id==='load'&&opening.issues.some(q=>q.key==='large_areas'))card.title='其他公式加载';
      if(state==='unknown')card.text='未评估';
      else Object.assign(card,quiet(id));
    }
    return card;
  });
}

export { inspectPerformance, relatedActions, gradeLabels, gaps }
