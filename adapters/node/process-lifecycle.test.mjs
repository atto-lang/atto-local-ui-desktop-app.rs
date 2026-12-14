import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, chmodSync, readFileSync, readdirSync, rmSync, writeFileSync, statSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { openLifecycle, processIdentity } from './process-lifecycle.mjs';

const linux = process.platform === 'linux';
function withSpool(fn) {
  const directory=mkdtempSync(join(tmpdir(),'atto-publisher-'));
  chmodSync(directory,0o700);
  try { fn(directory); } finally { rmSync(directory,{recursive:true,force:true}); }
}
const records = path => readFileSync(path,'utf8').trim().split('\n').map(JSON.parse);

test('real host identity, unique logs, immutable fields, terminal exit', {skip:!linux},()=>withSpool(directory=>{
  const a=openLifecycle({directory,app:'billing-service',backend:'wasm'});
  const b=openLifecycle({directory,app:'billing-service',backend:'wasm'});
  assert.notEqual(a.instance,b.instance);
  a.heartbeat(); a.exit(); b.close();
  const rows=records(a.path);
  assert.deepEqual(rows.map(r=>r.data.phase),['start','heartbeat','exit']);
  assert.deepEqual(rows.map(r=>r.seq),[1,2,3]);
  for(const row of rows){assert.equal(row.pid,process.pid);assert.deepEqual(row.data.identity,processIdentity());assert.equal(row.instance,a.instance);}
  assert.throws(()=>a.heartbeat());
  assert.equal(records(b.path).length,1);
}));

test('refuses invalid labels and nonprivate directory', {skip:!linux},()=>withSpool(directory=>{
  assert.throws(()=>openLifecycle({directory,app:'bad\nname',backend:'wasm'}));
  chmodSync(directory,0o755);
  assert.throws(()=>openLifecycle({directory,app:'good',backend:'wasm'}));
  assert.deepEqual(readdirSync(directory),[]);
}));

test('abrupt child exit retains startup, never fabricates exit', {skip:!linux},()=>withSpool(directory=>{
  const url=new URL('./process-lifecycle.mjs',import.meta.url).href;
  const run=spawnSync(process.execPath,['--input-type=module','-e',`import {openLifecycle} from ${JSON.stringify(url)};openLifecycle({directory:${JSON.stringify(directory)},app:'abrupt-child',backend:'wasm'});process.exit(7);`]);
  assert.equal(run.status,7,run.stderr.toString());
  const files=readdirSync(directory);
  assert.equal(files.length,1);
  const rows=records(join(directory,files[0]));
  assert.equal(rows.length,1);
  assert.equal(rows[0].data.phase,'start');
  assert.equal(rows[0].data.app,'abrupt-child');
}));

test('explicit seal hashes complete bytes only after terminal close', {skip:!linux},()=>withSpool(directory=>{
  const a=openLifecycle({directory,app:'seal-node',backend:'wasm'});
  a.heartbeat();
  const seal=a.exitAndSeal();
  const raw=readFileSync(a.path);
  const receipt=JSON.parse(readFileSync(seal,'utf8'));
  assert.deepEqual(receipt,{v:1,instance:a.instance,segment:`${a.instance}.jsonl`,bytes:String(raw.length),sha256:createHash('sha256').update(raw).digest('hex')});
  assert.equal(statSync(seal).mode&0o777,0o600);
  assert.equal(statSync(seal).nlink,1);
  assert.deepEqual(records(a.path).map(r=>r.data.phase),['start','heartbeat','exit']);
  assert.throws(()=>a.heartbeat());
  assert.throws(()=>a.exitAndSeal());
  assert.equal(readdirSync(directory).length,2);
}));
test('seal cannot overwrite an existing receipt and close is not a seal', {skip:!linux},()=>withSpool(directory=>{
  const a=openLifecycle({directory,app:'collision',backend:'wasm'});
  const target=join(directory,`${a.instance}.seal.json`);
  writeFileSync(target,'untouched',{flag:'wx',mode:0o600});
  assert.throws(()=>a.exitAndSeal());
  assert.equal(readFileSync(target,'utf8'),'untouched');
  assert.throws(()=>a.heartbeat());
  const b=openLifecycle({directory,app:'closed',backend:'wasm'});
  b.close();
  assert.throws(()=>b.exitAndSeal());
  assert.equal(readdirSync(directory).length,3);
}));
