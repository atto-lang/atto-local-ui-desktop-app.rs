// Host-only finite model; not the production socket protocol.
function exploreReplay(mutant="none") {
  const initial={epoch:0,rows:[0,0,0],client:-1,cursor:0,frames:[]};
  const q=[initial],seen=new Set([JSON.stringify(initial)]);let transitions=0;
  const require=(ok,msg)=>{if(!ok)throw Error(msg)};
  const step=(s,n,kind,frame=null)=>{
    transitions++;
    require(n.client>=-1&&n.client<=n.epoch,"invalid client incarnation");
    require(n.cursor>=0&&n.cursor<=(n.client<0?0:n.rows[n.client]),"cursor beyond committed prefix");
    if(s.client===n.client) require(n.cursor>=s.cursor,"same-incarnation rollback");
    if(kind==="delivery"&&n.cursor!==s.cursor){
      require(frame[0]===s.client,"foreign incarnation advanced cursor");
      require(frame[1]===s.cursor+1,"gap advanced cursor");
    }
    if(kind!=="handshake"&&kind!=="delivery")require(n.cursor===s.cursor,"non-delivery advanced cursor");
    if(kind==="handshake"&&s.client!==n.client)require(n.cursor===0,"incarnation reset missing");
    const k=JSON.stringify(n);if(!seen.has(k)){seen.add(k);q.push(n);}
  };
  for(let i=0;i<q.length;i++){
    const s=q[i];
    if(s.rows[s.epoch]<3){const rows=s.rows.slice();rows[s.epoch]++;step(s,{...s,rows},"commit");}
    if(s.epoch<2)step(s,{...s,epoch:s.epoch+1},"replace");
    step(s,{...s,client:s.epoch,cursor:s.client===s.epoch&&mutant!=="same-reset"?s.cursor:0},"handshake");
    if(s.client===s.epoch&&s.frames.length<2)
      for(let id=1;id<=s.rows[s.epoch];id++){
        const frames=[...s.frames,[s.epoch,id]].sort((a,b)=>a[0]-b[0]||a[1]-b[1]);
        step(s,{...s,frames},"send");
      }
    for(let j=0;j<s.frames.length;j++){
      const frame=s.frames[j],frames=s.frames.filter((_,k)=>k!==j);
      step(s,{...s,frames,cursor:mutant==="drop-ack"?Math.max(s.cursor,frame[1]):s.cursor},"drop");
      const accept=(mutant==="foreign"||frame[0]===s.client)&&(mutant==="gap"?frame[1]>s.cursor:frame[1]===s.cursor+1);
      step(s,{...s,frames,cursor:accept?frame[1]:s.cursor},"delivery",frame);
    }
  }
  return {states:seen.size,transitions};
}
function qualify(){
 const baseline=exploreReplay(),mutants={};
 for(const m of ["foreign","gap","same-reset","drop-ack"]){try{exploreReplay(m);mutants[m]="SURVIVED"}catch(e){mutants[m]=e.message}}
 const expected={"foreign":"cursor beyond committed prefix","gap":"gap advanced cursor","same-reset":"same-incarnation rollback","drop-ack":"non-delivery advanced cursor"};
 if(baseline.states!==6793||baseline.transitions!==35021||Object.keys(expected).some(m=>mutants[m]!==expected[m]))throw Error("unexpected census or mutation result");
 return {baseline,mutants};
}
console.log(JSON.stringify(qualify()));
