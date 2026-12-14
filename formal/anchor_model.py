"""Finite suffix-boundary refinement, ideal exact digest equality assumption."""
from itertools import product

def main():
    checks = missed = 0
    for n in range(8):
        for seq in product((b'a', b'b'), repeat=n):
            data = b''.join(seq)
            for mask in range(1 << max(n-1, 0)):
                anchor = b''
                start = 0
                for i in range(1, n+1):
                    if i == n or mask & (1 << (i-1)):
                        chunk = data[start:i]
                        anchor = (anchor + chunk)[-3:]
                        assert anchor == data[:i][-3:]
                        checks += 1
                        if (anchor + b'!')[-3:] == anchor:
                            missed += 1
                        start = i
    assert missed == 0
    print(checks, 'committed prefix suffix checks')
if __name__ == '__main__': main()
