import json, os, pathlib, subprocess, sys, tempfile
exe = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory() as d:
    p=pathlib.Path(d)
    for mode,code in [('normal',0),('abrupt',7)]:
        before=set(p.iterdir()); child=subprocess.Popen([exe,d,mode]); assert child.wait()==code
        new=set(p.iterdir())-before; assert len(new)==1
        f=new.pop(); assert f.stat().st_mode & 0o777 == 0o600
        rows=[json.loads(line) for line in f.read_text().splitlines()]
        assert [r['data']['phase'] for r in rows]==(['start','heartbeat','exit'] if mode=='normal' else ['start'])
        assert [r['seq'] for r in rows]==list(range(1,len(rows)+1))
        for r in rows:
            assert r['pid']==child.pid and r['kind']=='lifecycle' and r['data']['backend']=='llvm'
            assert r['instance']==f.stem and r['data']['identity']==rows[0]['data']['identity']
            assert r['data']['identity']['boot_id']==pathlib.Path('/proc/sys/kernel/random/boot_id').read_text().strip()
            assert r['data']['identity']['pid_namespace']==os.readlink('/proc/self/ns/pid')
        print('PASS',mode)
    os.chmod(d,0o755); before=set(p.iterdir()); subprocess.run([exe,d,'reject'],check=True); assert set(p.iterdir())==before
    print('PASS private directory rejection')
