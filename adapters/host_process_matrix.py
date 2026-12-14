"""Real Linux child lifecycle host checks, not daemon/Atto guest qualification."""
import argparse, json, os, pathlib, select, subprocess, tempfile, time
from contextlib import ExitStack
from daemon_snapshot import DaemonProbe

ROOT = pathlib.Path(__file__).resolve().parent
C_MAIN = r'''#include "lifecycle.h"
#include <stdio.h>
int main(int argc, char **argv) {
    AttoLifecycle p;
    if (argc != 3 || atto_lifecycle_open(&p, argv[1], argv[2], "llvm")) return 1;
    puts("READY"); fflush(stdout);
    if (getchar() != '\n') return 2;
    if (atto_lifecycle_heartbeat(&p) || atto_lifecycle_exit(&p)) return 3;
    return 0;
}
'''
JAVA_MAIN = '''import java.nio.file.Path;
public final class MatrixMain {
    public static void main(String[] args) throws Exception {
        try (var p = new Lifecycle(Path.of(args[0]), args[1])) {
            System.out.println("READY"); System.out.flush();
            if (System.in.read() != 10) throw new IllegalStateException("expected newline");
            p.heartbeat(); p.exit();
        }
    }
}
'''
NODE_MAIN = '''import {openLifecycle} from './process-lifecycle.mjs';
const p=openLifecycle({directory:process.argv[2],app:process.argv[3],backend:'wasm'});
console.log('READY');
for await (const chunk of process.stdin) {
    if (!chunk.includes(10)) throw Error('expected newline');
    p.heartbeat(); p.exit(); break;
}
'''

def observe(pid):
    raw = pathlib.Path(f'/proc/{pid}/stat').read_text()
    fields = raw.rsplit(') ', 1)[1].split()
    return fields[0], int(fields[19])


def run_case(cmd, backend, spool, abrupt, daemon=None, app="matrix-service"):
    before = set(spool.iterdir())
    p = subprocess.Popen([*cmd, str(spool), app], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        assert select.select([p.stdout], [], [], 10)[0], 'startup timed out'
        assert p.stdout.readline() == b'READY\n'
        new = set(spool.iterdir()) - before
        assert len(new) == 1
        path = new.pop()
        row = json.loads(path.read_text())
        assert row['pid'] == p.pid and row['instance'] == path.stem
        assert row['data']['app'] == app and row['data']['backend'] == backend
        assert row['data']['phase'] == 'start' and row['seq'] == 1
        birth = row['data']['identity']
        assert birth['boot_id'] == pathlib.Path('/proc/sys/kernel/random/boot_id').read_text().strip()
        assert birth['pid_namespace'] == os.readlink(f'/proc/{p.pid}/ns/pid')
        assert observe(p.pid)[1] == birth['start_ticks'] and observe(p.pid)[0] != 'Z'
        if daemon:
            daemon.expect(row['instance'], p.pid, 'running_observed', False, app, backend)
        if abrupt:
            p.kill()
        else:
            p.stdin.write(b'\n'); p.stdin.flush(); p.stdin.close()
        deadline = time.monotonic() + 10
        while os.waitid(os.P_PID, p.pid, os.WEXITED | os.WNOWAIT | os.WNOHANG) is None:
            assert time.monotonic() < deadline, 'exit timed out'
            time.sleep(.01)
        assert observe(p.pid) == ('Z', birth['start_ticks'])
        try:
            zombie_ns = os.readlink(f'/proc/{p.pid}/ns/pid')
        except OSError as e:
            zombie_ns = f'unavailable:{e.errno}'
        if daemon:
            if zombie_ns == birth['pid_namespace']:
                zombie_status = 'zombie_observed' if abrupt else 'exit_reported_still_present'
            else:
                zombie_status = 'unknown' if abrupt else 'exit_reported_unverified'
            daemon.expect(row['instance'], p.pid, zombie_status, not abrupt, app, backend)
        assert p.wait(timeout=5) == (-9 if abrupt else 0)
        # JSONL uses literal LF, not Unicode's broader line boundaries.
        raw = path.read_bytes()
        assert raw.endswith(b'\n')
        rows = [json.loads(x) for x in raw.split(b'\n')[:-1]]
        assert [r['data']['phase'] for r in rows] == (['start'] if abrupt else ['start', 'heartbeat', 'exit'])
        assert [r['seq'] for r in rows] == list(range(1, len(rows)+1))
        assert all(r['data']['identity'] == birth and r['instance'] == row['instance'] and r['data']['app'] == app and r['data']['backend'] == backend for r in rows)
        # Never assert that a recycled PID identifies this process.
        try:
            assert observe(p.pid)[1] != birth['start_ticks']
        except FileNotFoundError:
            pass
        if daemon:
            final_status = 'disappeared_without_exit' if abrupt else 'reported_exit_confirmed'
            daemon.expect(row['instance'], p.pid, final_status, not abrupt, app, backend)
            daemon.verify_database(row['instance'], p.pid, not abrupt, final_status, app, backend)
        print(f'PASS {backend} {"abrupt" if abrupt else "normal"} label_bytes={len(app.encode())}: live -> zombie -> reaped; zombie namespace {zombie_ns}')
    finally:
        if p.returncode is None:
            p.kill(); p.wait(timeout=5)
        if p.stdin and not p.stdin.closed: p.stdin.close()
        p.stdout.close()


def main():
    assert os.uname().sysname == 'Linux'
    parser = argparse.ArgumentParser()
    parser.add_argument('--daemon', help='explicit path to the compiled local daemon')
    parser.add_argument('--extended-labels', action='store_true', help='also exercise escaped Unicode and 256-byte labels')
    args = parser.parse_args()
    labels = ['matrix-service']
    if args.extended_labels:
        labels += ['é😀"\\\u2028', ('"\\' * 128)]
    assert all(len(label.encode('utf-8')) <= 256 for label in labels)
    with tempfile.TemporaryDirectory(prefix='atto-host-matrix-') as temp, ExitStack() as stack:
        work = pathlib.Path(temp)
        spool = work / 'spool'; spool.mkdir(mode=0o700)
        daemon = DaemonProbe(args.daemon, work, spool) if args.daemon else None
        if daemon: stack.callback(daemon.close)
        (work / 'matrix.c').write_text(C_MAIN)
        (work / 'MatrixMain.java').write_text(JAVA_MAIN)
        (work / 'matrix.mjs').write_text(NODE_MAIN)
        (work / 'process-lifecycle.mjs').write_bytes((ROOT / 'node/process-lifecycle.mjs').read_bytes())
        (work / 'labels.mjs').write_bytes((ROOT / 'node/labels.mjs').read_bytes())
        subprocess.run(['javac', '-Xlint:all', '-Werror', '-d', str(work), str(ROOT/'java/Lifecycle.java'), str(ROOT/'java/Labels.java'), str(work/'MatrixMain.java')], check=True)
        for cmd, backend in [(['node', str(work/'matrix.mjs')], 'wasm'), (['java', '-cp', str(work), 'MatrixMain'], 'java')]:
            for app in labels:
                for abrupt in (False, True): run_case(cmd, backend, spool, abrupt, daemon, app)
        for cc in ('gcc', 'clang'):
            for opt in ('-O0', '-O2'):
                exe = work / f'{cc}{opt}'
                subprocess.run([cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-fsanitize=undefined', '-fno-sanitize-recover=all', opt, '-I', str(ROOT/'native'), str(ROOT/'native/lifecycle.c'), str(ROOT/'native/labels.c'), str(work/'matrix.c'), '-lcrypto', '-o', str(exe)], check=True)
                for app in labels:
                    for abrupt in (False, True): run_case([str(exe)], 'llvm', spool, abrupt, daemon, app)
        print(f'PASS {12 * len(labels)} real child lifecycle checks' + (' with compiled daemon IPC and SQLite' if daemon else ' (HOST_ONLY)'))

if __name__ == '__main__': main()
