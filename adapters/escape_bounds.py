"""Bounded actual C escape checks against JSON oracle and buffer canaries."""
import ctypes, itertools, json, pathlib, subprocess, tempfile
ROOT=pathlib.Path(__file__).resolve().parent

def main():
    alphabet=['a','"','\\','é','😀']
    checks=0
    with tempfile.TemporaryDirectory() as temp:
        lib=pathlib.Path(temp)/'labels.so'
        subprocess.run(['gcc','-shared','-fPIC','-O2','-std=c11','-Wall','-Wextra','-Werror',str(ROOT/'native/labels.c'),'-o',str(lib)],check=True)
        fn=ctypes.CDLL(str(lib)).atto_label_escape
        fn.argtypes=[ctypes.c_char_p,ctypes.c_void_p,ctypes.c_size_t];fn.restype=ctypes.c_int
        for n in range(5):
            for seq in itertools.product(alphabet,repeat=n):
                text=''.join(seq); raw=text.encode(); oracle=json.dumps(text,ensure_ascii=False).encode()[1:-1]
                assert len(oracle)<=2*len(raw)
                for cap in range(2*len(raw)+2):
                    buf=ctypes.create_string_buffer(b'\xa5'*(cap+4),cap+4)
                    rc=fn(raw,ctypes.byref(buf,2),cap)
                    assert buf.raw[:2]==b'\xa5'*2 and buf.raw[cap+2:]==b'\xa5'*2
                    assert (rc==0)==(cap>len(oracle)),(text,cap,rc)
                    if rc==0: assert buf.raw[2:2+len(oracle)+1]==oracle+b'\x00'
                    checks+=1
    print(f'PASS {checks} bounded C escape capacity/canary checks')
if __name__=='__main__': main()
