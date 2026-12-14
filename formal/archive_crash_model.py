"""Bounded namespace/intent model, not a production filesystem proof."""
from collections import deque
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class State:
    sealed: bool = False
    ingested: bool = False
    intent: bool = False
    source: bool = True
    source_durable: bool = True
    archive: int = 0  # 0 absent, 1 matching bytes, 2 conflicting bytes
    archive_durable: int = 0
    done: bool = False


def explore(mutant=''):
    queue = deque([State(), State(archive=2, archive_durable=2)])
    seen = set(queue)
    edges = 0
    while queue:
        s = queue.popleft()
        steps = [('crash', replace(s, source=s.source_durable, archive=s.archive_durable))]
        if not s.sealed:
            steps.append(('seal', replace(s, sealed=True)))
        if not s.ingested:
            steps.append(('ingest', replace(s, ingested=True)))
        if not s.intent and ((s.sealed and s.ingested) or mutant == 'early_intent'):
            steps.append(('intent', replace(s, intent=True)))
        if s.intent and s.source and (s.archive == 0 or mutant == 'overwrite'):
            steps.append(('publish', replace(s, archive=1)))
        if s.intent and s.archive == 1 and s.archive_durable != 1:
            steps.append(('sync_archive', replace(s, archive_durable=1)))
        if s.intent and s.source and (s.archive_durable == 1 or
                (mutant == 'early_unlink' and s.archive == 1) or
                (mutant == 'accept_conflict' and s.archive_durable == 2)):
            steps.append(('unlink_source', replace(s, source=False)))
        if not s.source and s.source_durable:
            steps.append(('sync_source', replace(s, source_durable=False)))
        if s.intent and not s.done and ((not s.source_durable and s.archive_durable == 1) or
                (mutant == 'early_done' and not s.source)):
            steps.append(('complete', replace(s, done=True)))
        for action, t in steps:
            edges += 1
            if t.intent and not (t.sealed and t.ingested):
                raise AssertionError('intent without durable prerequisites')
            if s.archive == 2 and t.archive != 2:
                raise AssertionError('conflicting archive overwritten')
            if not t.source and t.archive_durable != 1:
                raise AssertionError('source removed without matching durable archive')
            if not t.source_durable and t.archive_durable != 1:
                raise AssertionError('durable source lost')
            if t.done and (t.source_durable or t.archive_durable != 1 or not t.intent):
                raise AssertionError('completion before durable retirement')
            if t not in seen:
                seen.add(t)
                queue.append(t)
    return len(seen), edges


if __name__ == '__main__':
    baseline = explore()
    assert baseline == (15, 30), baseline
    print('baseline', baseline)
    expected = {
        'early_intent': 'intent without durable prerequisites',
        'overwrite': 'conflicting archive overwritten',
        'early_unlink': 'source removed without matching durable archive',
        'accept_conflict': 'source removed without matching durable archive',
        'early_done': 'completion before durable retirement',
    }
    for mutant, reason in expected.items():
        try:
            explore(mutant)
        except AssertionError as exc:
            assert str(exc) == reason, (mutant, str(exc))
            print('rejected', mutant, reason)
        else:
            raise AssertionError('mutant survived: ' + mutant)
