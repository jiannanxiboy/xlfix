// No workbook I/O, Excel, dates or benchmark values are required to run these tests.
const test = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {runInThisContext} = require('node:vm');

// The offline gallery uses classic scripts, the production client imports ESM.
const shared = path => readFileSync(join(__dirname,'../../../clients/web/src',path),'utf8')
  .replaceAll('\r\n','\n').replace(/^(?:import|export) \{[^\n]*$/gm,'').trim();
const source = shared('verdict.js');
const html = readFileSync(join(__dirname,'../../../docs/research/performance-report.html'),'utf8').replaceAll('\r\n','\n');
const decide = runInThisContext('(()=>{'+source+'\nreturn diagnose})()');
const {books,copies,sheets} = JSON.parse(html.split('id="samples">')[1].split('</script>')[0]);
const examples = [...books,...copies];
for (const b of examples) b.profile.sheets=b.profile.sheets.map(i=>sheets[i]);
const signature = b => {
  const r=decide(b);
  return [r.state,r.issues[0]?.key].filter(Boolean).join('/');
};
function fixture(...rows) {
  const sheets=rows.map((row,i)=>({
    index:i+1,coverage:'full',cells:0,content:0,formulas:0,bodies:0,styled_empty:0,
    formula_bytes:0,refs:{groups:{},clipped:false}, ...row
  }));
  return {metrics:{sheets:sheets.length},profile:{sheets},findings:[]};
}
function formulas(n,external=0,other=0) {
  return {cells:n,content:n,formulas:n,bodies:n,formula_bytes:40*n,
    refs:{groups:{formula:{n}, external:{n:external}},other}};
}

test('embedded classifier and examples',()=>{
  assert.equal(html.split('<script id="verdicts">')[1].split('</script>')[0].trim(),source);
  assert.equal(books.length,15);
  assert.equal(copies.length,15);
  const expected = [
    'blocked','blocked','blocked','blocked','blocked','blocked','high/names','high/links',
    'blocked','clear','high/links','blocked','high/external','high/links','high/styles',
    'clear','clear','clear','clear','unknown','clear','high/names','clear','clear','clear',
    'watch/names','unknown','high/external','clear','watch/layout'
  ];
  assert.deepEqual(examples.map(signature), expected);
  for(const b of examples){
    const {metrics,profile,xls,findings} = structuredClone(b);
    const r=decide(b);
    assert.deepEqual(r,decide({metrics,profile,xls,findings})); // no ID or times
    profile.sheets.reverse();
    for(const s of profile.sheets){
      s.title='Unrelated name';
      s.refs.functions=[];
      for(const g of Object.values(s.refs.groups))g.common=[];
    }
    profile.frequent={};
    assert.deepEqual(r,decide({metrics,profile,xls,findings}));
  }
});

test('small percentages, error caches and weak hints alone are quiet',()=>{
  const book=fixture({...formulas(12,12),errors:12,na:12});
  book.profile.links=400;
  book.profile.directories=800;
  book.metrics={sheets:1,named_styles:9000,defined_names:51000,ref_errors:49000};
  assert.equal(signature(book),'clear');
  // A repair for a non-recovery goal is not a claim about whether the file opens.
  book.findings=[{rule:'normal',count:1,recovery:false}];
  assert.equal(signature(book),'clear');
});

test('same load with unfamiliar or no functions, shared followers and numeric-only files',()=>{
  const b=fixture(formulas(1200000,1100000));
  b.profile.frequent={external:['NEW.RETRIEVE',1100000]};
  assert.equal(signature(b),'high/external');
  b.profile.frequent={};
  assert.equal(signature(b),'high/external');
  assert.equal(signature(fixture(formulas(1200000,0,1100000))),'high/other');
  assert.equal(signature(fixture(formulas(1200000))),'high/formulas');
  const followers={...formulas(1200000,1),bodies:1,shared_children:1199999,formula_bytes:18};
  assert.equal(signature(fixture(followers)),'high/formulas');
  const heavy=fixture(formulas(100),{...formulas(9000),formula_bytes:12*1024**2});
  assert.equal(decide(heavy).issues[0].index,2);
  assert.equal(signature(heavy),'watch/formulas');
  assert.equal(signature(fixture({cells:12000000,content:12000000})),'high/content');
  assert.equal(signature(fixture({cells:25000000,content:100})),'high/cells');
  assert.equal(signature(fixture({cells:12000000,styled_empty:12000000})),'high/styles');
});

test('a long blank run and a distant column must be on the same sheet',()=>{
  const run={cells:190000,styled_empty:189999,content:1,content_right:8,
             formatted:{n:90000,start:2,end:90001}};
  const far={content_right:8,last_start:15100};
  assert.equal(signature(fixture(run,far)),'clear');
  assert.equal(signature(fixture(far,run)),'clear');
  const b=fixture(far,{...run,...far});
  assert.equal(signature(b),'watch/layout');
  assert.equal(decide(b).issues[0].index,2);
});

test('one exceptional reference must not outweigh hundreds of thousands of ordinary ones',()=>{
  const b=fixture({...formulas(500000,0,500000),formula_bytes:10388940});
  const s=b.profile.sheets[0];
  s.refs.groups.area={n:500000};
  s.refs.largest=[{size:50000},1,50000];
  s.large_areas=1;
  s.refs.large_bounds=1;
  assert.equal(signature(b),'watch/other');
  s.large_areas=400010;
  assert.equal(signature(b),'watch/other');
  s.refs.large_bounds=1024;
  assert.equal(signature(b),'high/large_areas');
  b.profile.manual=true;
  assert.equal(signature(b),'high/large_areas');
  b.profile.manual=false;
  s.coverage='sampled';
  s.rows=10000;
  s.large_areas=18000;
  s.volatile=10000;
  assert.equal(signature(b),'high/large_areas');
  assert.equal(decide(b).gap,'partial');
  b.profile.manual=true;
  assert.equal(signature(b),'watch/large_areas');
  b.profile.manual=false;
  delete s.large_areas;
  assert.notEqual(signature(b),'high/large_areas');
});

test('repeated fixed ranges need evidence of data on the right target',()=>{
  function fixed(n,id=2){
    const row={...formulas(n,0,n),formula_bytes:n*21,large_areas:n};
    row.refs.groups.area={n};
    row.refs.large_bounds=10;
    row.refs.functions=[{name:'AVERAGE',n}];
    row.refs.functions_total=1;
    row.refs.without_call=0;
    row.refs.largest=[{size:50000,start:[1,1],end:[1,50000]},1,1];
    row.refs.qualified=n;
    row.refs.targets=[{n,id}];
    return row;
  }
  const empty={content:1,cells:1,content_right:1,content_end:1};
  const full={content:500000,cells:500000,content_right:10,content_end:50000};
  assert.equal(signature(fixture(fixed(50000),full)),'clear');
  assert.equal(signature(fixture(fixed(125000),empty,full)),'clear');
  assert.equal(signature(fixture(fixed(125000),full)),'watch/large_areas');
  const book=fixture(fixed(500000),full);
  const s=book.profile.sheets[0];
  assert.equal(signature(book),'high/large_areas');
  assert.equal(decide(book).issues[0].target,2);
  for(const name of ['SUM','MAX','STDEV.S','COUNTIF','MEDIAN']){
    s.refs.functions[0].name=name;
    assert.equal(signature(book),'high/large_areas');
  }
  for(const name of ['INDEX','ROWS','CUSTOM_MATH_2032']){
    s.refs.functions[0].name=name;
    assert.equal(signature(book),'watch/large_areas');
  }
  s.refs.functions[0].name='AVERAGE';
  s.refs.functions_total=2;
  assert.equal(signature(book),'watch/large_areas');
  s.refs.functions.push({name:'INDEX',n:400000});
  assert.equal(signature(book),'watch/large_areas');
  s.refs.functions.pop();
  s.refs.functions_total=1;
  s.refs.without_call=300000;
  assert.equal(signature(book),'watch/large_areas');
  s.refs.without_call=0;
  book.profile.manual=true;
  assert.equal(signature(book),'watch/other');
  book.profile.manual=false;
  s.refs.groups.multiple={n:320000};
  assert.equal(signature(book),'watch/large_areas');
  assert.equal(decide(book).issues[0].overlap,180000);
  s.refs.opaque=85000;
  assert.equal(signature(book),'watch/other');
  const thin={...full,content_right:1000};
  assert.equal(signature(fixture(fixed(500000),thin)),'watch/other');
  for(const [start,end] of [[[11,1],[11,50000]],[[1,100000],[1,50001]]]){
    const far=fixed(125000);
    far.refs.largest[0]={size:50000,start,end};
    assert.equal(signature(fixture(far,full)),'clear');
  }
  const local={...fixed(125000),...full,content:625000,cells:625000,content_right:20};
  local.refs.qualified=local.refs.other=0;
  local.refs.targets=[];
  assert.equal(signature(fixture(local)),'watch/large_areas');
  assert.equal(decide(fixture(local)).issues[0].target,1);
  const absent=fixture(fixed(125000),{...full,coverage:'budget',rows:100});
  assert.equal(signature(absent),'unknown');
  const moving=fixed(100000,1);
  moving.refs.large_bounds=1024;
  const both=fixture(fixed(500000,3),moving,empty);
  assert.equal(signature(both),'high/large_areas');
  assert.equal(decide(both).issues[0].index,2);
  assert.equal(decide(both).issues[0].n,100000);
});

test('a large directory and many scattered small directories differ',()=>{
  const b=fixture({cells:12,content:9});
  b.profile.directories=35000;
  b.findings=Array.from({length:50},()=>({count:600,rule:'compact-links'}));
  assert.equal(signature(b),'watch/links');
  b.findings=Array.from({length:6},()=>({count:5000,rule:'compact-links'}));
  assert.equal(signature(b),'high/links');
  b.findings.push({rule:'future-recovery',count:1,recovery:true});
  assert.equal(decide(b).state,'blocked');
});

test('name volume, locality, invalid references and repeated keys are distinct signals',()=>{
  const b=fixture({});
  Object.assign(b.metrics,{defined_names:52000,ref_errors:50000,unused_names_local:1000});
  assert.equal(signature(b),'clear');
  b.metrics.defined_names=120000;
  assert.equal(signature(b),'watch/names');
  b.metrics.unused_names_local=75000;
  assert.equal(signature(b),'high/names');
  b.metrics.unused_names_local=35000;
  b.metrics.defined_names=60000;
  b.metrics.dead_names_candidates=40000;
  b.metrics.dead_names_candidate_keys=37000;
  assert.equal(signature(b),'clear');
  b.metrics.dead_names_candidate_keys=10000;
  assert.equal(signature(b),'watch/names');
  // A high volume of actual records takes priority over a secondary hint.
  b.profile.sheets[0].styled_empty=b.profile.sheets[0].cells=18000000;
  assert.deepEqual(decide(b).issues.map(x=>x.key),['styles','names']);
});

test('missing coverage never gives a green verdict, observed counts are not extrapolated',()=>{
  for(const coverage of ['partial','budget','sampled']){
    const c=fixture({...formulas(5),coverage,rows:5,bytes:1e8,examined:10});
    assert.equal(signature(c),'unknown');
  }
  assert.equal(signature(fixture({refs:{groups:{},clipped:true}})),'unknown');
  assert.equal(signature(fixture({...formulas(30000),refs:{groups:{},opaque:20000}})),'unknown');
  assert.equal(signature(fixture({index:0})),'unknown');
  assert.equal(signature(fixture({}, {index:1})),'unknown');
  assert.equal(signature({profile:{sheets:[]},metrics:{sheets:7}}),'unknown');
  assert.equal(signature({xls:true,profile:{sheets:[]},metrics:{sheets:12,formulas:600000}}),'unknown');
  const large={...formulas(1100000,1000000),rows:80000,coverage:'sampled'};
  const partial=decide(fixture(large));
  assert.equal(partial.state,'high');
  assert.equal(partial.gap,'partial');
  assert.equal(partial.issues[0].n,1000000);
});

const calc=runInThisContext('(()=>{'+source+'\nreturn diagnoseCalculation})()');
const combine=runInThisContext('(()=>{'+source+'\nreturn diagnosticPlan})()');
function report(b){
  const open=decide(b);
  return combine(open,calc(b,open));
}
function calcSheet(n=0,extra={}){
  return {...formulas(n),cross:0,lookup:0,whole:0,aggregates:0,calls:0,
    col_calls:0,external_calls:0,volatile:0,large_areas:0,...extra};
}
test('calculation risk is distinct from opening and independent of benchmark data',()=>{
  assert.deepEqual(books.map(b=>calc(b).state),
    ['unknown','unknown','unknown','unknown','unknown','unknown','watch','watch','unknown',
     'clear','high','unknown','high','watch','clear']);
  assert.deepEqual(copies.map(b=>calc(b).state),
    ['clear','clear','clear','clear','unknown','clear','watch','watch','clear',
     'clear','high','unknown','high','watch','clear']);
  for(const b of examples){
    const expected=calc(b);
    const {metrics,profile,xls,findings}=structuredClone(b);
    profile.sheets.reverse();
    for(const s of profile.sheets){
      s.title='Another sheet';
      s.errors=1000000;s.na=1000000;
    }
    profile.frequent={};
    assert.deepEqual(calc({xls,metrics,profile,findings}),expected);
    assert.deepEqual(calc(b,decide(b)),expected);
  }
  const a=calc(books[12]);
  assert.equal(a.manual,true);
  assert.equal(a.editRisk,false);
  assert.equal(a.issues[0].key,'conditional');
  assert.equal(a.issues[0].index,1);
  assert.equal(a.issues[0].input.id,10);
  assert.equal(a.issues[0].input.n,5054);
  assert.deepEqual(a.issues[0].input.cols,[4,11,18]);
  assert.equal(a.issues[1].index,10);
  assert.equal(calc(books[10]).issues[0].index,37);
  assert.equal(calc(copies[7]).issues[0].index,12);
  assert.equal(decide(copies[7]).state,'clear');
  assert.equal(decide(books[14]).state,'high');
});

test('style, data volume, lookup names and error counts alone cannot trigger calculation risk',()=>{
  const b=fixture(calcSheet(700000,{lookup:700000,cross:300000,whole:1500,errors:80000,
    styled_empty:25000000,arrays:90000,large_areas:1,na:60000}));
  b.metrics.defined_names=800000;
  assert.equal(decide(b).state,'high');
  assert.equal(calc(b).state,'clear');
  b.profile.sheets[0].whole=20000;
  assert.equal(calc(b).issues[0].key,'lookups');
  for(const manual of [true,false]){
    b.profile.manual=manual;
    assert.equal(calc(b).state,'high');
    assert.equal(calc(b).manual,manual);
  }
  const ext=fixture(calcSheet(20000,{aggregates:20000,calls:20000,col_calls:20000,external_calls:20000}));
  assert.ok(!calc(ext).issues.some(i=>i.key==='conditional'));
});

test('repeated local input is distinct from a formula that simply mentions a broad area',()=>{
  const a={id:2,row:0,col:8,n:4500,conditional:4500,at:[2,3]};
  const b=fixture(calcSheet(14000,{aggregates:12000,calls:22000,col_calls:22000,refs:{inputs:[a],groups:{columns:{n:14000}}}}),
    calcSheet(0,{cells:500000,content:500000,content_right:20,content_end:50000}));
  assert.equal(decide(b).state,'clear');
  assert.equal(calc(b).state,'high');
  assert.equal(calc(b).issues[0].input.id,2);
  a.id=3;
  assert.equal(calc(b).state,'watch');
  assert.equal(calc(b).issues[0].input,undefined);
  a.id=2;
  b.profile.sheets[1].content_right=4;
  assert.equal(calc(b).state,'watch');
  a.col=1;
  a.conditional=0;
  assert.equal(calc(b).state,'watch');
  assert.equal(calc(b).issues[0].input,undefined);
});

test('verified sampled rows can support known inputs but never prove dense ranges',()=>{
  const target={coverage:'sampled',rows:531,content:10001,content_end:34000,content_right:12};
  const key={id:2,row:0,col:7,n:1080,conditional:1080,searches:1080,at:[6,3],search_at:[6,3]};
  const b=fixture(calcSheet(4000,{lookup:1100,aggregates:3200,calls:4200,col_calls:4200,
    refs:{inputs:[key],groups:{columns:{n:3300}}}}),calcSheet(0,target));
  const c=calc(b);
  assert.equal(c.gap,'partial');
  assert.equal(c.state,'watch');
  assert.deepEqual(c.issues.map(x=>x.key),['conditional','search']);
  assert.equal(c.issues[0].input.n,1080);
  assert.equal(c.issues[1].n,1080);
  b.profile.sheets[1].content=9000;
  assert.deepEqual(calc(b).issues.map(x=>x.key),['search']);
  b.profile.sheets[1].rows=0;
  assert.equal(calc(b).state,'unknown');
  b.profile.sheets[1].rows=531;
  b.profile.sheets[1].coverage='partial'; // Unsupported XML.
  assert.equal(calc(b).state,'unknown');
  const area=calcSheet(200000,{large_areas:200000,refs:{
    groups:{area:{n:200000}},largest:[{size:20000,start:[1,1],end:[1,20000]},4,1],
    large_bounds:1,functions_total:1,functions:[{name:'SUM',n:200000}],targets:[{id:2,n:200000}],
    without_call:0,inputs:[]}});
  const dst=calcSheet(0,{...target,content:20000,content_end:20000,content_right:1});
  assert.equal(calc(fixture(area,dst)).state,'unknown');
  dst.coverage='full';
  assert.equal(calc(fixture(area,dst)).state,'high');
});

test('manual calculation preserves large-range evidence, cheap operations stay quiet',()=>{
  const rect={start:[1,1],end:[1,50000],size:50000};
  const f={name:'MAX',n:125000};
  const r={groups:{area:{n:125000}},largest:[rect,3,7],large_bounds:1,targets:[{id:2,n:125000}],
    inputs:[{id:2,row:1,col:1,n:125000,at:[3,7]}],functions:[f],functions_total:1,without_call:0};
  const b=fixture(calcSheet(125000,{large_areas:125000,refs:r}),
    calcSheet(0,{content:50000,content_end:50000,content_right:1,cells:50000}));
  b.profile.manual=true;
  assert.equal(decide(b).state,'clear');
  assert.equal(calc(b).state,'high');
  b.profile.manual=false;
  assert.equal(decide(b).state,'watch');
  b.profile.saved_calculation=true;
  assert.equal(calc(b).editRisk,true);
  assert.equal(decide(b).state,'clear');
  assert.equal(calc(b).state,'high');
  for(const name of ['AVERAGE','COUNTBLANK','SUMPRODUCT','SUM','MAX','MIN']){
    f.name=name;
    assert.equal(calc(b).issues[0].key,'large_areas');
  }
  for(const name of ['INDEX','ROWS','COLUMNS']){
    f.name=name;
    assert.equal(calc(b).state,'clear');
  }
  f.name='NEW_FUNC';
  assert.equal(calc(b).state,'watch');
  b.profile.sheets[0].large_areas=1;
  assert.equal(calc(b).issues[0].key,'input');
  delete r.inputs;
  assert.equal(calc(b).state,'clear');
});

test('editor warning needs concentrated work on the same input or sufficient proven breadth',()=>{
  const cell={id:2,col:1,row:0,n:7000,conditional:7000,at:[2,1]};
  const source=calcSheet(0,{content:85000,content_end:85000,content_right:1});
  const b=fixture(calcSheet(24000,{col_calls:24000,calls:24000,aggregates:24000,
    refs:{groups:{columns:{n:24000}},inputs:[cell]}}),source);
  const first=b.profile.sheets[0];
  const set=n=>{cell.n=cell.conditional=n};
  assert.equal(calc(b).state,'high');
  assert.equal(calc(b).editRisk,false);
  set(12000);
  assert.equal(calc(b).editRisk,true);
  first.coverage='sampled';
  first.rows=24000;
  assert.equal(calc(b).editRisk,false);
  first.bodies=first.formulas=first.aggregates=first.col_calls=first.calls=140000;
  first.refs.groups.columns.n=140000;
  set(50000);
  assert.equal(calc(b).editRisk,true);
  b.profile.manual=true;
  assert.equal(calc(b).editRisk,false);
  assert.equal(calc(b).state,'high');
});

test('unknown and incomplete material cannot produce unqualified reassurance',()=>{
  const b=fixture(calcSheet(50000));
  for(const flag of ['budget','partial','sampled','absent']){
    b.profile.sheets[0].coverage=flag;
    assert.equal(calc(b).state,'unknown');
  }
  const item=b.profile.sheets[0];
  item.coverage='full';item.bodies=1;
  assert.equal(calc(b).gap,'shared');
  item.bodies=item.formulas;
  item.refs.clipped=true;
  assert.equal(calc(b).gap,'clipped');
  item.refs.clipped=false;
  item.volatile=11000;
  assert.equal(calc(b).issues[0].key,'volatile');
  item.refs.groups.dynamic={n:5000};
  assert.equal(calc(b).issues[0].key,'dynamic');
  b.findings=[{recovery:true,rule:'test'}];
  assert.equal(calc(b).gap,'blocked');
  delete item.lookup;b.findings=[];
  assert.equal(calc(b).state,'unknown');
});

test('an input cap matters only where missing counts could change a clear result',()=>{
  const key=calcSheet(2500,{lookup:1500,refs:{groups:{columns:{n:1250}},inputs_limited:true}});
  assert.equal(calc(fixture(key)).gap,'inputs');
  const agg=calcSheet(4000,{aggregates:2000,calls:4000,col_calls:2500,
    refs:{groups:{columns:{n:2200}},inputs_limited:true}});
  assert.equal(calc(fixture(agg)).state,'unknown');
  const many=calcSheet(42000,{refs:{groups:{},inputs_limited:true}});
  const stable=calcSheet(42000,{refs:{groups:{},inputs:[{id:1,col:3,row:1,n:1000,at:[4,1]}]}});
  assert.equal(calc(fixture(many,stable)).state,'clear');
  stable.refs.inputs[0].n=8000;
  assert.equal(calc(fixture(many,stable)).gap,'inputs');
  const few=calcSheet(3000,{refs:{groups:{},inputs_limited:true}});
  assert.equal(calc(fixture(few)).state,'clear');
  assert.equal(calc(fixture(calcSheet(90000,{refs:{groups:{},inputs_limited:true}}))).state,'unknown');
  assert.equal(calc(fixture(key,calcSheet(20000,{volatile:12000}))).state,'watch');
});

test('same input across sheets is merged, nearby cells and unrelated reductions stay separate',()=>{
  const row=()=>calcSheet(30000,{refs:{groups:{},inputs:[{id:1,col:1,row:2,n:26000,at:[3,1]}]}});
  const b=fixture(calcSheet(0),row(),row());
  const issue=calc(b).issues[0];
  assert.equal(issue.key,'input');
  assert.equal(issue.n,52000);
  assert.equal(issue.sheets,2);
  b.profile.sheets[2].refs.inputs[0].row=3;
  assert.equal(calc(b).state,'clear');
  const arr=calcSheet(120000,{large_areas:100000});
  Object.assign(arr.refs,{large_bounds:20,largest:[{start:[1,1],end:[1,50000],size:50000},2,1],
    functions:[{name:'SUM',n:100000}],without_call:20000,functions_total:1,targets:[{id:2,n:120000}],
    inputs:[{id:2,col:1,row:1,n:20000,at:[2,2]}]});
  const d=calc(fixture(arr,calcSheet(0,{content:50000,content_end:50000,content_right:1})));
  assert.equal(d.issues[0].key,'large_areas');
  assert.equal(d.issues[0].input,undefined);
  assert.equal(d.editRisk,false);
});

test('search-key evidence binds to source, results and searches, independent of hits',()=>{
  const search=(id,col,n)=>({id,col,row:0,n,searches:n,search_at:[4,1],at:[4,1]});
  const row=calcSheet(3000,{lookup:3000,refs:{groups:{columns:{n:3000}},
    inputs:[search(2,1,800),search(3,4,800),{...search(2,2,900),searches:0}]}});
  const b=fixture(row,calcSheet(),calcSheet());
  const r=calc(b);
  assert.equal(r.state,'watch');
  assert.equal(r.editRisk,false);
  assert.equal(r.issues[0].key,'search');
  assert.equal(r.issues[0].n,1600);
  assert.deepEqual(r.issues[0].refs.map(a=>[a.id,a.col]),[[2,1],[3,4]]);
  row.refs.inputs[1].id=99;
  assert.equal(calc(b).state,'clear');
  const real=calc(books[6]).issues[0];
  assert.equal(real.key,'search');
  assert.equal(real.index,23);
  assert.deepEqual(real.refs.map(a=>[a.id,a.col,...a.at]),[[26,3,21,5],[42,1,22,5]]);
});

test('a full pass setting affects edit impact only in the presence of calculation work',()=>{
  const b=fixture(calcSheet());
  b.profile.force_full=true;
  assert.equal(calc(b).state,'clear');
  assert.equal(calc(b).editRisk,false);
  b.profile.sheets=[{...b.profile.sheets[0],...calcSheet(60000,{lookup:60000,cross:60000,whole:60000})}];
  assert.equal(calc(b).state,'high');
  assert.equal(calc(b).editRisk,true);
  b.profile.manual=true;
  assert.equal(calc(b).editRisk,false);
  assert.equal(calc(b).state,'high');
});

test('synthetic summaries require neither identity, observed durations nor a calculation chain',()=>{
  const controls=JSON.parse(readFileSync(join(__dirname,'../../../docs/research/performance-calculation-controls.json'),'utf8'));
  const get=(name,side='cached')=>{
    const {metrics,profile}=controls.find(b=>b.name===name&&b.side===side);
    return {metrics,profile};
  };
  for(const name of ['single-input','fixed-mid-data','sum']){
    const b=get(name);
    assert.equal(decide(b).state,'clear');
    assert.equal(calc(b).state,'high');
    assert.equal(calc(b).editRisk,name==='single-input');
  }
  assert.equal(calc(get('fixed-large-data')).editRisk,true);
  assert.equal(calc(get('fixed-small-data')).editRisk,false);
  assert.equal(calc(get('single-input')).issues[0].input.n,125000);
  assert.equal(calc(get('fixed-mid-data')).issues[0].input.n,12500);
  for(const name of ['index','rows']){
    assert.equal(calc(get(name)).state,'clear');
  }
  assert.equal(calc(get('fixed-small-data')).state,'watch');
  const base=get('fixed-mid-data');
  const nochain=get('fixed-mid-data','nochain');
  const load=get('fixed-mid-data','forced');
  assert.deepEqual(decide(base),decide(nochain));
  assert.equal(decide(load).state,'watch');
  assert.deepEqual(calc(base),calc(nochain));
  assert.deepEqual(calc(base),calc(load));
  const hits=get('search-hits','search');
  const misses=get('search-misses','search');
  assert.deepEqual(calc(hits),calc(misses));
  assert.equal(calc(hits).state,'watch');
  assert.equal(calc(hits).issues[0].key,'search');
  assert.equal(calc(get('search-bounded','search')).state,'clear');
});

function scaled(b, factor) {
  const u=structuredClone(b);
  const change=(o,k)=>{if(o[k])o[k]=Math.round(o[k]*factor)};
  for (const k of Object.keys(u.metrics))if(k!=='sheets')change(u.metrics,k);
  for (const f of u.findings)if(!f.recovery)change(f,'count');
  change(u.profile,'directories');
  for (const s of u.profile.sheets){
    for (const k of ['cells','content','formulas','formula_bytes','styled_empty','volatile','large_areas'])change(s,k);
    for(const k of ['bodies','shared_children','lookup','cross','whole','aggregates','calls','col_calls','external_calls'])
      change(s,k);
    for(const a of s.refs.inputs||[]){change(a,'n');change(a,'conditional');change(a,'searches')}
    for(const a of s.refs.functions||[])change(a,'n');
    for(const a of s.refs.targets||[])change(a,'n');
    change(s.refs,'without_call');
    change(s.refs,'other');
    for (const g of Object.values(s.refs.groups))change(g,'n');
  }
  return u;
}

test('sensitivity of the verdict and leading issue, fixed layout and sheet count',()=>{
  for (const factor of [0.75,0.8,1.25,1.5]){
    const changed=examples.filter(b=>signature(b)!==signature(scaled(b,factor)));
    const keys=changed.map(b=>String(b.id)+(b.copy?'+':''));
    const tag=b=>[calc(b).state,calc(b).issues[0]?.key].join('/');
    const calcChanges=examples.filter(b=>tag(b)!==tag(scaled(b,factor))).map(b=>String(b.id)+(b.copy?'+':''));
    console.log('factor',factor, 'opening changes',keys,'calculation changes',calcChanges);
    if(factor===0.8 || factor===1.25){
      assert.deepEqual(keys,[]);
      assert.deepEqual(calcChanges,[]);
    }
  }
});

test('diagnostic projects retain every finding exactly once and separate recovery from speed',()=>{
  const signature=b=>{
    const {state,items}=report(b);
    return state+'/'+items.filter(i=>i.state===state&&i.signals.length).map(i=>i.id).join(',');
  };
  const blocked='blocked/';
  assert.deepEqual(books.map(signature),[
    blocked,blocked,blocked,blocked,blocked,blocked,'high/names','high/links,format',
    blocked,'clear/','high/links,lookup',blocked,'high/load,ranges','high/links,format','high/format'
  ]);
  assert.deepEqual(copies.map(signature),[
    'clear/','clear/','clear/','clear/','unknown/','clear/','high/names','watch/lookup',
    'clear/','clear/','high/lookup','unknown/','high/load,ranges','watch/lookup','watch/format'
  ]);
  for(const b of examples){
    const open=decide(b),c=calc(b,open),before=structuredClone([open,c]);
    const p=combine(open,c);
    assert.deepEqual([open,c],before);
    assert.equal(p.items[0].state,p.state);
    assert.equal(p.items.length,p.state==='blocked'?1:8);
    assert.equal(new Set(p.items.map(i=>i.id)).size,p.items.length);
    const {metrics,profile,xls,findings}=structuredClone(b);
    profile.sheets.reverse();
    profile.frequent={};
    for(const s of profile.sheets)s.title='Unrelated title';
    assert.deepEqual(report({metrics,profile,xls,findings,id:'fake',name:'sample-10',ms:1}),p);
    if(p.state==='blocked')continue;
    const signals=p.items.flatMap(i=>i.signals);
    assert.equal(signals.length,open.issues.length+c.issues.length);
    assert.equal(new Set(signals.map(s=>s.q)).size,signals.length);
    for(const {phase,rank,q} of signals)assert.equal((phase==='calc'?c:open).issues[rank],q);
    assert.ok(p.items.every(i=>i.state!=='high'||i.signals[0].q.high));
  }
});

test('overlapping workbook references are one project, independent loads stay visible',()=>{
  const [a,b,c]=report(books[12]).items;
  assert.deepEqual(a.signals.map(s=>s.q.key),['external','lookups']);
  assert.equal(b.signals[0].q.key,'conditional');
  assert.equal(c.state,'watch');
  const [top,names,volume]=report(copies[10]).items;
  assert.deepEqual(top.signals.map(s=>s.q.key),['lookups','external']);
  assert.equal(top.signals[0].q.index,37);
  assert.equal(names.id,'names');
  assert.equal(volume.id,'load');
  assert.equal(volume.signals[0].q.key,'formulas');
});

test('specific computation outranks equally severe raw volume, independent of functions or tests',()=>{
  const b=fixture(calcSheet(1200000,{cross:35000,lookup:35000,whole:35000}));
  const p=report(b);
  assert.equal(p.phase,'calc');
  assert.deepEqual(p.items.slice(0,2).map(i=>i.id),['lookup','load']);
  b.profile.sheets[0].whole=6500;
  assert.equal(report(b).phase,'open');
  b.profile.sheets[0].refs.groups.external={n:1000000};
  assert.equal(report(b).items[0].signals.length,2);
  b.profile.sheets[0].whole=35000;
  b.profile.force_full=true;
  assert.equal(report(b).phase,'calc');
  b.profile.manual=true;
  assert.equal(report(b).phase,'open');
  assert.equal(report(b).items.filter(i=>i.state==='high').length,1);
});

test('gaps survive aggregation and observed risks do not clear unexamined categories',()=>{
  const b=fixture(calcSheet(50000,{bodies:1}));
  assert.equal(report(b).state,'unknown');
  assert.equal(report(b).gap,'shared');
  assert.equal(report(b).items.find(i=>i.id==='lookup').state,'unknown');
  b.profile.sheets[0].coverage='budget';
  assert.ok(report(b).items.every(i=>i.state==='unknown'));
  b.profile.sheets[0].rows=90000;
  b.profile.sheets[0].styled_empty=12500000;
  const p=report(b);
  assert.equal(p.state,'high');
  assert.equal(p.gap,'partial');
  assert.ok(p.items.slice(1).every(i=>i.state==='unknown'&&!i.expanded));
  b.findings.push({rule:'new-recovery-rule',recovery:true});
  assert.equal(report(b).state,'blocked');
  assert.equal(report(b).items.length,1);
});

// The Web adapter consumes the active plan. The gallery consumes only anonymous
// hit summaries. These tests pin the join without shipping sample-specific code.
const viewSource=shared('performance.js');
const {projectCards,relatedActions,inspectPerformance,reportSignals}=runInThisContext(
  '(()=>{'+source+'\n'+viewSource+'\nreturn {projectCards,relatedActions,inspectPerformance,reportSignals}})()');
function cardsFor(b){
  const o=decide(b),c=calc(b,o);
  return projectCards(b,combine(o,c),o,c);
}
function groupByRule(actions){
  return [...new Set(actions.map(a=>a.rule))].map(rule=>({rule,actions:actions.filter(a=>a.rule===rule)}));
}
function attached(b){
  return [...relatedActions(b,cardsFor(b),groupByRule(b.findings)).values()].flat().map(g=>g.rule).sort();
}

test('both renderers consume the same display model and preserve the original project order',()=>{
  assert.equal(html.split('<script id="diagnostic-model">')[1].split('</script>')[0].trim(),viewSource);
  for(const b of examples){
    const before=structuredClone(b);
    const cards=cardsFor(b);
    assert.deepEqual(cards.map(c=>[c.id,c.state]),report(b).items.map(c=>[c.id,c.state]));
    assert.ok(!JSON.stringify(cards).includes('undefined'));
    assert.deepEqual(b,before);
    const remap={...b,id:undefined,copy:undefined,name:'different.xls',ms:NaN};
    assert.deepEqual(cardsFor(remap),cards);
    assert.deepEqual(attached(remap),attached(b));
  }
  assert.equal(inspectPerformance(undefined),undefined);
  assert.equal(inspectPerformance({metrics:{},findings:[]}),undefined);
});

test('read-only previews exclude healthy projects, unrelated fixes and formula-only issues',()=>{
  const names=['dead-names','unused-names'],formats=['blank-styles','compact-links'];
  const recovery=['formula','link-title','name-ref'];
  assert.deepEqual(books.map(attached),[
    recovery,['formula','name-ref'],['copies','formula','name-ref'],recovery,
    ['rebuild-biff'],['control'],names,formats,['query-range'],[],
    ['compact-links',...names],['sst-runs'],[],formats,['blank-styles']
  ]);
  assert.deepEqual(copies.map(attached),copies.map(b=>[7,11].includes(b.id)?names:[]));
  assert.ok(books[9].findings.length>0);
  assert.ok(books[14].findings.some(a=>a.rule==='compact-links'));
});

test('live action routing requires matching objects and returns the exact current groups',()=>{
  const a={rule:'blank-styles',scope:'optimize',goals:['size'],count:21,object:'xl/worksheets/other.xml'};
  const b=fixture({styled_empty:12_000_000,path:'xl/worksheets/focus.xml'},
                  {styled_empty:1_000,path:a.object});
  b.profile.sheets[0].title='<i>temporary</i>';
  b.findings=[a];
  const view=inspectPerformance(b,b.profile);
  assert.equal(view.state,'high');
  assert.equal(view.cards[0].location,b.profile.sheets[0].title);
  assert.equal(view.cards,view.cards);
  const match=items=>relatedActions(view.input,view.cards,items).get('format');
  assert.deepEqual(match([]),[]);
  assert.deepEqual(match(groupByRule([a])),[]);
  const target={...a,object:b.profile.sheets[0].path};
  for(const overrides of [{count:0},{scope:'repair'},{rule:'normal-view'},{object:'another-file'}]){
    assert.deepEqual(match(groupByRule([{...target,...overrides}])),[]);
  }
  const group={rule:a.rule,actions:[a,target]},before=structuredClone(group);
  assert.equal(match([group])[0],group);
  assert.deepEqual(group,before);
  assert.equal(view.cards[0].state,'high');
  // Layout-only evidence can't be treated as an opportunity to remove styles.
  const layout=structuredClone(copies[14]);
  const style={rule:'blank-styles',index:5,count:1000};
  layout.findings.push(style);
  assert.equal(cardsFor(layout)[0].key,'layout');
  assert.deepEqual(attached(layout),[]);
});

test('match external-link parts by exact object even when part names are not numeric',()=>{
  const b=fixture({});
  b.profile.directories=55000;
  const f={rule:'compact-links',count:42000,object:'xl/externalLinks/custom.xml',scope:'optimize',goals:['startup']};
  b.findings=[f];
  const v=inspectPerformance(b,b.profile);
  assert.equal(v.cards[0].id,'links');
  const match=g=>relatedActions(v.input,v.cards,groupByRule([g])).get('links');
  assert.equal(match(f).length,1);
  assert.deepEqual(match({...f,object:'xl/externalLinks/custom2.xml'}),[]);
  assert.equal(reportSignals(b,b.profile)[0].object,undefined);
  assert.equal(reportSignals(b,b.profile)[0].part,0);
});

test('recovery joins require the recovery goal and exact object, including unknown future rules',()=>{
  const b=fixture({});
  const f={rule:'future-fix',scope:'repair',count:1,object:'xl/feature1.xml',goals:['recovery']};
  b.findings=[f];
  const v=inspectPerformance(b,b.profile);
  assert.equal(v.state,'blocked');
  const match=g=>relatedActions(v.input,v.cards,groupByRule([g])).get('structure');
  assert.equal(match(f)[0].actions[0],f);
  for(const patch of [{scope:'optimize'},{goals:['style']},{object:'xl/feature2.xml'},{rule:'different'}]){
    assert.deepEqual(match({...f,...patch}),[]);
  }
});

test('optional plan changes leave diagnosis intact and do not invent unavailable actions',()=>{
  const b=fixture({});
  b.metrics.defined_names=102000;
  const a={rule:'unused-names',scope:'optimize',goals:['size'],count:4200,object:'xl/workbook.xml'};
  b.optional=[a];
  const v=inspectPerformance(b,b.profile);
  const before=structuredClone(v.cards);
  const match=groups=>relatedActions(v.input,v.cards,groups).get('names');
  assert.equal(match(groupByRule([a]))[0].actions[0],a);
  assert.deepEqual(match([{rule:'dead-names',actions:[]}]),[]);
  assert.deepEqual(match([]),[]);
  assert.deepEqual(v.cards,before);
  assert.deepEqual(inspectPerformance({...b,optional:[]},b.profile).cards,before);
  const formula=fixture(formulas(1250000,1200000));
  formula.profile.frequent={external:['FUTURE.CUSTOM',1150000]};
  const fv=inspectPerformance(formula,formula.profile);
  assert.match(fv.cards[0].text,/FUTURE\.CUSTOM/);
  assert.deepEqual([...relatedActions(fv.input,fv.cards,groupByRule([a])).values()].flat(),[]);
});
