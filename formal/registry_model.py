"""Finite abstract model, not a proof of Rust, SQLite or OS identity."""
from collections import deque
from itertools import product

EVENTS = tuple(product(('A', 'B'), range(1, 4), ('start', 'heartbeat', 'exit')))


def oracle(history, event):
    identity, seq, phase = event
    if not history:
        return phase == 'start'
    first, last = history[0], history[-1]
    return (identity == first[0] and seq > last[1] and
            last[2] != 'exit' and phase != 'start')


def reducer(state, event, mutant):
    identity, seq, phase = event
    if state is None:
        return (identity, seq, phase) if phase == 'start' else state
    old_id, old_seq, old_phase = state
    if ((identity == old_id or mutant == 'identity') and
        (seq > old_seq or mutant == 'sequence') and
        (old_phase != 'exit' or mutant == 'terminal') and phase != 'start'):
        return identity, seq, phase
    return state


def check(mutant=None):
    # Histories are bounded to three admitted events, plus attempted rejected
    # events and aborts. Each event's durable publication is atomic or absent.
    queue = deque([()])
    seen = set()
    checks = violations = 0
    while queue:
        history = queue.popleft()
        if history in seen:
            continue
        seen.add(history)
        state = history[-1] if history else None
        for event in EVENTS:
            admitted = oracle(history, event)
            expected = event if admitted else state
            actual = reducer(state, event, mutant)
            checks += 1
            violations += actual != expected
            if admitted and len(history) < 3:
                queue.append((*history, event))
            # Abort before publication leaves both durable history and state unchanged.
            queue.append(history)
    return len(seen), checks, violations


if __name__ == '__main__':
    baseline = check()
    assert baseline[2] == 0, baseline
    print('baseline', baseline)
    for mutant in ('identity', 'sequence', 'terminal'):
        result = check(mutant)
        assert result[2] > 0, (mutant, result)
        print(mutant, result)
