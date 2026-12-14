"""Bounded UTF-8 JSONL boundary model; no production daemon proof."""
import itertools
import json

ALPHABET = ('a', '"', '\\', 'é', '😀', '\u2028', '\u2029', '\u0085')


def records(labels):
    # Include NEL as a negative framing control even though publisher labels reject it.
    return b''.join(json.dumps({'app': label}, ensure_ascii=False).encode('utf-8') + b'\n' for label in labels)


def stream_decode(chunks):
    pending = b''
    result = []
    for chunk in chunks:
        pending += chunk
        while b'\n' in pending:
            line, pending = pending.split(b'\n', 1)
            result.append(json.loads(line)['app'])
    assert not pending
    return result


def main():
    checks = mutants = 0
    for size in range(4):
        for seq in itertools.product(ALPHABET, repeat=size):
            labels = [''.join(seq), 'tail']
            raw = records(labels)
            for i in range(len(raw)+1):
                assert stream_decode([raw[:i], raw[i:]]) == labels
                checks += 1
            try:
                wrong = [json.loads(line)['app'] for line in raw.decode('utf-8').splitlines()]
            except ValueError:
                wrong = None
            mutants += wrong != labels
    assert mutants > 0
    print(f'PASS {checks} byte split cases; splitlines mutant fails {mutants} streams')


if __name__ == '__main__':
    main()
