// Bounded cooperative seal policy; not a production proof.
function explore(mutant="none"){
 const initial={phase:"open",written:0,synced:0,sealed:false,tmp:false,receipt:-1,dirsync:false};
 const q=[initial],seen=new Set([JSON.stringify(initial)]);let transitions=0;
 function step(s,n,action){
  transitions++;
  if(n.sealed&&(n.phase!=="closed"||n.receipt!==n.synced||n.synced!==n.written))throw Error("published seal does not describe a closed durable segment");
  if(s.sealed&&(!n.sealed||n.receipt!==s.receipt))throw Error("published receipt overwritten");
  if(s.phase!=="open"&&n.written!==s.written)throw Error("write after closure or failure");
  if(n.dirsync&&!n.sealed)throw Error("directory acknowledgement before publication");
  if(action==="publish"&&!s.tmp)throw Error("publication without synced receipt");
  if(action==="publish"&&s.phase!=="closed")throw Error("publication before writer close");
  const k=JSON.stringify(n);if(!seen.has(k)){seen.add(k);q.push(n);}
 }
 for(let i=0;i<q.length;i++){
  const s=q[i];
  if(s.phase==="open"&&s.written<2)step(s,{...s,written:s.written+1},"write");
  if(s.phase==="open"&&s.synced<s.written)step(s,{...s,synced:s.written},"sync");
  if(s.phase==="open"){
   step(s,{...s,phase:"failed"},"fail");
   if(s.synced===s.written)step(s,{...s,phase:"closed"},"close");
  }
  if(s.phase==="closed"||mutant==="seal-open"&&s.phase==="open"||mutant==="seal-failed"&&s.phase==="failed"){
   if(!s.tmp&&!s.sealed)step(s,{...s,tmp:true},"temp");
   if(s.tmp&&!s.sealed)step(s,{...s,sealed:true,receipt:mutant==="wrong-digest-length"?s.synced+1:s.synced},"publish");
  }
  if(s.sealed){if(s.tmp)step(s,{...s,tmp:false},"unlink-temp");if(!s.dirsync)step(s,{...s,dirsync:true},"dirsync");if(mutant==="overwrite")step(s,{...s,receipt:s.receipt+1},"overwrite");}
  if(s.phase!=="open"&&s.written<2&&mutant==="append-closed")step(s,{...s,written:s.written+1},"write");
  if(!s.sealed&&mutant==="early-ack")step(s,{...s,dirsync:true},"dirsync");
  if(s.phase==="open")step(s,{...s,phase:"failed",tmp:false},"crash");
  else if(s.tmp)step(s,{...s,tmp:false},"crash");
 }
 return {states:seen.size,transitions};
}
function qualify(){
 const base=explore(),mutants={};
 for(const m of ["seal-open","seal-failed","wrong-digest-length","overwrite","append-closed","early-ack"]){try{explore(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}}
 const expected={"seal-open":"published seal does not describe a closed durable segment","seal-failed":"published seal does not describe a closed durable segment","wrong-digest-length":"published seal does not describe a closed durable segment","overwrite":"published seal does not describe a closed durable segment","append-closed":"write after closure or failure","early-ack":"directory acknowledgement before publication"};
 if(base.states!==30||base.transitions!==48||Object.keys(expected).some(k=>expected[k]!==mutants[k]))throw Error(JSON.stringify({base,mutants}));return {base,mutants}
}
console.log(JSON.stringify(qualify()));
