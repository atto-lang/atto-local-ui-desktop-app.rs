import {validLabel} from './labels.mjs';
import {readFileSync} from 'node:fs';
for (const line of readFileSync(0,'utf8').trimEnd().split('\n')) {
  const [limit, hex] = line.split(' ');
  const bytes=Buffer.from(hex,'hex');
  let value;
  try { value=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(bytes); }
  catch { console.log('reject'); continue; }
  console.log(validLabel(value,Number(limit)) ? JSON.stringify(value) : 'reject');
}
