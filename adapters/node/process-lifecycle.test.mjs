import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, chmodSync, readFileSync, readdirSync, rmSync } from 'node:fs';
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
