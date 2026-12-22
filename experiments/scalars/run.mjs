import {execFileSync} from 'child_process'; import fs from 'fs';
const [,,wasm,src]=process.argv;
const out=execFileSync('/home/claude/canon/target/release/canon',['run',wasm,src],{maxBuffer:1<<30}).toString().trim();
if(!out.startsWith('0061736d')){console.log('REFUS:',out.slice(0,300));process.exit(1)}
const b=Buffer.from(out,'hex'); fs.writeFileSync('/tmp/std/out.wasm',b);
const m=new WebAssembly.Module(b); const imp={};
for(const i of WebAssembly.Module.imports(m)){(imp[i.module]??={})[i.name]=i.kind==='function'?()=>{throw Error('import '+i.name)}:new WebAssembly.Memory({initial:16})}
const inst=new WebAssembly.Instance(m,imp);
let r=inst.exports.answer(); if(Array.isArray(r)) r=Buffer.from(inst.exports.memory.buffer,r[0],r[1]).toString();
console.log(String(r),`(${b.length} octets)`);
