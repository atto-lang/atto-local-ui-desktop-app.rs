// Linux Node host adapter; explicit enrollment, no guest I/O or network fallback.
import { openSync, closeSync, writeSync, fsyncSync, readFileSync, readlinkSync, lstatSync } from 'node:fs';
import { join, isAbsolute } from 'node:path';
import { randomUUID } from 'node:crypto';

export function processIdentity() {
  if (process.platform !== 'linux') throw Error('unsupported process identity platform');
  const pid = process.pid;
  const raw = readFileSync(`/proc/${pid}/stat`, 'utf8');
  const end = raw.lastIndexOf(') ');
  if (end < 0 || !raw.startsWith(`${pid} (`)) throw Error('invalid process stat');
  const ticks = raw.slice(end + 2).trim().split(/\s+/)[19];
  const start_ticks = Number(ticks);
  if (!/^\d+$/.test(ticks ?? '') || !Number.isSafeInteger(start_ticks) || start_ticks <= 0) throw Error('invalid process birth identity');
  return {boot_id: readFileSync('/proc/sys/kernel/random/boot_id','utf8').trim(), pid_namespace: readlinkSync('/proc/self/ns/pid'), start_ticks};
}

export function openLifecycle({directory, app, backend}) {
  if (typeof directory !== 'string' || !isAbsolute(directory)) throw Error('absolute spool directory required');
  const meta = lstatSync(directory);
  if (!meta.isDirectory() || meta.uid !== process.geteuid?.() || (meta.mode & 0o077) !== 0) throw Error('private user-owned spool directory required');
  const label = (s,n) => typeof s === 'string' && s.length > 0 && Buffer.byteLength(s) <= n && !/[\u0000-\u001f\u007f-\u009f]/u.test(s);
  if (!label(app,256) || !label(backend,64)) throw Error('invalid process labels');
  const identity = processIdentity();
  const instance = randomUUID();
  const path = join(directory, `${instance}.jsonl`);
  const fd = openSync(path,'ax',0o600);
  let seq = 0, closed = false;
  function emit(phase) {
    if (closed || seq >= Number.MAX_SAFE_INTEGER) throw Error('closed or exhausted lifecycle');
    const next = seq + 1;
    const bytes = Buffer.from(JSON.stringify({v:1,instance,pid:process.pid,seq:next,timestamp_ms:Date.now(),kind:'lifecycle',data:{phase,identity,app,backend}})+'\n');
    try {
      let written = 0;
      while (written < bytes.length) {
        const n = writeSync(fd,bytes,written,bytes.length-written);
        if (n <= 0) throw Error('short write');
        written += n;
      }
      fsyncSync(fd);
      seq = next;
    } catch (error) {
      closed = true;
      try { closeSync(fd); } catch { /* preserve original error */ }
      throw error;
    }
  }
  emit('start');
  return Object.freeze({instance,path,heartbeat(){emit('heartbeat');},exit(){emit('exit');closed=true;closeSync(fd);},close(){if(!closed){closed=true;closeSync(fd);}}});
}
