// Bounded archive namespace durability reference, not filesystem or production proof.
// Precondition: trusted immutable sealed segment, exact durable DB commit, single writer lease.
function explore(mutant="none"){
  const start={lease:false,intent:false,active:true,activeDurable:true,archive:"absent",archiveDurable:"absent",complete:false,conflict:false};
  const key=s=>JSON.stringify(s);
  const seen=new Set([key(start)]), q=[start]; let edges=0;
  const assert=(s,n,action)=>{
    if(!n.activeDurable&&n.archiveDurable!=="match")throw Error("durable data loss");
    if(n.complete&&(!n.intent||n.archiveDurable!=="match"||n.activeDurable))throw Error("premature completion");
    if(s.archiveDurable==="foreign"&&n.archiveDurable!=="foreign")throw Error("foreign archive overwritten");
    if(s.intent&&!n.intent)throw Error("intent lost");
    if(s.complete&&!n.complete)throw Error("completion lost");
    if(action==="unlink"&&(!s.lease||!s.intent||s.archiveDurable!=="match"||s.conflict))throw Error("unauthorized retirement");
    if(action==="publish"&&(!s.lease||!s.intent||s.archive!=="absent"))throw Error("unsafe publication");
  };
  for(let i=0;i<q.length;i++){
    const s=q[i], next=[];
    const add=(action,patch)=>next.push([action,{...s,...patch}]);
    if(!s.lease)add("acquire",{lease:true});
    if(!s.intent&&!s.conflict&&s.archive==="absent")add("external-collision",{archive:"foreign",archiveDurable:"foreign"});
    if(s.lease){
      if(!s.intent&&s.active&&!s.conflict)add("intent",{intent:true});
      if(s.intent&&!s.complete&&!s.conflict){
        if(s.archive==="foreign")add("conflict",{conflict:true});
        if(s.archive==="absent"||mutant==="overwrite"&&s.archive==="foreign")add("publish",{archive:"match"});
        if(s.archive==="match"&&s.archiveDurable!=="match")add("sync-archive",{archiveDurable:"match"});
        if(s.active&&(s.archiveDurable==="match"||mutant==="early-unlink"&&s.archive==="match"))add("unlink",{active:false});
        if(!s.active&&s.activeDurable)add("sync-active",{activeDurable:false});
        if(!s.activeDurable&&s.archiveDurable==="match"||mutant==="early-complete"&&s.archive==="match")add("complete",{complete:true});
      }
      add("release",{lease:false});
    }
    if(mutant==="drop-intent"&&s.intent)add("forget",{intent:false});
    if(mutant==="lose-archive"&&s.archiveDurable==="match"&&!s.activeDurable)add("lose",{archive:"absent",archiveDurable:"absent"});
    // Unsynced changes may survive or disappear independently at crash.
    for(const active of new Set([s.activeDurable,s.active]))
      for(const archive of new Set([s.archiveDurable,s.archive]))
        add("crash",{lease:false,active,activeDurable:active,archive,archiveDurable:archive,conflict:false});
    for(const [action,n] of next){edges++;assert(s,n,action);const k=key(n);if(!seen.has(k)){seen.add(k);q.push(n);}}
  }
  return {states:seen.size,edges};
}
const expected={"overwrite":"unsafe publication","early-unlink":"unauthorized retirement","early-complete":"premature completion","drop-intent":"intent lost","lose-archive":"durable data loss"};
const result=explore();
if(result.states!==20||result.edges!==54)throw Error('baseline changed');

for(const [m,e] of Object.entries(expected)){let got;try{explore(m)}catch(err){got=err.message}if(got!==e)throw Error(m+': '+got+' expected '+e)}
console.log(JSON.stringify({result,mutants:Object.keys(expected).length}));
