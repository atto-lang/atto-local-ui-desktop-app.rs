import hashlib, json, os, pathlib, subprocess, sys, tempfile
exe = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory() as d:
    p=pathlib.Path(d)
    for mode,code in [('normal',0),('abrupt',7),('seal',0),('collision',0)]:
        before=set(p.iterdir()); child=subprocess.Popen([exe,d,mode]); assert child.wait(timeout=10)==code
        new=set(p.iterdir())-before; assert len(new)==(2 if mode in ('seal','collision') else 1)
        f=next(x for x in new if x.suffix=='.jsonl'); assert f.stat().st_mode & 0o777 == 0o600
        raw=f.read_bytes(); assert raw.endswith(b'\n')
        rows=[json.loads(line) for line in raw.split(b'\n')[:-1]]
        assert [r['data']['phase'] for r in rows]==(['start'] if mode=='abrupt' else ['start','heartbeat','exit'])
        assert [r['seq'] for r in rows]==list(range(1,len(rows)+1))
        for r in rows:
            assert r['pid']==child.pid and r['kind']=='lifecycle' and r['data']['backend']=='llvm'
            assert r['instance']==f.stem and r['data']['identity']==rows[0]['data']['identity']
            assert r['data']['identity']['boot_id']==pathlib.Path('/proc/sys/kernel/random/boot_id').read_text().strip()
            assert r['data']['identity']['pid_namespace']==os.readlink('/proc/self/ns/pid')
        if mode in ('seal','collision'):
            seal=p/(f.stem+'.seal.json'); assert seal in new
            if mode=='collision': assert seal.read_bytes()==b'existing\n'
            else:
                assert seal.stat().st_mode & 0o777 == 0o600
                assert json.loads(seal.read_bytes())==dict(v=1,instance=f.stem,segment=f.name,bytes=str(len(raw)),sha256=hashlib.sha256(raw).hexdigest())
        print('PASS',mode)
    # Exercise actual filesystem failure paths, without publishing a receipt.
    for mode in ('renamed','linked','modified-size','directory-mode'):
        with tempfile.TemporaryDirectory(dir=d) as case:
            q=pathlib.Path(case)
            subprocess.run([exe,case,mode],check=True,timeout=10)
            files=list(q.iterdir())
            assert len(files)==(2 if mode=='linked' else 1)
            assert all(f.suffix in ('.jsonl','.displaced') for f in files)
            if mode=='linked': assert files[0].stat().st_ino==files[1].stat().st_ino
            if mode=='renamed': assert files[0].suffix=='.displaced'
            if mode=='modified-size': assert b'extra\n' in files[0].read_bytes()
            assert q.stat().st_mode & 0o777 == 0o700
            print('PASS rejection',mode)
    os.chmod(d,0o755); before=set(p.iterdir()); subprocess.run([exe,d,'reject'],check=True,timeout=10); assert set(p.iterdir())==before
    print('PASS private directory rejection')
