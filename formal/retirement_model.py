"""Bounded archive reference: cooperative sealed segments, no physical durability proof."""
from collections import deque
from dataclasses import dataclass, replace

@dataclass(frozen=True)
class State:
    written: int = 0
    committed: int = 0
    sealed: bool = False
    intent: bool = False
    archived: bool = False
    done: bool = False
    leased: bool = False


def explore(mutant=''):
    queue = deque([State()]); seen = set(queue); edges = 0
    while queue:
        s = queue.popleft()
        actions = []
        if not s.sealed and s.written < 3:
            actions.append(('append', replace(s, written=s.written+1)))
        if not s.archived and s.committed < s.written:
            actions.append(('commit', replace(s, committed=s.committed+1)))
        if not s.sealed:
            actions.append(('seal', replace(s, sealed=True)))
        if not s.leased:
            actions.append(('acquire', replace(s, leased=True)))
        if s.leased:
            actions.append(('crash', replace(s, leased=False)))
            if not s.intent and (s.sealed or mutant == 'unsealed') and (s.committed == s.written or mutant == 'uncommitted'):
                actions.append(('intent', replace(s, intent=True)))
            if s.intent and not s.archived:
                actions.append(('archive', replace(s, archived=True)))
            if s.intent and (s.archived or mutant == 'early_done') and not s.done:
                actions.append(('complete', replace(s, done=True)))
        for action, t in actions:
            edges += 1
            if t.intent and not t.sealed: raise AssertionError('unsealed intent')
            if t.intent and t.committed != t.written: raise AssertionError('uncommitted intent')
            if t.archived and not t.intent: raise AssertionError('archive without intent')
            if t.done and not t.archived: raise AssertionError('premature completion')
            if s.archived and not t.archived: raise AssertionError('archive lost')
            if s.sealed and t.written != s.written: raise AssertionError('sealed append')
            if t not in seen: seen.add(t); queue.append(t)
    return len(seen), edges

if __name__ == '__main__':
    print('baseline', explore())
    for m in ('unsealed', 'uncommitted', 'early_done'):
        try: explore(m)
        except AssertionError as e: print('rejected', m, str(e))
        else: raise AssertionError('mutant survived: '+m)
