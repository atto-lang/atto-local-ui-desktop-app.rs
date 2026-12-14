// HOST_ONLY bounded atomic consumer reference; not the Rust implementation.
function explore(mutant="none"){
 const initial={epoch:-1,cursor:0,seen:0,rows:[0,0,0],phase:0,pending:null};
 const q=[initial],visited=new Set([JSON.stringify(initial)]);let transitions=0;
 const bit=i=>1<<i;
 function step(s,n,action){
  transitions++;
  if(n.epoch>=0&&n.rows[n.epoch]!==((1<<n.cursor)-1))throw Error("event prefix and cursor disagree");
  if(n.epoch<0&&n.cursor!==0)throw Error("cursor without epoch");
  for(let i=0;i<3;i++){
   if((s.rows[i]&n.rows[i])!==s.rows[i])throw Error("archive lost rows");
   if(s.rows[i]!==n.rows[i]&&(action!=="commit"||i!==s.epoch))throw Error("foreign or uncommitted row");
  }
  if(action==="welcome"&&n.epoch!==s.epoch&&((s.seen&bit(n.epoch))!==0||n.cursor!==0))throw Error("old epoch reactivated or reset missing");
  if(action==="welcome"&&n.epoch===s.epoch&&n.cursor!==s.cursor)throw Error("same epoch cursor changed");
  if(action!=="commit"&&action!=="welcome"&&n.cursor!==s.cursor)throw Error("cursor advanced without commit");
  if(action==="commit"&&(!s.pending||s.pending[0]!==s.epoch||s.pending[1]!==s.cursor+1))throw Error("invalid event committed");
  const k=JSON.stringify(n);if(!visited.has(k)){visited.add(k);q.push(n);}
 }
 for(let j=0;j<q.length;j++){
  const s=q[j];
  if(s.phase===0){step(s,{...s,phase:1},"connect");continue;}
  if(s.phase===1){
   for(let i=0;i<3;i++)if(i===s.epoch||!(s.seen&bit(i))||mutant==="reactivate"){
    const cursor=i===s.epoch&&mutant!=="reset-same"?s.cursor:0;
    step(s,{...s,epoch:i,cursor,seen:s.seen|bit(i),phase:2},"welcome");
   }
  }
  if(s.phase===2&&!s.pending){
   for(let e=0;e<3;e++)for(let id=1;id<=2;id++)
    if((e===s.epoch||mutant==="foreign")&&(id===s.cursor+1||mutant==="gap"))
     step(s,{...s,pending:[e,id]},"stage");
   step(s,{...s},"control");
  }
  if(s.pending){
   const [e,id]=s.pending,rows=s.rows.slice();rows[e]|=bit(id-1);
   step(s,{...s,rows,cursor:mutant==="split"?s.cursor:id,pending:null},"commit");
   step(s,{...s,cursor:mutant==="ack-abort"?id:s.cursor,pending:null},"abort");
  }
  step(s,{...s,phase:0,pending:null},"disconnect");
 }
 return {states:visited.size,transitions};
}
function qualify(){
 const base=explore(),mutants={};
 for(const m of ["reactivate","reset-same","foreign","gap","split","ack-abort"]){try{explore(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}}
 if(base.states!==530||base.transitions!==1181||mutants.reactivate!=="old epoch reactivated or reset missing"||Object.entries(mutants).some(([m,v])=>m!=="reactivate"&&v!=="event prefix and cursor disagree"))throw Error(JSON.stringify({base,mutants}));
 return {base,mutants};
}
console.log(JSON.stringify(qualify()));
