"""Linux host-only seal conformance across Node, JVM and native C.
No compiler-generated publisher, daemon retirement or physical persistence proof.
"""
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent

def require(value, reason):
    if not value:
        raise AssertionError(reason)

def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON member")
        result[key] = value
    return result

def decode(raw):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object)

def check_receipt(raw, segment_name, receipt):
    record = decode(receipt)
    require(type(record) is dict and type(record.get("v")) is int, "receipt version type")
    expected = dict(v=1, instance=segment_name[:-6], segment=segment_name,
                    bytes=str(len(raw)), sha256=hashlib.sha256(raw).hexdigest())
    require(record == expected, "receipt content mismatch")
    return record

def negative_controls(raw, name, record):
    bad = [
        dict(record, v=True), dict(record, sha256="0" * 64),
        dict(record, bytes="0" + record["bytes"]),
        dict(record, segment="different.jsonl"),
        dict(record, instance="different"),
        dict(record, extra="not-in-profile"),
    ]
    encoded = [json.dumps(value).encode() for value in bad]
    encoded.append(b'{"v":1,' + json.dumps(record).encode()[1:])
    for candidate in encoded:
        try:
            check_receipt(raw, name, candidate)
        except (AssertionError, ValueError):
            pass
        else:
            raise AssertionError("negative control accepted")
    return len(encoded)

def run_case(command, backend, mode, spool, collision, actual=None):
    child = subprocess.Popen(command + [str(spool), actual or mode])
    try:
        require(child.wait(timeout=15) == (7 if mode == "abrupt" else 0),
                f"{backend} {mode}: child status")
    except BaseException:
        if child.poll() is None:
            child.kill()
            child.wait()
        raise
    paths = list(spool.iterdir())
    require(len(paths) == (2 if mode in ("seal", "collision") else 1), "unexpected files")
    segment, = [p for p in paths if p.suffix == ".jsonl"]
    raw = segment.read_bytes()
    require(raw.endswith(b"\n"), "unterminated segment")
    rows = [decode(line) for line in raw.split(b"\n")[:-1]]
    phases = ["start"] if mode == "abrupt" else ["start", "heartbeat", "exit"]
    require([r["data"]["phase"] for r in rows] == phases,
            f"{backend} {mode}: lifecycle phases {[r['data']['phase'] for r in rows]}")
    require([r["seq"] for r in rows] == list(range(1, len(rows)+1)), "sequence")
    for row in rows:
        require(row["pid"] == child.pid and row["instance"] == segment.stem
                and row["data"]["backend"] == backend, "producer identity")
    require(segment.stat().st_mode & 0o777 == 0o600 and segment.stat().st_nlink == 1,
            "segment ownership mode/link count")
    receipt = spool / (segment.stem + ".seal.json")
    if mode == "seal":
        require(receipt.stat().st_mode & 0o777 == 0o600 and receipt.stat().st_nlink == 1,
                "receipt mode/link count")
        record = check_receipt(raw, segment.name, receipt.read_bytes())
        return negative_controls(raw, segment.name, record)
    if mode == "collision":
        require(receipt.read_bytes() == collision, "receipt collision changed")
    else:
        require(not receipt.exists(), "unexpected seal")
    return 0

def main():
    require(os.name == "posix" and pathlib.Path("/proc/self/stat").exists(), "Linux required")
    with tempfile.TemporaryDirectory() as tmp:
        work = pathlib.Path(tmp)
        node_code = """
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {openLifecycle} from """ + json.dumps((ROOT / "node/process-lifecycle.mjs").as_uri()) + """;
const [directory, mode] = process.argv.slice(1);
const p = openLifecycle({directory, app:'seal-matrix', backend:'wasm'});
if (mode === 'abrupt') process.exit(7);
p.heartbeat();
if (mode === 'collision') {
    writeFileSync(p.path.replace(/\\.jsonl$/, '.seal.json'), 'untouched', {flag:'wx', mode:0o600});
    assert.throws(() => p.exitAndSeal());
} else if (mode === 'seal') p.exitAndSeal();
else p.exit();
assert.throws(() => p.heartbeat());
assert.throws(() => p.exitAndSeal());
"""
        subprocess.run(["javac", "-Xlint:all", "-Werror", "-d", str(work),
                        *[str(ROOT / "java" / x) for x in ("Labels.java", "Lifecycle.java", "LifecycleTest.java")]],
                       check=True, timeout=60)
        commands = [
            ("node", ["node", "--input-type=module", "-e", node_code], "wasm", b"untouched", "collision"),
            ("jvm", ["java", "-cp", str(work), "LifecycleTest"], "java", b"untouched", "seal_collision"),
        ]
        for cc in ("gcc", "clang"):
            for opt in ("O0", "O2"):
                exe = work / (cc + opt)
                subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                                "-fsanitize=undefined", "-fno-sanitize-recover=all", "-" + opt,
                                *[str(ROOT / "native" / x) for x in ("lifecycle.c", "labels.c", "test.c")],
                                "-lcrypto", "-o", str(exe)], check=True, timeout=60)
                commands.append((cc + opt, [str(exe)], "llvm", b"existing\n", "collision"))
        cases = controls = 0
        for name, command, backend, collision, collision_mode in commands:
            for mode in ("normal", "abrupt", "seal", "collision"):
                spool = work / (name + "-" + mode)
                spool.mkdir(mode=0o700)
                # JVM calls its collision scenario seal_collision.
                actual = collision_mode if mode == "collision" else mode
                controls += run_case(command, backend, mode, spool, collision, actual)
                cases += 1
                print(f'PASS {name} {mode}', flush=True)
        require((cases, controls) == (24, 42), "unexpected matrix cardinality")
        print(f"HOST_SEAL_MATRIX cases={cases} oracle_negative_controls={controls}")

if __name__ == "__main__":
    main()
