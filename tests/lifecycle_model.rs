//! Bounded reference state exploration; not a proof of OS or SQLite behavior.
use std::collections::{HashSet,VecDeque};
#[derive(Clone,Copy,Debug,Hash,PartialEq,Eq)]
struct State { phase:u8, observed:u8, seq:u8, durable:u8, notified:bool }
#[test]
fn lifecycle_claims_do_not_authorize_process_control() {
    // phase 0 absent, 1 started, 2 exit reported; observed 0 unknown,
    // 1 same birth live, 2 zombie, 3 missing, 4 reused.
    let start=State{phase:0,observed:0,seq:0,durable:0,notified:false};
    let mut q=VecDeque::from([start]);let mut seen=HashSet::new();
    while let Some(s)=q.pop_front(){
        if !seen.insert(s){continue;}
        assert_eq!(s.seq,s.durable); // atomic event/cursor
        assert!(s.phase<=2 && s.seq<=3);
        assert!(s.phase!=0 || s.seq==0);
        // No hint, stale replay, OS observation, or lost connection changes a claim.
        q.push_back(State{notified:!s.notified,..s});
        for obs in 0..=4 {q.push_back(State{observed:obs,..s});}
        q.push_back(s); // crash before publication / duplicate / stale
        if s.phase==0 {q.push_back(State{phase:1,seq:1,durable:1,..s});}
        if s.phase==1 && s.seq<3 {
            q.push_back(State{seq:s.seq+1,durable:s.durable+1,..s});
            q.push_back(State{phase:2,seq:s.seq+1,durable:s.durable+1,..s});
        }
        // Once exit is reported there is no start or heartbeat transition.
    }
    assert_eq!(seen.len(),60);
}
