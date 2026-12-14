// HOST_ONLY bounded writer reference; not a production proof.
function explore(mutant="none"){
 const initial={path:-1,created:[false,false,false],rows:[0,0,0],pin:-1,opened:-1,checked:false,produced:false};
 const q=[initial],seen=new Set([JSON.stringify(initial)]);let edges=0;
 function step(s,n,kind){edges++;if(kind==="write"){
   for(let i=0;i<3;i++)if(n.rows[i]!==s.rows[i]&&(i!==s.pin||!s.produced))throw Error("foreign or fabricated write");
 }else if(n.rows.some((x,i)=>x!==s.rows[i]))throw Error("non-write changed rows");
 if(kind==="open"&&n.created.some((x,i)=>x!==s.created[i]))throw Error("runtime open created a database");
 if(s.pin>=0&&kind!=="stop"&&n.pin!==s.pin)throw Error("pinned identity changed");
 const k=JSON.stringify(n);if(!seen.has(k)){seen.add(k);q.push(n);}}
 for(let j=0;j<q.length;j++){
  const s=q[j];
  if(!s.produced)step(s,{...s,produced:true},"producer");
  if(s.path!==-1)step(s,{...s,path:-1},"remove");
  for(let i=0;i<3;i++)if(!s.created[i]){let created=s.created.slice();created[i]=true;step(s,{...s,path:i,created},"external-replace");}
  if(s.pin===-1){
   if(s.path>=0)step(s,{...s,pin:s.path},"startup");
   else for(let i=0;i<3;i++)if(!s.created[i]){let created=s.created.slice();created[i]=true;step(s,{...s,path:i,pin:i,created},"startup");}
  }else{
   if(s.opened===-1){
    if(s.path>=0)step(s,{...s,opened:s.path,checked:false},"open");
    else if(mutant==="create-on-open"){let i=s.created.indexOf(false);if(i>=0){let created=s.created.slice();created[i]=true;step(s,{...s,path:i,opened:i,created},"open");}}
    step(s,{...s,pin:-1},"stop");
   }else if(!s.checked){
    if(s.opened===s.pin||mutant==="ignore-identity")step(s,{...s,checked:true},"check");
    else step(s,{...s,opened:-1},"reject");
   }else{
    if(s.produced&&s.rows[s.opened]===0){let i=mutant==="reopen-after-check"?s.path:s.opened;if(i>=0){let rows=s.rows.slice();rows[i]=1;step(s,{...s,rows,opened:-1,checked:false},"write");}}
    step(s,{...s,opened:-1,checked:false},"rollback");
   }
  }
 }
 return {states:seen.size,transitions:edges};
}
function qualify(){const base=explore(),mutations={};for(const m of ["create-on-open","ignore-identity","reopen-after-check"]){try{explore(m);mutations[m]="SURVIVED"}catch(e){mutations[m]=e.message}};const expected={"create-on-open":"runtime open created a database","ignore-identity":"foreign or fabricated write","reopen-after-check":"foreign or fabricated write"};if(base.states!==755||base.transitions!==2042||Object.keys(expected).some(k=>expected[k]!==mutations[k]))throw Error("unexpected results");return {base,mutations};}
console.log(JSON.stringify(qualify()));
