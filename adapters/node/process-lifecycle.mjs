// Linux Node host adapter; explicit enrollment, no guest I/O or network fallback.
import { openSync, closeSync, writeSync, fsyncSync, readFileSync, readlinkSync, lstatSync, linkSync, unlinkSync, constants } from 'node:fs';
import { join, isAbsolute } from 'node:path';
import { randomUUID, createHash } from 'node:crypto';
import { validLabel } from './labels.mjs';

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
  if (!validLabel(app,256) || !validLabel(backend,64)) throw Error('invalid process labels');
  const identity = processIdentity();
  const instance = randomUUID();
  const path = join(directory, `${instance}.jsonl`);
  const fd = openSync(path,'ax',0o600);
  let seq = 0, closed = false, size = 0;
  const hash = createHash('sha256');
  const maxSealBytes = 64 * 1024 * 1024;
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
      if (size <= maxSealBytes) {
        size += bytes.length;
        if (size <= maxSealBytes) hash.update(bytes);
      }
    } catch (error) {
      closed = true;
      try { closeSync(fd); } catch { /* preserve original error */ }
      throw error;
    }
  }
  function close() { if (!closed) { closed = true; closeSync(fd); } }
  function exit() { emit('exit'); close(); }
  function exitAndSeal() {
    // The legacy exit/close methods do not assert a seal. Only an explicit
    // healthy terminal transition may publish it, after the writer closes.
    exit();
    if (size > maxSealBytes) throw Error('segment exceeds seal byte budget');
    const receipt = {v:1,instance,segment:`${instance}.jsonl`,bytes:String(size),sha256:hash.digest('hex')};
    const final = join(directory,`${instance}.seal.json`);
    const tmp = join(directory,`.${instance}.${randomUUID()}.seal.tmp`);
    const dirfd = openSync(directory,constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
    let created = false;
    try {
      fsyncSync(dirfd); // persist the closed segment name before its receipt
      const seal = openSync(tmp,'wx',0o600);
      created = true;
      try {
        const data = Buffer.from(JSON.stringify(receipt)+'\n');
        let off = 0;
        while (off < data.length) {
          const n = writeSync(seal,data,off,data.length-off);
          if (n <= 0) throw Error('short seal write');
          off += n;
        }
        fsyncSync(seal);
      } finally { closeSync(seal); }
      linkSync(tmp,final); // atomic no-replace publication
      unlinkSync(tmp);
      created = false;
      fsyncSync(dirfd);
      return final;
    } finally {
      try { if (created) unlinkSync(tmp); } finally { closeSync(dirfd); }
    }
  }
  emit('start');
  return Object.freeze({instance,path,heartbeat(){emit('heartbeat');},exit,close,exitAndSeal});
}
