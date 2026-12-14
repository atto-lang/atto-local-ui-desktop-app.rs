"""Finite framing refinement reference: bounded complete records, no JSON proof."""
from itertools import product

MAX = 3


def oracle(raw):
    parts = raw.split(b'\n')
    accepted = []
    for line in parts[:-1]:
        if len(line) > MAX:
            return tuple(accepted), 'oversize'
        accepted.append(line)
    tail = parts[-1]
    return tuple(accepted), ('oversize' if len(tail) > MAX else 'eof')


def streaming(chunks, mutant=None):
    pending = b''
    accepted = []
    for chunk in chunks:
        pending += chunk
        while b'\n' in pending:
            line, pending = pending.split(b'\n', 1)
            if len(line) > MAX + (mutant == 'off_by_one'):
                return tuple(accepted), 'oversize'
            accepted.append(line)
        if len(pending) > MAX + (mutant == 'off_by_one'):
            return tuple(accepted), 'oversize'
    if pending and mutant == 'partial_eof':
        accepted.append(pending)
    return tuple(accepted), 'eof'


def partitions(raw):
    if not raw:
        yield []
        return
    for cuts in product((False, True), repeat=len(raw)-1):
        start = 0
        chunks = []
        for i, cut in enumerate(cuts, 1):
            if cut:
                chunks.append(raw[start:i])
                start = i
        chunks.append(raw[start:])
        yield chunks


def main():
    checked = 0
    violations = dict(off_by_one=0, partial_eof=0)
    for n in range(9):
        for letters in product((b'x', b'\n'), repeat=n):
            raw = b''.join(letters)
            expected = oracle(raw)
            for chunks in partitions(raw):
                assert streaming(chunks) == expected, (raw, chunks)
                checked += 1
                for mutant in violations:
                    violations[mutant] += streaming(chunks, mutant) != expected
    assert all(violations.values()), violations
    print(checked, violations)


if __name__ == '__main__':
    main()
