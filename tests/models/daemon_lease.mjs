// Host-only finite writer ownership model.
function exploreLease(mutant="none") {
 const initial={owner:-1,main:[false,false],task:[0,0]},q=[initial],seen=new Set([JSON.stringify(initial)]);let edges=0;
 const step=n=>{
  edges++;
  for(let i=0;i<2;i++){
   if((n.main[i]||n.task[i]!==0)&&n.owner!==i)throw Error("live daemon or blocking task lost its lease");
   if(n.owner===i&&!n.main[i]&&n.task[i]===0)throw Error("orphaned lease");
  }
  if(n.task.filter(t=>t===2).length>1)throw Error("concurrent writers");
  const k=JSON.stringify(n);if(!seen.has(k)){seen.add(k);q.push(n);}
 };
 for(let j=0;j<q.length;j++){
  const s=q[j];
  for(let i=0;i<2;i++){
   if((s.owner===-1||mutant==="bypass")&&!s.main[i]&&s.task[i]===0){const main=s.main.slice();main[i]=true;step({...s,main,owner:i});}
   if(s.main[i]&&s.task[i]===0){const task=s.task.slice();task[i]=1;step({...s,task});}
   if(s.task[i]===1){const task=s.task.slice();task[i]=2;step({...s,task});}
   if(s.main[i]){const main=s.main.slice();main[i]=false;step({...s,main,owner:s.task[i]!==0&&mutant!=="early-release"?i:-1});}
   if(s.task[i]!==0){const task=s.task.slice();task[i]=0;step({...s,task,owner:s.main[i]?i:-1});}
   if(s.owner===i){const main=s.main.slice(),task=s.task.slice();main[i]=false;task[i]=0;step({...s,main,task,owner:-1});}
  }
 }
 return {states:seen.size,transitions:edges};
}
function qualify(){const baseline=exploreLease(),mutants={};for(const m of ["bypass","early-release"]){try{exploreLease(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}};if(baseline.states!==11||baseline.transitions!==32||Object.values(mutants).some(x=>x!=="live daemon or blocking task lost its lease"))throw Error(JSON.stringify({baseline,mutants}));return {baseline,mutants};}
console.log(JSON.stringify(qualify()));
