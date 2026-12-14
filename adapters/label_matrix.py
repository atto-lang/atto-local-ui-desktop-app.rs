"""Independent strict UTF-8 oracle, no daemon or compiler guest qualification."""
import json, pathlib, subprocess, tempfile
ROOT=pathlib.Path(__file__).resolve().parent

def main():
    values=[b'',b'a',b'"\\',b'\x00',b'\x1f',b'\x7f',b'\xc2\x80',b'\xc2\x9f',b'\xc0\xaf',b'\xed\xa0\x80',b'\xf4\x90\x80\x80',b'\xf0\x9f',b'\x80',b'\xff', 'é'.encode(), '😀'.encode(), '\ufeff'.encode(), '\u2028'.encode()]
    values += [bytes([x]) for x in range(256)]
    values += [bytes([a,b]) for a in range(256) for b in [0x20,0x7f,0x80,0x9f,0xbf,0xc0,0xff]]
    values += [b'a'*n for n in (63,64,65,255,256,257)]
    values += ['é'.encode()*n for n in (31,32,33,127,128,129)]
    cases=[(limit,b) for limit in (64,256) for b in values]
    expected=[]
    for limit,b in cases:
        try: s=b.decode('utf-8','strict')
        except UnicodeError: expected.append(None); continue
        expected.append(s if 0<len(b)<=limit and not any(ord(c)<32 or 127<=ord(c)<=159 for c in s) else None)
    data=''.join(f'{limit} {b.hex()}\n' for limit,b in cases).encode()
    with tempfile.TemporaryDirectory() as temp:
        subprocess.run(['javac','-Xlint:all','-Werror','-d',temp,str(ROOT/'java/Labels.java'),str(ROOT/'java/LabelProbe.java')],check=True)
        commands=[('node',['node',str(ROOT/'node/label_probe.mjs')]),('jvm',['java','-cp',temp,'LabelProbe'])]
        for cc in ('gcc','clang'):
            for opt in ('-O0','-O2'):
                exe=str(pathlib.Path(temp)/(cc+opt))
                subprocess.run([cc,opt,'-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',str(ROOT/'native/labels.c'),str(ROOT/'native/label_probe.c'),'-o',exe],check=True)
                commands.append((cc+opt,[exe]))
        for name,cmd in commands:
            result=subprocess.run(cmd,input=data,stdout=subprocess.PIPE,check=True,timeout=30).stdout.decode('utf-8').split('\n')[:-1]
            # split only at LF: U+2028 and U+2029 are valid label characters.
            assert len(result)==len(expected),(name,len(result),len(expected))
            for i,(actual,want) in enumerate(zip(result,expected)):
                assert (None if actual=='reject' else json.loads(actual))==want,(name,i,cases[i],actual,want)
            print(f'PASS {name}: {len(cases)} label/JSON cases')
    print(f'PASS {len(cases)*len(commands)} comparisons')
if __name__=='__main__': main()
