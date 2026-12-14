import json, pathlib, subprocess, tempfile, os, hashlib
with tempfile.TemporaryDirectory() as d:
    p=pathlib.Path(d)
    for mode,code in [('normal',0),('abrupt',7)]:
        before=set(p.iterdir())
        child=subprocess.Popen(['java','-cp','.', 'LifecycleTest',d,mode])
        assert child.wait()==code
        new=set(p.iterdir())-before
        assert len(new)==1
        path=new.pop(); rows=[json.loads(l) for l in path.read_text().splitlines()]
        assert path.stat().st_mode & 0o777 == 0o600
        assert [r['data']['phase'] for r in rows]==(['start','heartbeat','exit'] if mode=='normal' else ['start'])
        assert [r['seq'] for r in rows]==list(range(1,len(rows)+1))
        for r in rows:
            assert r['pid']==child.pid and r['kind']=='lifecycle' and r['data']['backend']=='java'
            assert r['instance']==path.stem and r['data']['identity']==rows[0]['data']['identity']
            assert r['data']['identity']['boot_id']==pathlib.Path('/proc/sys/kernel/random/boot_id').read_text().strip()
            assert r['data']['identity']['pid_namespace']==os.readlink('/proc/self/ns/pid')
        assert rows[0]['data']['app']==('billing-"jvm\\test' if mode=='normal' else 'abrupt-jvm')
        print('PASS',mode)
    for mode in ['seal','seal_collision']:
        before=set(p.iterdir())
        subprocess.run(['java','-cp','.', 'LifecycleTest',d,mode],check=True)
        new=set(p.iterdir())-before
        assert len(new)==2
        segment=next(x for x in new if x.suffix=='.jsonl')
        seal=next(x for x in new if x.name.endswith('.seal.json'))
        raw=segment.read_bytes()
        if mode=='seal':
            assert json.loads(seal.read_bytes())==dict(v=1,instance=segment.stem,segment=segment.name,bytes=str(len(raw)),sha256=hashlib.sha256(raw).hexdigest())
            assert seal.stat().st_mode & 0o777 == 0o600 and seal.stat().st_nlink==1
            assert [json.loads(l)['data']['phase'] for l in raw.split(b'\n') if l]==['start','heartbeat','exit']
        else:
            assert seal.read_text()=='untouched'
        print('PASS',mode)
    os.chmod(d,0o755); before=set(p.iterdir())
    subprocess.run(['java','-cp','.', 'LifecycleTest',d,'reject'],check=True)
    assert set(p.iterdir())==before
    print('PASS private directory rejection')
