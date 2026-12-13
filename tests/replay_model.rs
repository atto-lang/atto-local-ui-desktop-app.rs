//! Finite reference model: independent producer offsets and atomic publication.
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct State { written: [u8;2], committed: [u8;2], rows: Vec<(usize,u8)>, applied: usize, delivered: usize }

fn check(s: &State) {
    for p in 0..2 {
        assert!(s.committed[p] <= s.written[p]);
        let observed: Vec<_> = s.rows.iter().filter(|(i,_)| *i == p).map(|(_,n)| *n).collect();
        assert_eq!(observed, (1..=s.committed[p]).collect::<Vec<_>>());
    }
    assert!(s.applied <= s.delivered && s.delivered <= s.rows.len());
    assert!(s.delivered - s.applied <= 1); // one unacknowledged item in this model
}

#[test]
fn exhaustive_two_producers_crash_replay_backpressure() {
    let init = State { written:[0;2], committed:[0;2], rows:vec![], applied:0, delivered:0 };
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([init]);
    while let Some(s) = queue.pop_front() {
        if !seen.insert(s.clone()) { continue; }
        check(&s);
        for p in 0..2 {
            if s.written[p] < 2 {
                let mut n = s.clone(); n.written[p] += 1; queue.push_back(n);
            }
            if s.committed[p] < s.written[p] {
                let mut n = s.clone(); n.committed[p] += 1; n.rows.push((p,n.committed[p])); queue.push_back(n);
                // crash before commit is indistinguishable from the old durable state
                queue.push_back(s.clone());
            }
        }
        if s.delivered == s.applied && s.delivered < s.rows.len() {
            let mut n = s.clone(); n.delivered += 1; queue.push_back(n);
        }
        if s.applied < s.delivered {
            let mut n = s.clone(); n.applied += 1; queue.push_back(n);
            let mut n = s.clone(); n.delivered = n.applied; queue.push_back(n); // disconnect before durable apply
        }
    }
    assert!(seen.len() > 100);
    eprintln!("checked {} reachable reference states",seen.len());
}
