// HOST_ONLY bounded generation discovery reference.
function explore(mutant="none"){
 const initial={owner:-1,stage:0,used:0,bound:0,ready:0,current:-1,reader:-1};
 const q=[initial],seen=new Set([JSON.stringify(initial)]);let transitions=0;
 const bit=i=>1<<i;
 function step(s,n,kind){
  transitions++;
  if(n.owner===-1&&n.stage!==0||n.owner>=0&&n.stage===0)throw Error("inconsistent lease owner");
  if((s.bound&n.bound)!==s.bound)throw Error("previous socket pathname deleted");
  if(kind==="acquire"&&(s.used&bit(n.owner)))throw Error("generation reused");
  if(kind==="publish"&&(s.owner!==n.current||s.stage!==3))throw Error("published before bind and initialization");
  if(n.current!==-1&&(!(n.bound&bit(n.current))||!(n.ready&bit(n.current))))throw Error("invalid published generation");
  if(kind!=="read"&&n.reader!==s.reader)throw Error("opened record changed in place");
  const k=JSON.stringify(n);if(!seen.has(k)){seen.add(k);q.push(n);}
 }
 for(let j=0;j<q.length;j++){
  const s=q[j];
  if(s.owner===-1){for(let i=0;i<3;i++)if(!(s.used&bit(i))||mutant==="reuse")step(s,{...s,owner:i,stage:1,used:s.used|bit(i)},"acquire");}
  else{
   if(s.stage===1)step(s,{...s,stage:2,bound:s.bound|bit(s.owner)},"bind");
   if(s.stage===2)step(s,{...s,stage:3,ready:s.ready|bit(s.owner)},"initialize");
   if(s.stage===3||mutant==="early-publish")step(s,{...s,current:s.owner,reader:mutant==="in-place"?s.owner:s.reader},"publish");
   step(s,{...s,owner:-1,stage:0,bound:mutant==="unlink-old"?s.bound&~bit(s.owner):s.bound},"crash-or-stop");
  }
  if(s.current!==-1)step(s,{...s,reader:s.current},"read");
  if(s.reader!==-1)step(s,{...s,reader:-1},"read");
 }
 return {states:seen.size,transitions};
}
function qualify(){const base=explore(),mutants={};for(const m of ["reuse","early-publish","unlink-old","in-place"]){try{explore(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}};const expected={"reuse":"generation reused","early-publish":"published before bind and initialization","unlink-old":"previous socket pathname deleted","in-place":"opened record changed in place"};if(base.states!==610||base.transitions!==1590||Object.keys(expected).some(k=>expected[k]!==mutants[k]))throw Error(JSON.stringify({base,mutants}));return {base,mutants}}
console.log(JSON.stringify(qualify()));
