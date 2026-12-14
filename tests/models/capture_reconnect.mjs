// Bounded retry policy; no production proof.
function explore(mutant="none"){
 const start={phase:"resolve",budget:2,durable:0,requested:0,partial:false,attempts:0};
 const q=[start],seen=new Set([JSON.stringify(start)]);let edges=0;
 function step(s,n,kind){
  edges++;
  if(n.durable!==s.durable&&!(kind==="commit"&&s.phase==="ready"&&n.durable===s.durable+1))throw Error("durable cursor changed without commit");
  if(n.budget>s.budget)throw Error("retry budget replenished");
  if(kind==="retry"&&(s.phase!=="resolve"&&s.phase!=="ready"))throw Error("retry before valid welcome");
  if(kind==="retry"&&(n.budget!==s.budget-1||n.partial||n.requested!==s.durable))throw Error("retry failed to discard partial or resume committed prefix");
  if(kind==="protocol"&&n.phase!=="fatal")throw Error("protocol failure retried");
  if(n.phase==="welcome"&&n.requested!==n.durable)throw Error("stale resume cursor");
  if(s.phase==="fatal"||s.phase==="exhausted")throw Error("terminal state escaped");
  const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);q.push(n);}
 }
 for(let i=0;i<q.length;i++){
  const s=q[i];if(s.phase==="fatal"||s.phase==="exhausted")continue;
  const retry=()=>s.budget===0?step(s,{...s,phase:"exhausted"},"exhaust"):step(s,{...s,phase:"resolve",budget:s.budget-1,requested:mutant==="stale-cursor"?0:s.durable,partial:mutant==="retain-partial"?s.partial:false},"retry");
  if(s.phase==="resolve"){retry();step(s,{...s,phase:"welcome",attempts:s.attempts+1},"connect");step(s,{...s,phase:"fatal"},"protocol");}
  if(s.phase==="welcome"){
   step(s,{...s,phase:"ready",budget:mutant==="refill"?2:s.budget},"welcome");
   if(mutant==="retry-prewelcome")retry();else step(s,{...s,phase:"fatal"},"prewelcome-disconnect");
  }
  if(s.phase==="ready"){
   retry();step(s,{...s,partial:true},"fragment");
   if(s.durable<2)step(s,{...s,durable:s.durable+1,partial:false},"commit");
   step(s,{...s,phase:mutant==="retry-protocol"?"resolve":"fatal"},"protocol");
  }
 }
 return {states:seen.size,transitions:edges};
}
function qualify(){
 const base=explore(),mutants={};
 for(const m of ["stale-cursor","retain-partial","refill","retry-prewelcome","retry-protocol"]){try{explore(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}}
 const expected={"stale-cursor":"retry failed to discard partial or resume committed prefix","retain-partial":"retry failed to discard partial or resume committed prefix","refill":"retry budget replenished","retry-prewelcome":"retry before valid welcome","retry-protocol":"protocol failure retried"};
 if(base.states!==172||base.transitions!==252||Object.keys(expected).some(k=>expected[k]!==mutants[k]))throw Error(JSON.stringify({base,mutants}));return {base,mutants}
}
console.log(JSON.stringify(qualify()));
