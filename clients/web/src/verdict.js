'use strict';

// A fixed range can feed a reduction or a single indexed read. Use the
// existing bounded function counts only to corroborate this ambiguous case.
// No function on its own is a risk. Unknown calls never imply a full scan.
const reductions=new Set([
  'SUM','SUMSQ','PRODUCT','AVERAGE','AVERAGEA','COUNT','COUNTA','COUNTBLANK',
  'MIN','MINA','MAX','MAXA','MEDIAN','LARGE','SMALL','SUMPRODUCT',
  'SUMIF','SUMIFS','COUNTIF','COUNTIFS','AVERAGEIF','AVERAGEIFS','MAXIFS','MINIFS',
  'STDEV','STDEVP','STDEV.S','STDEV.P','VAR','VARP','VAR.S','VAR.P','SUBTOTAL','AGGREGATE'
]);
function reductionLowerBound(refs,n){
  if(!n || !refs.functions?.length || refs.functions.length!==refs.functions_total ||
     !Number.isFinite(refs.without_call))return 0;
  // Start with the single-reference lower bound (opaque formulas excluded).
  // Subtract every formula that might have no reduction or a nested lookup.
  // Subtracting one formula more than once only lowers the bound.
  let other=refs.without_call;
  for(const f of refs.functions)if(!reductions.has(f.name))other+=f.n;
  return Math.max(0,n-other);
}

const pointAccess=new Set(['ROWS','COLUMNS','ROW','COLUMN','INDEX']);
function cheapAccess(refs){
  return refs.without_call===0 && !!refs.functions?.length &&
    refs.functions_total===refs.functions.length && refs.functions.every(f=>pointAccess.has(f.name));
}
function areaEvidence(areaSheets,complete,manual,missing,clipped,calc=false){
  let area=null;
  const threshold=calc?10000:100000;
  // Pin this evidence to the specific source sheet. A larger pile of fixed
  // references on a different sheet cannot inherit its corroborating signal.
  for(const s of areaSheets){
    if(calc && cheapAccess(s.refs))continue;
    const n=s.large_areas, varied=s.refs.large_bounds>=1024;
    const volatileOverlap=!manual && s.volatile>=10000 ? s.volatile : 0;
    let target=0, overlap=0;
    const rect=s.refs.largest?.[0];
    if(!varied && !manual && !missing && !clipped && n>=threshold && rect?.start && rect.end){
      // Lower bound on formulas that both contain a large rectangle and
      // mention a specific sheet. Remove all multi-address / opaque cells.
      // Target density is contextual, never an estimate of cells evaluated.
      const targets=[...(s.refs.targets||[])];
      if(Number.isFinite(s.refs.qualified)){
        const local=s.bodies-s.refs.qualified-(s.refs.groups.external?.n||0);
        if(local>0)targets.push({id:s.index,n:local});
      }
      for(const t of targets){
        const dst=complete.get(t.id);
        if(!dst || dst.content<10000)continue;
        const extent=dst.content_end*dst.content_right;
        if(!extent || 2*dst.content<extent)continue;
        // A dense destination is weak evidence when its data and the
        // largest observed rectangle are in different rows or columns.
        const width=(i,end)=>Math.max(0,Math.min(end,Math.max(rect.start[i],rect.end[i]))
          -Math.min(rect.start[i],rect.end[i])+1);
        if(2*width(0,dst.content_right)*width(1,dst.content_end)<rect.size)continue;
        const joint=n+t.n-s.bodies-(s.refs.groups.multiple?.n||0)-(s.refs.opaque||0);
        if(joint>=threshold && (joint>overlap || (joint===overlap && t.id<target))){
          target=t.id;
          overlap=joint;
        }
      }
    }
    if(!varied && !target)continue;
    const aggregate=reductionLowerBound(s.refs,overlap);
    const high=varied ? n>=50000 || volatileOverlap>0 : aggregate>=(calc?100000:250000);
    if(!area || high>area.high || (high===area.high && (n>area.n || (n===area.n && s.index<area.index)))){
      area={n,high,index:s.index,varied,volatileOverlap,target,overlap,aggregate};
    }
  }
  return area;
}

// Opening only. Inputs are already in memory. The file, its name, case
// identifiers, benchmarks and Excel results are deliberately out of scope.
function diagnose({metrics:m={},profile:p={},findings=[],xls=false}){
  const sheets=p.sheets||[], seen=new Set();
  const ids=new Set(), recoveries=[];
  let compact=0, peak=0, parts=0;
  for(const f of findings){
    if(f.recovery && !ids.has(f.rule)){
      recoveries.push({rule:f.rule,index:f.index});
      ids.add(f.rule);
    }
    if(f.rule==='compact-links'){
      compact+=f.count;
      peak=Math.max(peak,f.count);
      parts++;
    }
  }

  let missing=!m.sheets || sheets.length!==m.sheets, clipped=false;
  let formulas=0, bytes=0, external=0, other=0, styled=0, content=0, records=0;
  let longest=0, layout=null, dense=null, heavy=null, largestBody=0;
  let areaGap=false, opaque=0;
  const areaSheets=[], complete=new Map();
  for(const s of sheets){
    if(!s.index || s.index>m.sheets || seen.has(s.index)){
      missing=true;
      continue;
    }
    seen.add(s.index);
    if(s.coverage!=='full'){
      missing=true;
      // Only closed, validated rows from budgeted scans are lower bounds.
      if(!s.rows || !['budget','sampled'].includes(s.coverage))continue;
    }
    if(!s.refs?.groups || ![s.cells,s.formulas,s.formula_bytes,s.styled_empty,s.content].every(Number.isFinite)){
      missing=true;
      continue;
    }
    if(s.refs.clipped)clipped=true;
    opaque+=s.refs.opaque||0;
    records+=s.cells;
    content+=s.content;
    styled+=s.styled_empty;
    formulas+=s.formulas;
    bytes+=s.formula_bytes;
    if(s.coverage==='full')complete.set(s.index,s);
    if(s.large_areas>=10000)areaSheets.push(s);
    if((s.large_areas==null || s.refs.large_bounds==null) &&
       s.refs.groups.area?.n>=10000 && s.refs.largest?.[0]?.size>=10000)
      areaGap=true;
    const links=s.refs.groups.external?.n||0;
    external+=links;
    other+=s.refs.other||0;
    if(s.formula_bytes>largestBody){
      largestBody=s.formula_bytes;
      heavy=s;
    }
    // Retain a separate, smaller concentration of formula text. Never assign
    // its whole payload to the external references or extrapolate shared cells.
    if(links>=20000 && s.formula_bytes>=2*1024**2 && (!dense || dense.n<links))
      dense={index:s.index,n:links};
    // Need BOTH features on one complete sheet. Pure tall sheets and a far
    // last column on another sheet are not evidence of an interaction.
    const h=s.formatted, span=h?.n?h.end-h.start+1:0;
    const gap=s.last_start-s.content_right;
    if(s.coverage==='full' && s.content_right && span>=20000 && gap>=4096 && span*gap>longest){
      layout=s.index;
      longest=span*gap; // Tie-breaker only, not a number of stored cells.
    }
  }

  const gap=xls?'xls':missing?'partial':clipped?'clipped':areaGap?'area':
    opaque>=10000 && opaque*2>=formulas?'opaque':'';
  const issues=[];
  // Coarse orders of magnitude only. No seconds, probability, or additive
  // score. One family produces at most one main issue. If magnitudes are
  // comparable, prefer corroborated evidence to a raw volume threshold.
  function add(key, metric, high, magnitude, fields={}){
    const band=Math.floor(Math.log10(Math.max(1,magnitude)));
    issues.push({key,metric,band,...fields,high});
  }
  const dirs=p.directories||0;
  if(compact>=10000 || peak>=5000 || dirs>=25000){
    const strong=(compact>=20000 && peak>=2000) || peak>=10000;
    add('links','links',strong,Math.max(compact/20000,peak/10000,dirs/100000),
        {compact,peak,parts,dirs});
  }
  const names=m.defined_names||0, local=m.unused_names_local||0;
  const repeat=Math.max(0,(m.dead_names_candidates||0)-(m.dead_names_candidate_keys??m.dead_names_candidates??0));
  if(names>=75000 || (local>=30000 && repeat>=20000)){
    add('names','meta',names>=100000 && (local>=50000 || repeat>=50000),names/100000,
        {names,local,repeat});
  }
  if(styled>=2000000 || layout){
    const large=styled>=10000000;
    add(styled>=2000000?'styles':'layout','styled_empty',large,styled/10000000,
        {n:styled,layout,index:styled<2000000?layout:null});
  }

  const mib=bytes/1024**2;
  const volumeRisk=formulas>=1000000 || mib>=64 || (formulas>=500000 && mib>=32);
  // A calculation version with no request to recalculate weakens one
  // inference: the fixed reduction will run during opening. The chain is
  // optional, and a version mismatch can still trigger a later full pass.
  // Keep independent evidence of volume, changing ranges and later edits.
  const startup=p.saved_calculation&&!p.force_full?
    areaSheets.filter(s=>s.volatile||s.refs.large_bounds>=1024):areaSheets;
  const area=areaEvidence(startup,complete,p.manual,missing,clipped);
  if(area && (!volumeRisk || area.n*2>=formulas)){
    add('large_areas','large_areas',volumeRisk || area.high,area.n/50000,area);
  }else if(formulas>=250000 || mib>=8){
    const high=volumeRisk;
    // Subtypes explain a large formula load. A small sheet with 100% references
    // cannot trigger a warning. Use all formula records, including followers,
    // as the denominator, not just the subset with accessible text.
    const main=Math.max(external,other);
    const kind=main>=100000 && main*2>=formulas ? (external>=other?'external':'other') : 'formulas';
    const byText=kind==='formulas' && formulas<250000;
    add(kind,byText?'formula':kind,high,Math.max(formulas/1000000,mib/64),
        {n:kind==='formulas'?formulas:main,bytes,byText,index:byText?heavy?.index:null});
    if(kind!=='external' && dense && main<100000 && heavy?.index!==dense.index)
      add('external','external',false,1,{n:external,index:dense.index});
  }
  // A value-heavy workbook can be slow with zero functions. Formula records
  // are already in the content count. Avoid reporting the same cells twice.
  if(content>=2000000 && (content-formulas>=content/2 || !issues.length))
    add('content','content',content>=10000000,content/10000000,{n:content});
  if(records>=5000000 && records-content-styled>=records/2)
    add('cells','cells',records>=20000000,records/20000000,{n:records});

  issues.sort((a,b)=>+b.high-+a.high || b.band-a.band);
  const top=issues[0];
  const state=recoveries.length?'blocked':top?(top.high?'high':'watch'):gap?'unknown':'clear';
  return {state,gap,issues,recoveries};
}

// A separate question: how much work could be repeated after opening?
// The summaries are bounded. There is no walk of the workbook or expansion
// of shared formulas. Neither benchmark values nor presentation state enter.
function diagnoseCalculation({metrics:m={},profile:p={},xls=false,findings=[]},opening){
  const open=opening||diagnose({metrics:m,profile:p,xls,findings});
  const manual=!!p.manual;
  if(open.state==='blocked'||xls)
    return {state:'unknown',gap:open.state==='blocked'?'blocked':'xls',issues:[],manual};
  // Formula arguments and a referenced sheet's observed row or cell
  // counts are valid lower bounds even with gaps. Density, in contrast,
  // is meaningful only for fully covered destinations.
  const complete=new Map(), observed=new Map(), usable=[];
  let gap=open.gap, bodies=0, formulas=0;
  for(const s of p.sheets||[]){
    if(!s.index || s.index>m.sheets || observed.has(s.index) || !s.refs?.groups ||
       !(s.coverage==='full'||(s.rows && ['budget','sampled'].includes(s.coverage))))continue;
    observed.set(s.index,s);
    if(s.coverage==='full')complete.set(s.index,s);
    if(!s.formulas)continue;
    if(![s.bodies,s.aggregates,s.calls,s.col_calls,s.external_calls,s.whole,s.cross,s.lookup,s.volatile]
       .every(n=>Number.isFinite(n)&&n>=0)){gap=gap||'partial';continue}
    bodies+=s.bodies;
    formulas+=s.formulas;
    usable.push(s);
  }
  if(!gap && formulas>=10000 && bodies*20<formulas)gap='shared';
  const issues=[];
  const add=(key,metric,high,priority,s,data)=>issues.push({key,metric,high,priority,index:s.index,...data});
  const count=f=>usable.reduce((a,s)=>a+f(s),0);
  const most=f=>usable.reduce((a,s)=>!a||f(s)>f(a)||f(s)===f(a)&&s.index<a.index?s:a,null);
  const area=areaEvidence(usable.filter(s=>s.large_areas>=10000),complete,false,
                          complete.size!==m.sheets,open.gap==='clipped',true);
  const inputs=(s,kind)=>{
    let hit;
    for(const a of s.refs.inputs||[]){
      const dst=observed.get(a.id);
      const n=kind==='conditional'?a.conditional:
        Math.max(0,a.n+(area.aggregate||area.n)-s.bodies);
      if(!dst||!n||!a.at||(!a.col&&!a.row)||n>s.bodies)continue;
      if(kind==='conditional'&&(!a.col||a.row))continue;
      // Extent is corroboration only. Never estimate scanned cells as
      // formulas × rows, and never infer a trigger on an external book.
      const deep=!!(a.col && a.col<=dst.content_right && dst.content_end>=10000 && dst.content>=10000);
      const candidate={id:a.id,col:a.col,row:a.row,n,at:a.at,deep};
      const strong=deep&&n>=1000, prior=hit?.deep&&hit.n>=1000;
      if(!hit || +strong>+prior || strong===prior && (n>hit.n ||
        n===hit.n && (dst.content_end>observed.get(hit.id).content_end ||
          dst.content_end===observed.get(hit.id).content_end && a.id<hit.id)))
        hit=candidate;
    }
    if(hit && kind==='conditional'){
      hit.cols=s.refs.inputs.filter(a=>a.id===hit.id && !a.row && a.conditional===hit.n)
        .map(a=>a.col).sort((a,b)=>a-b).slice(0,3);
    }
    return hit;
  };
  // Prefer a source that appears explicitly in a large number of formulas
  // on the very same result sheet. Calls can outnumber formula cells.
  const local=s=>Math.max(0,s.col_calls-s.external_calls);
  const nLocal=count(local);
  let sums;
  for(const s of usable){
    const here=local(s);
    if(!here)continue;
    const input=inputs(s,'conditional');
    const wide=!!input?.deep && input.n>=1000 && here>=2000;
    // A larger set of calls on a small sheet must not hide a second,
    // independently corroborated cluster on another sheet.
    if(!sums || +wide>+sums.wide || wide===sums.wide &&
       (here>sums.here||here===sums.here&&s.index<sums.s.index))
      sums={s,here,wide,input};
  }
  if(sums && (nLocal>=10000||sums.wide)){
    const {s,here,wide,input}=sums;
    add('conditional','aggregates',wide&&here>=10000,wide?6:3,s,
        {n:nLocal,here,input,exact:s.col_calls===s.calls&&!s.external_calls});
  }
  const whole=count(s=>s.whole), lookup=most(s=>s.whole);
  // Require concentration at the lower end. A handful of whole-column
  // references among many bounded lookups are weak evidence.
  if(lookup && (whole>=5000 || (whole>=2000 && lookup.whole>=1000 && lookup.whole*2>=lookup.cross))){
    add('lookups','cross',whole>=10000,4,lookup,
        {n:whole,here:lookup.whole,exact:lookup.whole===lookup.cross});
  }
  if(area){
    const s=observed.get(area.index);
    // At least this many formulas share the input AND mention a large
    // range (or a confirmed reduction). Unrelated clusters cannot combine.
    add('large_areas','large_areas',area.high,5,s,{...area,input:inputs(s,'area')});
  }
  // Local exact lookups can be costly when a key is absent. The inspector
  // does not read values to simulate hits. Count at most one resolved,
  // whole-column search argument per formula, never the return column.
  // Keep this conditional even if many search keys point at the same range.
  let localKeys;
  for(const s of usable){
    if(s.lookup<1000)continue;
    const keys=(s.refs.inputs||[]).filter(a=>a.col&&!a.row&&a.searches>0&&a.searches<=a.n&&
        a.search_at?.[0]&&a.search_at?.[1]&&observed.has(a.id))
      .sort((a,b)=>b.searches-a.searches||a.id-b.id||a.col-b.col);
    const n=keys.reduce((total,a)=>total+a.searches,0);
    if(n<1000||n>s.lookup||n>s.bodies||n>(s.refs.groups.columns?.n||0))continue;
    if(!localKeys||n>localKeys.n||n===localKeys.n&&s.index<localKeys.s.index)
      localKeys={s,n,keys};
  }
  if(localKeys){
    const {s,n,keys}=localKeys;
    const refs=keys.slice(0,2).map(a=>({id:a.id,col:a.col,row:0,n:a.searches,at:a.search_at}));
    add('search','columns',false,5,s,{n,input:refs[0],refs});
  }
  const changing=s=>s.refs.groups.dynamic?.n||0;
  const volatile=count(s=>s.volatile), dynamic=count(changing);
  if(volatile>=10000||dynamic>=1000){
    const d=dynamic>=1000;
    const s=d?most(changing):most(s=>s.volatile);
    add(d?'dynamic':'volatile',d?'dynamic':'volatile',false,2,s,{n:d?dynamic:volatile});
  }
  // A common input can fan out even for arithmetic or unknown functions.
  // Skip a pure shape/index operation, and do not elevate fan-out alone
  // to high risk. A wide range does not prove a scan.
  // Distinct result sheets have disjoint formula cells. Combine lower
  // bounds only for exactly the same resolved source, never neighboring
  // inputs or two references mentioned by the same formula.
  const fan=new Map();
  for(const s of usable){
    if(cheapAccess(s.refs))continue;
    for(const a of s.refs.inputs||[]){
      if(!observed.has(a.id)||!a.n||a.n>s.bodies||!a.at||(!a.col&&!a.row))continue;
      const key=[a.id,a.col,a.row].join('/');
      const prev=fan.get(key);
      const leader=!prev || a.n>prev.input.n || a.n===prev.input.n && s.index<prev.s.index;
      fan.set(key,{s:leader?s:prev.s,input:leader?a:prev.input,n:(prev?.n||0)+a.n,sheets:(prev?.sheets||0)+1});
    }
  }
  let shared;
  for(const f of fan.values()){
    if(f.n<50000||issues.some(q=>q.index===f.s.index&&q.input))continue;
    if(!shared||f.n>shared.n||f.n===shared.n&&f.s.index<shared.s.index)shared=f;
  }
  if(shared)add('input','formula',false,2,shared.s,{n:shared.n,input:shared.input,sheets:shared.sheets});
  // Weaker signals: repeated whole-line search/aggregation without a
  // recognized direct external argument. Lower bound by intersection.
  const broad=s=>Math.max(s.refs.groups.columns?.n||0,s.refs.groups.rows?.n||0);
  const joint=s=>Math.max(0,Math.max(s.lookup-s.cross,s.aggregates)+broad(s)-s.bodies,
                           reductionLowerBound(s.refs,broad(s)));
  const heavy=most(joint);
  if(heavy && joint(heavy)>=10000 && !issues.some(q=>q.index===heavy.index)){
    add('broad',heavy.refs.groups.columns?.n>=joint(heavy)?'columns':'rows',false,1,heavy,
        {n:joint(heavy)});
  }
  // The list of recurring inputs is intentionally bounded. Only suppress
  // reassurance if an omitted entry could change a decision. On complete
  // sheets, one source cannot have more uses than the largest known entry.
  if(!gap && !issues.length && usable.some(s=>s.refs.inputs_limited)){
    let possible=0, lost=false;
    for(const s of usable){
      if(s.refs.inputs_limited && (local(s)>=2000 ||
           s.lookup>=1000 && s.refs.groups.columns?.n>=1000)){
        gap='inputs';
        break;
      }
      if(cheapAccess(s.refs))continue;
      if(s.refs.inputs_limited){
        possible+=s.bodies;
        lost=true;
      }else{
        let peak=0;
        for(const a of s.refs.inputs||[])peak=Math.max(peak,a.n);
        possible+=peak;
      }
    }
    if(lost && possible>=50000)gap='inputs';
  }
  issues.sort((a,b)=>+b.high-+a.high||b.priority-a.priority||b.n-a.n||a.index-b.index);
  const state=issues.length?(issues[0].high?'high':'watch'):gap?'unknown':'clear';
  const q=issues[0];
  // Mention editing only if an observed input is backed by work on
  // the same sheet, or the workbook requests a full pass on every
  // calculation. Forced calculation without work is not a warning.
  const forceFull=!!p.force_full;
  const linked=q?.input&&q.input.n>=1000&&q.input.deep&&
    (q.key==='conditional'||q.key==='large_areas'&&q.aggregate>=10000);
  // A slow full pass alone doesn't imply one slow edit. Emphasize the edit
  // only when the same input reaches at least half of that formula family
  // on the result sheet, or independently reaches the large fan-out threshold.
  // With incomplete observations only the absolute lower bound is usable.
  const sheet=linked&&observed.get(q.index);
  const family=sheet&&(q.key==='conditional'?sheet.aggregates:sheet.large_areas);
  const concentrated=linked&&(q.input.n>=50000 ||
    sheet.coverage==='full'&&!sheet.refs.clipped&&family>0&&q.input.n*2>=family);
  const editRisk=!!(!manual&&q&&(concentrated||forceFull));
  return {state,issues,gap,manual,forceFull,editRisk};
}

// Combine already ranked findings. This layer deliberately has no access
// to workbook identity, individual cells, timings, or the current UI tab.
const projectGroups={
  links:['links'], names:['names'], format:['styles','layout'],
  load:['external','other','formulas'], lookup:['search','lookups'],
  ranges:['conditional','large_areas','broad'], repeat:['input','volatile','dynamic'],
  data:['content','cells']
};
const projectFor=new Map(Object.entries(projectGroups).flatMap(([id,keys])=>keys.map(k=>[k,id])));
const severity={blocked:4,high:3,watch:2,unknown:1,clear:0};
function diagnosticPlan(open,calc){
  const gap=open.gap||calc.gap;
  if(open.state==='blocked'){
    // An inability to open is not a slow opening. Don't imply that any
    // speed checks passed if we cannot even assess the workbook.
    const item={id:'structure',state:'blocked',signals:[]};
    return {state:item.state,gap:'blocked',items:[item],phase:'open'};
  }
  // Combine the loading and calculation evidence for cross-book formulas.
  // Counts can overlap. Never add them. If an independent load was found
  // (e.g. a large local formula sheet), keep that evidence separate.
  const cross=open.issues.some(q=>q.key==='external')&&calc.issues.some(q=>q.key==='lookups');
  const load=cross&&!open.issues.some(q=>['formulas','other'].includes(q.key));
  const items=Object.keys(projectGroups).map(id=>{
    const limited=open.gap||(['lookup','ranges','repeat'].includes(id)&&calc.gap);
    return {id,signals:[],state:limited?'unknown':'clear'};
  });
  const byId=new Map(items.map(item=>[item.id,item]));
  // A directly implicated edit outranks an equally severe potential delay.
  // Prefer a specific operation to workbook volume. Within a phase keep
  // the detector's evidence order. Opening wins an otherwise equal tie.
  const compare=(a,b)=>Number(b.q.high)-Number(a.q.high)||
    b.specificity-a.specificity||Number(a.phase==='calc')-Number(b.phase==='calc')||a.rank-b.rank;
  for(const [phase,verdict] of [['open',open],['calc',calc]]){
    verdict.issues.forEach((q,rank)=>{
      const id=cross&&(q.key==='external'||q.key==='lookups')?(load?'load':'lookup'):projectFor.get(q.key);
      const item=byId.get(id);
      const edit=phase==='calc'&&rank===0&&calc.editRisk;
      const volume=['formulas','content','cells'].includes(q.key);
      item.signals.push({phase,rank,q,specificity:edit?2:volume?0:1});
    });
  }
  for(const item of items){
    if(!item.signals.length)continue;
    item.signals.sort(compare);
    item.state=item.signals[0].q.high?'high':'watch';
  }
  items.sort((a,b)=>severity[b.state]-severity[a.state]||
    (a.signals.length?compare(a.signals[0],b.signals[0]):0));
  const first=items[0],state=first.state;
  const phase=first.signals[0]?.phase||(severity[calc.state]>severity[open.state]?'calc':'open');
  return {state,gap,items,phase,localOnly:load};
}

export { diagnose, diagnoseCalculation, diagnosticPlan }
