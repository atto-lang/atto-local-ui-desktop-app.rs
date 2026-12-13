// Host-only finite model; not the production socket protocol.
function exploreReplayIncarnation(mutant=false) {
  const init={db:0,count:0,client:-1,cursor:0,pending:null};
  const seen=new Set(),q=[init];let edges=0;
  const key=s=>JSON.stringify(s);
  const assert=(ok,msg)=>{if(!ok)throw new Error(msg)};
  const add=(s,n,action)=>{
    edges++;
    assert(n.client>=-1&&n.client<=n.db,"future client epoch");
    assert(n.cursor>=0&&n.cursor<=2,"cursor range");
    if(n.client===n.db)assert(n.cursor<=n.count,"cursor beyond durable rows");
    if(action==="deliver"&&n.cursor!==s.cursor) {
      assert(s.pending!==null&&s.pending.epoch===s.client,"cross-incarnation advance");
      assert(s.pending.id===s.cursor+1,"noncontiguous cursor");
    }
    if(action!=="handshake"&&action!=="deliver")assert(n.cursor===s.cursor,"implicit cursor change");
    if(n.client===s.client)assert(n.cursor>=s.cursor,"cursor rollback");
    if(!seen.has(key(n)))q.push(n);
  };
  for(let i=0;i<q.length;i++){
    const s=q[i],k=key(s);if(seen.has(k))continue;seen.add(k);
    if(s.count<2)add(s,{...s,count:s.count+1},"commit");
    if(s.db===0)add(s,{...s,db:1,count:0},"replace");
    if(s.client!==s.db)add(s,{...s,client:s.db,cursor:0},"handshake");
    if(s.pending===null&&s.client===s.db&&s.cursor<s.count)
      add(s,{...s,pending:{epoch:s.db,id:s.cursor+1}},"send");
    if(s.pending!==null){
      add(s,{...s,pending:null},"disconnect");
      const p=s.pending,accept=(mutant||p.epoch===s.client)&&p.id===s.cursor+1;
      add(s,{...s,pending:null,cursor:accept?p.id:s.cursor},"deliver");
    }
  }
  return {states:seen.size,transitions:edges};
}
function qualify() {
  const model=exploreReplayIncarnation();let mutation=null;
  try{exploreReplayIncarnation(true)}catch(e){mutation=e.message}
  if(model.states!==45||model.transitions!==101||mutation!=="cursor beyond durable rows")throw Error("unexpected reference census or mutation");
  return {model,mutation};
}
console.log(JSON.stringify(qualify()));
