"""Exact service/binary integration on an ephemeral Linux CI runner.
No privilege escalation here; workflow starts the runner's user manager.
Never run on a workstation or a shared/self-hosted runner.
"""
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import time

ROOT=Path(__file__).resolve().parents[1]
UNIT="atto-locald.service"

def systemctl(*args):
    return subprocess.check_output(["systemctl","--user",*args],text=True).strip()

def until(fn, message, seconds=25):
    deadline=time.monotonic()+seconds
    while time.monotonic()<deadline:
        value=fn()
        if value is not None:
            return value
        time.sleep(.05)
    raise AssertionError(message)

def property(name):
    return systemctl("show","--property",name,"--value",UNIT)

def main():
    assert os.environ.get("GITHUB_ACTIONS")=="true"
    assert os.environ.get("RUNNER_ENVIRONMENT")=="github-hosted"
    assert os.geteuid()!=0
    home=Path.home()
    runtime=Path(os.environ["XDG_RUNTIME_DIR"])
    # Determine the manager's state root, not the interactive shell's.
    env=dict(line.split("=",1) for line in systemctl("show-environment").splitlines() if "=" in line)
    state=Path(env.get("XDG_STATE_HOME",str(home/".local/state")))/"atto-locald"
    run=runtime/"atto-locald"
    bindir=home/".local/bin"
    executable=bindir/"atto-locald"
    unit=home/".config/systemd/user"/UNIT
    # Fail rather than touch another profile, binary or service registration.
    assert not any(p.exists() or p.is_symlink() for p in (state,run,executable,unit))
    assert property("LoadState")=="not-found"
    bindir.mkdir(parents=True,exist_ok=True)
    unit.parent.mkdir(parents=True,exist_ok=True)
    state.mkdir(parents=True,mode=0o700)
    (state/"spool").mkdir(mode=0o700)
    token=secrets.token_hex(16)
    with os.fdopen(os.open(state/"subscriber.token",os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"w") as f:
        f.write(token+"\n")
    shutil.copyfile(ROOT/"target/debug/atto-locald",executable)
    executable.chmod(0o755)
    shutil.copyfile(ROOT/"packaging/systemd"/UNIT,unit)
    try:
        systemctl("daemon-reload")
        systemctl("start",UNIT)
        def welcome(previous=None):
            try:
                generation=(run/"current").read_text().strip()
                if generation==previous:
                    return None
                with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as s:
                    s.settimeout(2)
                    s.connect(str(run/f"d-{generation}.sock"))
                    s.sendall(token.encode("ascii")+struct.pack(">Q",2**64-1)+bytes(16)+struct.pack(">Q",0))
                    with s.makefile("rb") as reader:
                        frame=json.loads(reader.readline(65537))
                assert frame["type"]=="replay_hello" and frame["protocol"]==1 and frame["after"]=="0"
                return generation,frame["incarnation"]
            except (FileNotFoundError,ConnectionRefusedError,ConnectionResetError,TimeoutError,json.JSONDecodeError):
                return None
        old,epoch=until(welcome,"initial authenticated welcome absent")
        first_pid=int(property("MainPID"))
        assert first_pid>0
        assert run.stat().st_mode&0o777==0o700
        assert state.stat().st_mode&0o777==0o700
        assert (state/"spool").stat().st_mode&0o777==0o700
        assert not list((state/"spool").iterdir())
        # A real event must be durably committed before restart.
        segment=state/"spool"/"one.jsonl"
        with os.fdopen(os.open(segment,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"wb") as f:
            f.write(b"invalid\n")
            f.flush()
            os.fsync(f.fileno())
        def count():
            try:
                with sqlite3.connect((state/"events.sqlite").as_uri()+"?mode=ro",uri=True,timeout=.1) as db:
                    return db.execute("SELECT count(*) FROM events").fetchone()[0]
            except sqlite3.OperationalError:
                return None
        until(lambda: True if count()==1 else None,"first event not committed")
        systemctl("kill","--kill-whom=main","--signal=SIGKILL",UNIT)
        new,again=until(lambda:welcome(old),"service did not publish a new generation")
        assert new!=old and again==epoch
        assert int(property("MainPID"))>0 and int(property("MainPID"))!=first_pid
        assert int(property("NRestarts"))>=1
        assert (run/f"d-{old}.sock").exists()
        assert count()==1
        systemctl("stop",UNIT)
        time.sleep(3)
        assert property("ActiveState")=="inactive" and property("MainPID")=="0"
        assert (run/"current").exists() and count()==1
        print("PASS actual user service startup, committed row, SIGKILL restart, unchanged incarnation, explicit stop")
    finally:
        subprocess.run(["systemctl","--user","stop",UNIT],check=False)
        unit.unlink(missing_ok=True)
        subprocess.run(["systemctl","--user","daemon-reload"],check=False)
        # Preserve fixture state for diagnosis until the ephemeral runner exits.

if __name__=="__main__":
    main()
